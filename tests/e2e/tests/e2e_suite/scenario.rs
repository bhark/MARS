//! shared scenario builder. each test calls `Scenario::up(prefix).await?` to
//! get a freshly provisioned namespace with seaweedfs + postgis + the fixture
//! loaded + a MarsService applied. drop = namespace teardown (unless
//! MARS_E2E_KEEP=1).
//!
//! `Scenario::up_bootstrap` provisions a parallel-but-distinct
//! MarsServiceCluster + MarsService whose source catalog carries a
//! `bootstrap:` block. distinct cluster and publication/slot names from the
//! default scenario so the two coexist in the same kind cluster without
//! colliding on cluster-scoped state. cluster CR + operator-ns admin Secret
//! are explicitly cleaned up on drop (the per-test namespace doesn't bound
//! them).

use anyhow::{Context, Result, anyhow};
use k8s_openapi::api::core::v1::Secret;
use kube::api::{Api, DeleteParams, DynamicObject};
use kube::core::{ApiResource, GroupVersionKind};
use mars_e2e_kind::{cluster, deploy, fixtures, namespace::NamespaceGuard, wait};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tracing::info;

pub(crate) const OPERATOR_NS: &str = "mars-operator-system";
pub(crate) const BOOTSTRAP_CLUSTER_NAME: &str = "mars-e2e-bootstrap-cluster";
pub(crate) const BOOTSTRAP_SERVICE_NAME: &str = "mars-e2e-bootstrap";
pub(crate) const BOOTSTRAP_ADMIN_SECRET: &str = "bootstrap-admin-dsn";

pub(crate) struct Scenario {
    pub(crate) client: Arc<kube::Client>,
    pub(crate) ns: NamespaceGuard,
    /// extra cluster-scoped / cross-ns resources to clean up on drop.
    /// the per-test NamespaceGuard already handles everything inside the
    /// test namespace.
    extras: Vec<Cleanup>,
}

#[derive(Clone, Debug)]
enum Cleanup {
    Secret { name: String, ns: String },
    MarsServiceCluster { name: String },
}

/// knobs the per-scenario MarsService template is parameterised on.
#[derive(Debug, Clone)]
pub(crate) struct ScenarioOptions {
    pub(crate) runtime_replicas: u32,
}

impl Default for ScenarioOptions {
    fn default() -> Self {
        Self { runtime_replicas: 1 }
    }
}

impl Scenario {
    pub(crate) async fn up(prefix: &str) -> Result<Self> {
        Self::up_with(prefix, ScenarioOptions::default()).await
    }

    pub(crate) async fn up_with(prefix: &str, opts: ScenarioOptions) -> Result<Self> {
        let client = cluster::client().await?;
        let ns = NamespaceGuard::create(client.clone(), prefix).await?;

        let disc = deploy::discovery(client.clone()).await?;
        let mtmpl = manifests_dir();

        // seaweedfs first; the bundled bucket-init Job creates mars-artifacts
        // (mars-store-s3 never calls CreateBucket) and the Secret with static
        // AK/SK is part of the same manifest, so MarsService can come up next.
        deploy::apply_template(
            client.clone(),
            &disc,
            &ns.name,
            mtmpl.join("seaweedfs.yaml.tmpl"),
            &HashMap::new(),
        )
        .await
        .context("apply seaweedfs manifest")?;
        wait::deployment_ready(client.clone(), &ns.name, "seaweedfs", Duration::from_secs(120)).await?;
        wait::job_succeeded(
            client.clone(),
            &ns.name,
            "seaweedfs-bucket-init",
            Duration::from_secs(120),
        )
        .await?;

        // postgis in parallel with the fixture loader's setup steps would be
        // ideal; for simplicity, serial.
        deploy::apply_template(
            client.clone(),
            &disc,
            &ns.name,
            mtmpl.join("postgis.yaml.tmpl"),
            &HashMap::new(),
        )
        .await
        .context("apply postgis manifest")?;
        wait::deployment_ready(client.clone(), &ns.name, "postgis", Duration::from_secs(120)).await?;

        // fixture loader. the dump lives on the host at the path returned by
        // `host_fixture_path()` and is exposed to the node via the kind extra-
        // mount in tests/e2e/kind.yaml.tmpl; the loader Job consumes it through a
        // hostPath. the assert + replication SQL come from a driver-built
        // ConfigMap so the template stays free of multi-line interpolation.
        let dump = fixtures::host_fixture_path()?;
        let dump_filename = fixtures::fixture_filename(&dump)?;
        fixtures::apply_sql_configmap(client.clone(), &ns.name).await?;
        fixtures::apply_images_configmap(client.clone(), &ns.name).await?;
        let mut loader_vars = HashMap::new();
        loader_vars.insert("FIXTURE_FILENAME", dump_filename.as_str());
        deploy::apply_template(
            client.clone(),
            &disc,
            &ns.name,
            mtmpl.join("fixture-loader.yaml.tmpl"),
            &loader_vars,
        )
        .await
        .context("apply fixture-loader manifest")?;
        wait::job_succeeded(client.clone(), &ns.name, "fixture-loader", Duration::from_secs(600)).await?;

        // MarsService - the operator (already running cluster-wide) reconciles
        // this into ConfigMap + PVCs + compiler/runtime Deployments + Service.
        // The operator owns image construction now; only runtime replicas
        // remain template-substituted.
        let runtime_replicas = opts.runtime_replicas.to_string();
        let mut vars = HashMap::new();
        vars.insert("RUNTIME_REPLICAS", runtime_replicas.as_str());
        deploy::apply_template(
            client.clone(),
            &disc,
            &ns.name,
            mtmpl.join("marsservice.yaml.tmpl"),
            &vars,
        )
        .await
        .context("apply MarsService manifest")?;

        // wait for the operator-rendered runtime Deployment to have ready
        // replicas before returning. otherwise per-test `wait::until` loops
        // hit the api-server service proxy while the Service still has no
        // endpoints, producing a 503 ERROR log per poll. names follow the
        // child-builder convention `{svc}-{role}` (bin/mars-operator/src/
        // children/labels.rs).
        wait::deployment_ready(client.clone(), &ns.name, "mars-e2e-runtime", Duration::from_secs(300)).await?;

        Ok(Self {
            client,
            ns,
            extras: Vec::new(),
        })
    }

    /// stand up the bootstrap-flow scenario: same base (seaweedfs + postgis +
    /// fixture) plus an admin Secret in the operator namespace and a parallel
    /// MarsServiceCluster whose source catalog declares `bootstrap:` so the
    /// operator runs `mars setup` against the live postgres before the
    /// runtime is admitted.
    pub(crate) async fn up_bootstrap(prefix: &str) -> Result<Self> {
        let client = cluster::client().await?;
        let ns = NamespaceGuard::create(client.clone(), prefix).await?;
        let disc = deploy::discovery(client.clone()).await?;
        let mtmpl = manifests_dir();

        deploy::apply_template(
            client.clone(),
            &disc,
            &ns.name,
            mtmpl.join("seaweedfs.yaml.tmpl"),
            &HashMap::new(),
        )
        .await
        .context("apply seaweedfs manifest")?;
        wait::deployment_ready(client.clone(), &ns.name, "seaweedfs", Duration::from_secs(120)).await?;
        wait::job_succeeded(
            client.clone(),
            &ns.name,
            "seaweedfs-bucket-init",
            Duration::from_secs(120),
        )
        .await?;

        deploy::apply_template(
            client.clone(),
            &disc,
            &ns.name,
            mtmpl.join("postgis.yaml.tmpl"),
            &HashMap::new(),
        )
        .await
        .context("apply postgis manifest")?;
        wait::deployment_ready(client.clone(), &ns.name, "postgis", Duration::from_secs(120)).await?;

        let dump = fixtures::host_fixture_path()?;
        let dump_filename = fixtures::fixture_filename(&dump)?;
        fixtures::apply_sql_configmap(client.clone(), &ns.name).await?;
        fixtures::apply_images_configmap(client.clone(), &ns.name).await?;
        let mut loader_vars = HashMap::new();
        loader_vars.insert("FIXTURE_FILENAME", dump_filename.as_str());
        deploy::apply_template(
            client.clone(),
            &disc,
            &ns.name,
            mtmpl.join("fixture-loader.yaml.tmpl"),
            &loader_vars,
        )
        .await
        .context("apply fixture-loader manifest")?;
        wait::job_succeeded(client.clone(), &ns.name, "fixture-loader", Duration::from_secs(600)).await?;

        // admin Secret in the operator namespace; the cluster reconciler
        // resolves adminSecretRef there. host is FQDN'd to the test ns since
        // mars-operator-system cannot resolve `postgis` by short name.
        let mut secret_vars = HashMap::new();
        secret_vars.insert("OPERATOR_NS", OPERATOR_NS);
        secret_vars.insert("TEST_NS", ns.name.as_str());
        deploy::apply_template(
            client.clone(),
            &disc,
            OPERATOR_NS,
            mtmpl.join("bootstrap-admin-secret.yaml.tmpl"),
            &secret_vars,
        )
        .await
        .context("apply bootstrap-admin Secret")?;
        let mut extras = vec![Cleanup::Secret {
            name: BOOTSTRAP_ADMIN_SECRET.into(),
            ns: OPERATOR_NS.into(),
        }];

        // MarsServiceCluster + MarsService. cluster CR is cluster-scoped so
        // we register an explicit cleanup; the namespaced MarsService is
        // covered by the ns cascade.
        let mut cluster_vars = HashMap::new();
        cluster_vars.insert("TEST_NS", ns.name.as_str());
        deploy::apply_template(
            client.clone(),
            &disc,
            &ns.name,
            mtmpl.join("marsservice-bootstrap.yaml.tmpl"),
            &cluster_vars,
        )
        .await
        .context("apply bootstrap MarsService manifest")?;
        extras.push(Cleanup::MarsServiceCluster {
            name: BOOTSTRAP_CLUSTER_NAME.into(),
        });

        wait::deployment_ready(
            client.clone(),
            &ns.name,
            &format!("{BOOTSTRAP_SERVICE_NAME}-runtime"),
            Duration::from_secs(420),
        )
        .await?;

        Ok(Self { client, ns, extras })
    }
}

impl Drop for Scenario {
    fn drop(&mut self) {
        if std::env::var_os("MARS_E2E_KEEP").is_some() {
            return;
        }
        let extras = std::mem::take(&mut self.extras);
        if extras.is_empty() {
            return;
        }
        let client = self.client.clone();
        // mirror NamespaceGuard's pattern: spawn a thread + fresh runtime so
        // Drop works outside the test's async context. fields drop in reverse
        // declaration order, so this runs before NamespaceGuard's ns delete,
        // which is what we want (cluster CR / operator-ns secret are not
        // bounded by the ns cascade).
        let _ = std::thread::spawn(move || {
            let rt = match tokio::runtime::Runtime::new() {
                Ok(rt) => rt,
                Err(e) => {
                    tracing::warn!(error = %e, "scenario drop: cannot spin tokio runtime");
                    return;
                }
            };
            rt.block_on(async move {
                for c in extras {
                    cleanup_one(client.clone(), c).await;
                }
            });
        })
        .join();
    }
}

async fn cleanup_one(client: Arc<kube::Client>, c: Cleanup) {
    match c {
        Cleanup::Secret { name, ns } => {
            let api: Api<Secret> = Api::namespaced((*client).clone(), &ns);
            match api.delete(&name, &DeleteParams::background()).await {
                Ok(_) => info!(%name, %ns, "scenario drop: deleted Secret"),
                Err(e) => tracing::warn!(%name, %ns, error = %e, "scenario drop: Secret delete failed"),
            }
        }
        Cleanup::MarsServiceCluster { name } => {
            let mut ar = ApiResource::from_gvk(&GroupVersionKind::gvk(
                "mars.forn.dk",
                "v1alpha1",
                "MarsServiceCluster",
            ));
            ar.plural = "marsserviceclusters".into();
            let api: Api<DynamicObject> = Api::all_with((*client).clone(), &ar);
            // foreground propagation + poll-for-404: the operator finalizer
            // gates GC on a teardown Job, so the next test in the same
            // process MUST see the CR fully gone before re-applying it.
            match api.delete(&name, &DeleteParams::foreground()).await {
                Ok(_) => info!(%name, "scenario drop: requested MarsServiceCluster delete"),
                Err(kube::Error::Api(e)) if e.code == 404 => return,
                Err(e) => {
                    tracing::warn!(%name, error = %e, "scenario drop: cluster delete failed");
                    return;
                }
            }
            let deadline = std::time::Instant::now() + Duration::from_secs(240);
            loop {
                match api.get_opt(&name).await {
                    Ok(None) => {
                        info!(%name, "scenario drop: MarsServiceCluster fully deleted");
                        return;
                    }
                    Ok(Some(_)) if std::time::Instant::now() >= deadline => {
                        tracing::warn!(
                            %name,
                            "scenario drop: timed out waiting for MarsServiceCluster deletion (finalizer wedged?)"
                        );
                        return;
                    }
                    Ok(Some(_)) => tokio::time::sleep(Duration::from_secs(2)).await,
                    Err(kube::Error::Api(e)) if e.code == 404 => return,
                    Err(e) => {
                        tracing::warn!(%name, error = %e, "scenario drop: get during delete-wait failed");
                        return;
                    }
                }
            }
        }
    }
}

fn manifests_dir() -> PathBuf {
    // tests/e2e is the crate root at run-time; manifests are siblings of src/.
    std::env::current_dir()
        .ok()
        .map(|p| p.join("manifests"))
        .unwrap_or_else(|| PathBuf::from("manifests"))
}

// silence unused-anyhow import in narrow configurations.
#[allow(dead_code)]
fn _unused() -> Result<()> {
    Err(anyhow!("not used"))
}
