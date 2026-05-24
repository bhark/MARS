//! Long-running operator entry point. Starts the controller, the metrics
//! server, and leader election (if enabled), then blocks on shutdown.

use std::sync::Arc;

use anyhow::{Context, Result};
use futures_util::StreamExt;
use k8s_openapi::api::apps::v1::{Deployment, StatefulSet};
use k8s_openapi::api::batch::v1::Job;
use k8s_openapi::api::core::v1::{ConfigMap, PersistentVolumeClaim, Secret, Service, ServiceAccount};
use kube::Client;
use kube::api::Api;
use kube::runtime::Controller;
use kube::runtime::reflector::ObjectRef;
use kube::runtime::watcher::Config as WatcherConfig;
use kube_lease_manager::LeaseManagerBuilder;
use tokio::sync::{mpsc, watch};
use tokio_stream::wrappers::ReceiverStream;
use tracing::{error, info, warn};

use crate::cli::Cli;
use crate::cluster_reconcile::{self, ClusterCtx};
use crate::crd::cluster::MarsServiceCluster;
use crate::crd::spec::MarsService;
use crate::metrics::{self, Metrics};
use crate::poller::{PollerManager, ReconcileTrigger};
use crate::reconcile::{self, Ctx};

const RECONCILE_TRIGGER_BUFFER: usize = 32;

const LEASE_NAME: &str = "mars-operator-leader";
const LEASE_DURATION_SECS: u64 = 30;
const LEASE_GRACE_SECS: u64 = 5;
const LEASE_FIELD_MANAGER: &str = "mars-operator-lease";
/// Field manager for server-side apply of managed children.
pub(crate) const FIELD_MANAGER: &str = "mars-operator";

pub(crate) async fn run(cli: Cli) -> Result<()> {
    let client = Client::try_default().await.context("kube client")?;

    let metrics_svc = Metrics::new().context("metrics registry")?;

    let metrics_serve = {
        let m = metrics_svc.clone();
        let metrics_addr = cli.metrics_addr;
        let health_addr = cli.health_addr;
        tokio::spawn(async move {
            if let Err(e) = metrics::serve(m, metrics_addr, health_addr).await {
                error!(error = %e, "metrics/health server exited");
            }
        })
    };

    let lease_rx = if cli.leader_elect {
        Some(start_leader_election(client.clone(), &cli.namespace).await?)
    } else {
        None
    };

    // operator vX.Y.Z always spawns mars vX.Y.Z. CARGO_PKG_VERSION is baked
    // at compile time; under the tag-driven release flow CI patches the
    // workspace version to the tag before build.
    let runtime_image = format!("{}:{}", cli.runtime_image_repository, env!("CARGO_PKG_VERSION"));
    info!(image = %runtime_image, "runtime/compiler image");

    // per-CR definition-source pollers (`gitRef` / `s3Ref`) forward each
    // adapter Change as an `ObjectRef<MarsService>` on `trigger_rx`, which we
    // route into `Controller::reconcile_on` so the kube reconcile loop fans
    // them in alongside watch events.
    let (trigger_tx, trigger_rx) = mpsc::channel(RECONCILE_TRIGGER_BUFFER);
    let cluster_trigger_tx = trigger_tx.clone();
    let poller = Arc::new(PollerManager::new(trigger_tx));

    let ctx = Arc::new(Ctx {
        client: client.clone(),
        metrics: metrics_svc.clone(),
        runtime_image: runtime_image.clone(),
        operator_namespace: cli.namespace.clone(),
        poller,
    });
    let cluster_ctx = Arc::new(ClusterCtx {
        client: client.clone(),
        metrics: metrics_svc,
        runtime_image,
        operator_namespace: cli.namespace.clone(),
    });

    // namespace-scoped mode binds every MarsService-side API to a single
    // tenant namespace, matching the chart's Role/RoleBinding install. The
    // cluster-scoped MarsServiceCluster controller is skipped further down
    // since a Role cannot grant cluster-scoped reads.
    let watch_ns = cli.watch_namespace.as_deref();
    if let Some(ns) = watch_ns {
        info!(namespace = %ns, "watch scope: namespace");
    } else {
        info!("watch scope: cluster-wide");
    }
    let crs: Api<MarsService> = scoped_api(&client, watch_ns);
    let cms: Api<ConfigMap> = scoped_api(&client, watch_ns);
    let deps: Api<Deployment> = scoped_api(&client, watch_ns);
    let stsets: Api<StatefulSet> = scoped_api(&client, watch_ns);
    let svcs: Api<Service> = scoped_api(&client, watch_ns);
    let pvcs: Api<PersistentVolumeClaim> = scoped_api(&client, watch_ns);
    let jobs: Api<Job> = scoped_api(&client, watch_ns);
    let sas: Api<ServiceAccount> = scoped_api(&client, watch_ns);
    // The runtime-credentials mirror Secrets are owned by their MarsService,
    // so the kube controller wakes the owner on every Secret update (incl.
    // rotation). That feeds `collect_secret_revisions` -> `compose_pod_checksum`
    // -> StatefulSet rollout without an external `reloader` dep. BYO Secrets
    // (artifact-store creds, BYO runtime password) are not operator-owned;
    // they rely on the standard 30s reconcile requeue instead.
    let secrets: Api<Secret> = scoped_api(&client, watch_ns);

    let trigger_stream =
        ReceiverStream::new(trigger_rx).map(|t| ObjectRef::<MarsService>::new(&t.name).within(&t.namespace));

    let controller = Controller::new(crs, WatcherConfig::default())
        .owns(cms, WatcherConfig::default())
        .owns(deps, WatcherConfig::default())
        .owns(stsets, WatcherConfig::default())
        .owns(svcs, WatcherConfig::default())
        .owns(pvcs, WatcherConfig::default())
        .owns(jobs, WatcherConfig::default())
        .owns(sas, WatcherConfig::default())
        .owns(secrets, WatcherConfig::default())
        .reconcile_on(trigger_stream)
        .shutdown_on_signal()
        .run(reconcile::reconcile, reconcile::error_policy, ctx)
        .for_each(|res| async move {
            match res {
                Ok((obj, _)) => info!(name = %obj.name, "reconciled MarsService"),
                Err(e) => error!(error = %e, "MarsService reconcile loop error"),
            }
        });

    // cluster-scoped MarsServiceCluster catalog reconcile + fan-out cannot
    // run under a Role; in namespace-scoped mode we drop them and assume
    // the catalogs are pre-staged by an admin or a sibling cluster-wide
    // operator. otherwise mount the cluster reconciler alongside.
    let cluster_machinery = if watch_ns.is_some() {
        warn!(
            "watch-namespace set: skipping MarsServiceCluster controller and cluster fan-out (catalogs must be pre-staged)"
        );
        drop(cluster_trigger_tx);
        drop(cluster_ctx);
        None
    } else {
        let cluster_fanout = {
            let client = client.clone();
            tokio::spawn(async move {
                cluster_watch_fanout(client, cluster_trigger_tx).await;
            })
        };
        let cluster_crs: Api<MarsServiceCluster> = Api::all(client.clone());
        let cluster_cms: Api<ConfigMap> = Api::namespaced(client.clone(), &cli.namespace);
        let cluster_jobs: Api<Job> = Api::namespaced(client.clone(), &cli.namespace);
        let cluster_controller = Controller::new(cluster_crs, WatcherConfig::default())
            .owns(cluster_cms, WatcherConfig::default())
            .owns(cluster_jobs, WatcherConfig::default())
            .shutdown_on_signal()
            .run(
                cluster_reconcile::reconcile,
                cluster_reconcile::error_policy,
                cluster_ctx,
            )
            .for_each(|res| async move {
                match res {
                    Ok((obj, _)) => info!(name = %obj.name, "reconciled MarsServiceCluster"),
                    Err(e) => error!(error = %e, "MarsServiceCluster reconcile loop error"),
                }
            });
        Some((cluster_controller, cluster_fanout))
    };

    match cluster_machinery {
        Some((cluster_controller, cluster_fanout)) => {
            tokio::select! {
                _ = controller => {
                    info!("MarsService controller exited");
                }
                _ = cluster_controller => {
                    info!("MarsServiceCluster controller exited");
                }
                _ = cluster_fanout => {
                    info!("MarsServiceCluster fan-out watcher exited");
                }
                _ = metrics_serve => {
                    info!("metrics server exited");
                }
                _ = wait_for_lease_loss(lease_rx) => {
                    // exit so the kubelet restarts us and re-enters acquisition;
                    // matches client-go / controller-runtime convention and avoids
                    // a multi-leader window from a half-shut-down replica.
                    error!("lost leader lease; exiting");
                    std::process::exit(1);
                }
            }
        }
        None => {
            tokio::select! {
                _ = controller => {
                    info!("MarsService controller exited");
                }
                _ = metrics_serve => {
                    info!("metrics server exited");
                }
                _ = wait_for_lease_loss(lease_rx) => {
                    error!("lost leader lease; exiting");
                    std::process::exit(1);
                }
            }
        }
    }

    Ok(())
}

fn scoped_api<K>(client: &Client, watch_ns: Option<&str>) -> Api<K>
where
    K: kube::Resource<Scope = k8s_openapi::NamespaceResourceScope>,
    <K as kube::Resource>::DynamicType: Default,
{
    match watch_ns {
        Some(ns) => Api::namespaced(client.clone(), ns),
        None => Api::all(client.clone()),
    }
}

/// Watch `MarsServiceCluster` and, for every applied event, find every
/// `MarsService` whose `spec.clusterRef.name` matches and forward a
/// `ReconcileTrigger`. The MarsService controller picks it up via
/// `reconcile_on`. On watch errors we log + sleep briefly and resume - the
/// underlying `watcher` already handles re-list / rewatch on its own.
async fn cluster_watch_fanout(client: Client, trigger_tx: mpsc::Sender<ReconcileTrigger>) {
    use kube::api::ListParams;
    use kube::runtime::watcher;
    use kube::runtime::watcher::Event;

    let cluster_api: Api<MarsServiceCluster> = Api::all(client.clone());
    let svc_api: Api<MarsService> = Api::all(client.clone());

    let stream = watcher(cluster_api, WatcherConfig::default());
    tokio::pin!(stream);

    while let Some(event) = stream.next().await {
        let cluster_name = match event {
            Ok(Event::Apply(c)) | Ok(Event::InitApply(c)) => c.metadata.name,
            Ok(Event::Delete(_)) | Ok(Event::Init) | Ok(Event::InitDone) => continue,
            Err(e) => {
                warn!(error = %e, "cluster fan-out watch error; backing off");
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                continue;
            }
        };
        let Some(cluster_name) = cluster_name else { continue };

        let services = match svc_api.list(&ListParams::default()).await {
            Ok(l) => l,
            Err(e) => {
                warn!(cluster = %cluster_name, error = %e, "fan-out list MarsServices failed");
                continue;
            }
        };
        for svc in services.items {
            if svc.spec.cluster_ref.name != cluster_name {
                continue;
            }
            let (Some(name), Some(ns)) = (svc.metadata.name.clone(), svc.metadata.namespace.clone()) else {
                continue;
            };
            let trigger = ReconcileTrigger { namespace: ns, name };
            if let Err(e) = trigger_tx.send(trigger).await {
                warn!(cluster = %cluster_name, "fan-out trigger send failed: {e}");
                return;
            }
        }
    }
}

/// Build a LeaseManager, park until we hold the Lease, return the watch
/// receiver so the caller can react to loss. The renewer task spawned by
/// `manager.watch()` is detached and lives as long as the receiver does.
async fn start_leader_election(client: Client, namespace: &str) -> Result<watch::Receiver<bool>> {
    let identity = std::env::var("HOSTNAME").unwrap_or_else(|_| "mars-operator".into());

    let manager = LeaseManagerBuilder::new(client, LEASE_NAME)
        .with_namespace(namespace)
        .with_identity(&identity)
        .with_duration(LEASE_DURATION_SECS)
        .with_grace(LEASE_GRACE_SECS)
        .with_field_manager(LEASE_FIELD_MANAGER)
        .build()
        .await
        .context("build LeaseManager")?;

    let (mut rx, _task) = manager.watch().await;

    // park until first acquire
    loop {
        if *rx.borrow_and_update() {
            break;
        }
        rx.changed()
            .await
            .context("lease watch channel closed before acquire")?;
    }
    info!(identity = %identity, lease = LEASE_NAME, namespace = %namespace, "acquired leader lease");
    Ok(rx)
}

/// Resolves on the first transition leader -> non-leader, or on channel
/// close (which means the renewer task died). Pending forever when election
/// is disabled.
async fn wait_for_lease_loss(rx: Option<watch::Receiver<bool>>) {
    let Some(mut rx) = rx else {
        std::future::pending::<()>().await;
        return;
    };
    loop {
        if rx.changed().await.is_err() {
            warn!("lease watch channel closed; treating as lease loss");
            return;
        }
        if !*rx.borrow_and_update() {
            return;
        }
    }
}

#[cfg(test)]
mod tests;
