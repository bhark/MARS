//! End-to-end coverage of the postgis bootstrap flow: the cluster reconciler
//! resolves an admin DSN out of the operator namespace, runs a `mars setup`
//! Job that provisions role + grants + publication + slot against the live
//! postgis, mirrors the generated runtime password into a per-MarsService
//! Secret, and gates the runtime Deployment on the resulting
//! BootstrapReady=True condition. `g_bootstrap_gate.rs` covers the
//! NoBootstrapNeeded short-circuit; this file covers the full provisioning
//! path the unit tests can't reach (Job-against-real-postgres, mirror Secret
//! shape, plan-hash invalidation on admin-secret rotation).

use anyhow::{Context, Result, anyhow};
use k8s_openapi::api::batch::v1::Job;
use k8s_openapi::api::core::v1::{Container, EnvVar, Pod, PodSpec, PodTemplateSpec, Secret};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kube::Api;
use kube::api::{
    ApiResource, DeleteParams, DynamicObject, GroupVersionKind, ListParams, Patch, PatchParams, PostParams,
};
use mars_e2e_kind::wait;
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::scenario::{BOOTSTRAP_ADMIN_SECRET, BOOTSTRAP_CLUSTER_NAME, BOOTSTRAP_SERVICE_NAME, OPERATOR_NS, Scenario};

const PUBLICATION: &str = "mars_e2e_bootstrap_pub";
const SLOT: &str = "mars_e2e_bootstrap_slot";
const PROVISIONED_ROLE: &str = "bootstrap_role";

/// Test A — happy path. After `up_bootstrap` returns (which already waits
/// for the runtime Deployment to come up), assert:
///   1. Cluster + service `BootstrapReady=True` with the expected reasons
///   2. Postgres state matches: role exists, publication includes the
///      e2e_source schema, replication slot is present
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bootstrap_happy_path_provisions_postgres() -> Result<()> {
    let scenario = Scenario::up_bootstrap("bs-happy").await?;
    let client = mars_e2e_kind::cluster::client().await?;

    wait::until(
        "MarsServiceCluster BootstrapReady=True / AllSourcesReady",
        Duration::from_secs(180),
        || async {
            let api: Api<DynamicObject> = cluster_api(&client);
            let cr = api.get(BOOTSTRAP_CLUSTER_NAME).await?;
            Ok(match bootstrap_ready_condition(&cr) {
                Some(("True", "AllSourcesReady")) => Some(()),
                _ => None,
            })
        },
    )
    .await
    .context("cluster BootstrapReady=True")?;

    wait::until("MarsService BootstrapReady=True", Duration::from_secs(180), || async {
        let api: Api<DynamicObject> = service_api(&client, &scenario.ns.name);
        let cr = api.get(BOOTSTRAP_SERVICE_NAME).await?;
        Ok(match bootstrap_ready_condition(&cr) {
            Some(("True", _)) => Some(()),
            _ => None,
        })
    })
    .await
    .context("service BootstrapReady=True")?;

    run_assert_sql(
        client.clone(),
        &scenario.ns.name,
        "assert-bootstrap-state",
        ASSERT_PROVISIONED_SQL,
    )
    .await
    .context("assert postgres state matches provisioned plan")?;

    Ok(())
}

/// Test B — runtime pod env. The operator mirrors the cluster-owned runtime
/// password Secret into the MarsService namespace; the runtime children
/// project it as `MARS_RUNTIME_PASSWORD` via secretKeyRef. Verify both
/// pieces: the env var is projected from the expected mirror Secret, and the
/// mirror Secret holds a non-empty password keyed under `password`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn runtime_pod_consumes_mirrored_runtime_password() -> Result<()> {
    let scenario = Scenario::up_bootstrap("bs-env").await?;
    let client = mars_e2e_kind::cluster::client().await?;
    let ns = &scenario.ns.name;

    // mirror name is `{cluster}-{source_id}-runtime-credentials`
    // (see bin/mars-operator/src/children/runtime_credentials.rs:156).
    let mirror_name = format!("{BOOTSTRAP_CLUSTER_NAME}-default-runtime-credentials");

    let pods: Api<Pod> = Api::namespaced((*client).clone(), ns);
    // operator labels children with (instance=<svc>, component=runtime|compiler|bootstrap)
    // per bin/mars-operator/src/children/labels.rs:74.
    let selector = format!("app.kubernetes.io/instance={BOOTSTRAP_SERVICE_NAME},app.kubernetes.io/component=runtime");
    let lp = ListParams::default().labels(&selector);
    let list = pods.list(&lp).await?;
    if list.items.is_empty() {
        return Err(anyhow!("no runtime pods found matching {selector}"));
    }

    for pod in &list.items {
        let containers = pod.spec.as_ref().map(|s| s.containers.as_slice()).unwrap_or(&[]);
        let env = containers
            .iter()
            .flat_map(|c| c.env.iter().flatten())
            .collect::<Vec<&EnvVar>>();
        let var = env.iter().find(|v| v.name == "MARS_RUNTIME_PASSWORD").ok_or_else(|| {
            anyhow!(
                "MARS_RUNTIME_PASSWORD not set on pod {}",
                pod.metadata.name.as_deref().unwrap_or("?")
            )
        })?;
        let sref = var
            .value_from
            .as_ref()
            .and_then(|vs| vs.secret_key_ref.as_ref())
            .ok_or_else(|| anyhow!("MARS_RUNTIME_PASSWORD is not secretKeyRef-sourced"))?;
        if sref.name != mirror_name {
            return Err(anyhow!(
                "MARS_RUNTIME_PASSWORD secretKeyRef.name={} expected {mirror_name}",
                sref.name
            ));
        }
        if sref.key != "password" {
            return Err(anyhow!(
                "MARS_RUNTIME_PASSWORD secretKeyRef.key={} expected 'password'",
                sref.key
            ));
        }
    }

    let secrets: Api<Secret> = Api::namespaced((*client).clone(), ns);
    let mirror = secrets
        .get(&mirror_name)
        .await
        .with_context(|| format!("read mirrored runtime password Secret {ns}/{mirror_name}"))?;
    let data = mirror.data.unwrap_or_default();
    let pw = data
        .get("password")
        .ok_or_else(|| anyhow!("mirrored Secret missing `password` key"))?;
    if pw.0.is_empty() {
        return Err(anyhow!("mirrored runtime password is empty"));
    }
    // generated by ensure_runtime_password_secret with 32 alphanumeric chars
    // (see bin/mars-operator/src/cluster_reconcile/secrets.rs:180)
    if pw.0.len() != 32 {
        return Err(anyhow!("mirrored password length={} expected 32", pw.0.len()));
    }

    Ok(())
}

/// Test C — admin secret rotation. The cluster plan hash includes the admin
/// Secret's resource_version (see
/// `bin/mars-operator/src/cluster_reconcile/plan.rs:148`). A no-op
/// annotation patch bumps that rv and must drive a fresh bootstrap Job with
/// a new hash-suffixed name. The new Job must succeed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn admin_secret_rotation_drives_new_bootstrap_job() -> Result<()> {
    // bind keeps the scenario alive until the test ends (Drop tears down the
    // cluster CR + operator-ns admin Secret).
    let _scenario = Scenario::up_bootstrap("bs-rotate").await?;
    let client = mars_e2e_kind::cluster::client().await?;

    let cluster_api = cluster_api(&client);
    let initial_job = wait::until(
        "initial bootstrap Job name from cluster status",
        Duration::from_secs(180),
        || async {
            let cr = cluster_api.get(BOOTSTRAP_CLUSTER_NAME).await?;
            Ok(cluster_source_job_name(&cr, "default"))
        },
    )
    .await?;

    let secrets: Api<Secret> = Api::namespaced((*client).clone(), OPERATOR_NS);
    // merge patch (RFC 7396) rather than SSA - SSA with the same field
    // manager as the original apply would re-claim ownership of stringData
    // and, since this patch omits it, would drop the DSN.
    let patch = json!({
        "metadata": {
            "annotations": { "mars.forn.dk/e2e-rotate": now_token() }
        }
    });
    secrets
        .patch(BOOTSTRAP_ADMIN_SECRET, &PatchParams::default(), &Patch::Merge(&patch))
        .await
        .context("annotate admin Secret to bump resource version")?;

    let new_job = wait::until(
        "bootstrap Job name to change after admin rotation",
        Duration::from_secs(180),
        || async {
            let cr = cluster_api.get(BOOTSTRAP_CLUSTER_NAME).await?;
            let cur = cluster_source_job_name(&cr, "default");
            Ok(cur.filter(|n| n != &initial_job))
        },
    )
    .await?;

    // bootstrap Jobs land in the operator namespace
    wait::job_succeeded(client.clone(), OPERATOR_NS, &new_job, Duration::from_secs(180))
        .await
        .with_context(|| format!("rotated bootstrap Job {OPERATOR_NS}/{new_job} did not succeed"))?;

    Ok(())
}

/// Test D — finalizer-driven delete cascade. After a healthy bootstrap, an
/// explicit foreground delete of the cluster CR must:
///   1. Park the cluster CR with `metadata.finalizers` containing the
///      operator finalizer (deletionTimestamp set; CR still around).
///   2. Spawn a teardown Job in the operator namespace that successfully
///      drops the publication + slot.
///   3. Remove the finalizer, allowing the cluster CR to fully disappear.
///   4. Leave no replication slot / publication in postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn delete_cascade_drops_postgres_state() -> Result<()> {
    let scenario = Scenario::up_bootstrap("bs-delete").await?;
    let client = mars_e2e_kind::cluster::client().await?;

    wait::until(
        "MarsServiceCluster BootstrapReady=True / AllSourcesReady",
        Duration::from_secs(180),
        || async {
            let api: Api<DynamicObject> = cluster_api(&client);
            let cr = api.get(BOOTSTRAP_CLUSTER_NAME).await?;
            Ok(match bootstrap_ready_condition(&cr) {
                Some(("True", "AllSourcesReady")) => Some(()),
                _ => None,
            })
        },
    )
    .await
    .context("cluster BootstrapReady=True before delete")?;

    // foreground delete: K8s blocks deletion completion until our operator
    // finalizer is cleared. the call returns once the request is accepted.
    let api: Api<DynamicObject> = cluster_api(&client);
    api.delete(BOOTSTRAP_CLUSTER_NAME, &DeleteParams::foreground())
        .await
        .context("foreground delete MarsServiceCluster")?;

    // observe the finalizer briefly to prove the operator owns deletion.
    let saw_finalizer = wait::until(
        "operator finalizer attached to terminating cluster CR",
        Duration::from_secs(60),
        || async {
            let cr = api.get_opt(BOOTSTRAP_CLUSTER_NAME).await?;
            Ok(cr.and_then(|c| {
                let finalizers = c.metadata.finalizers.unwrap_or_default();
                if finalizers.iter().any(|f| f == "mars.forn.dk/cluster-teardown") {
                    Some(())
                } else {
                    None
                }
            }))
        },
    )
    .await;
    // finalizer may have already cleared by the time we look; that means the
    // teardown ran fast, which is the happy outcome - only fail if we never
    // even saw the CR with the finalizer attached AND the CR is still around.
    if saw_finalizer.is_err()
        && let Ok(Some(_)) = api.get_opt(BOOTSTRAP_CLUSTER_NAME).await
    {
        return Err(anyhow!(
            "cluster CR still present but finalizer never observed within timeout"
        ));
    }

    // wait for the cluster CR to be fully gone.
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        match api.get_opt(BOOTSTRAP_CLUSTER_NAME).await? {
            None => break,
            Some(_) if Instant::now() >= deadline => {
                return Err(anyhow!("cluster CR did not finish deleting within 180s"));
            }
            Some(_) => tokio::time::sleep(Duration::from_secs(2)).await,
        }
    }

    // postgres-side: the publication and slot must be gone. role stays
    // because TeardownPolicy.role defaults to false.
    run_assert_sql(
        client.clone(),
        &scenario.ns.name,
        "assert-teardown-state",
        ASSERT_TORN_DOWN_SQL,
    )
    .await
    .context("assert postgres state matches teardown plan")?;

    Ok(())
}

/// Test E — finalizer install on first reconcile. The operator must attach
/// `mars.forn.dk/cluster-teardown` to a live (non-terminating) cluster CR so
/// deletion is always gated on postgres-side teardown. Regression guard for a
/// production incident where the CR had empty `.metadata.finalizers` and
/// vanished on delete with no Terminating phase. Unlike Test D this asserts on
/// the steady-state object, not the brief teardown window, so it is not racy.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn finalizer_present_after_first_reconcile() -> Result<()> {
    let _scenario = Scenario::up_bootstrap("bs-finalizer").await?;
    let client = mars_e2e_kind::cluster::client().await?;
    let api: Api<DynamicObject> = cluster_api(&client);

    wait::until(
        "cluster-teardown finalizer present on live cluster CR",
        Duration::from_secs(120),
        || async {
            let cr = api.get(BOOTSTRAP_CLUSTER_NAME).await?;
            // must be a live object: deletionTimestamp unset.
            if cr.metadata.deletion_timestamp.is_some() {
                return Ok(None);
            }
            let has = cr
                .metadata
                .finalizers
                .as_ref()
                .is_some_and(|f| f.iter().any(|x| x == "mars.forn.dk/cluster-teardown"));
            Ok(has.then_some(()))
        },
    )
    .await
    .context("operator did not install cluster-teardown finalizer on first reconcile")?;

    Ok(())
}

const ASSERT_TORN_DOWN_SQL: &str = r#"
DO $$
BEGIN
  IF EXISTS (SELECT 1 FROM pg_publication WHERE pubname = 'mars_e2e_bootstrap_pub') THEN
    RAISE EXCEPTION 'expected publication mars_e2e_bootstrap_pub to be dropped';
  END IF;
  IF EXISTS (SELECT 1 FROM pg_replication_slots WHERE slot_name = 'mars_e2e_bootstrap_slot') THEN
    RAISE EXCEPTION 'expected replication slot mars_e2e_bootstrap_slot to be dropped';
  END IF;
END
$$;
"#;

const ASSERT_PROVISIONED_SQL: &str = r#"
DO $$
BEGIN
  IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'bootstrap_role') THEN
    RAISE EXCEPTION 'expected role bootstrap_role to exist';
  END IF;
  IF NOT EXISTS (SELECT 1 FROM pg_publication WHERE pubname = 'mars_e2e_bootstrap_pub') THEN
    RAISE EXCEPTION 'expected publication mars_e2e_bootstrap_pub to exist';
  END IF;
  IF NOT EXISTS (
    SELECT 1 FROM pg_publication p
    JOIN pg_publication_namespace pn ON pn.pnpubid = p.oid
    JOIN pg_namespace n ON n.oid = pn.pnnspid
    WHERE p.pubname = 'mars_e2e_bootstrap_pub' AND n.nspname = 'e2e_source'
  ) THEN
    RAISE EXCEPTION 'publication mars_e2e_bootstrap_pub does not include schema e2e_source';
  END IF;
  IF NOT EXISTS (SELECT 1 FROM pg_replication_slots WHERE slot_name = 'mars_e2e_bootstrap_slot') THEN
    RAISE EXCEPTION 'expected replication slot mars_e2e_bootstrap_slot to exist';
  END IF;
END
$$;
"#;

/// Spawn a one-shot psql Job in the test namespace and wait for it to
/// succeed. Uses the postgis image so psql is preinstalled. Assertion
/// failure surfaces as a non-zero exit (via `ON_ERROR_STOP=1` + RAISE
/// EXCEPTION), which turns into `status.failed >= 1` and a clear error.
async fn run_assert_sql(client: Arc<kube::Client>, ns: &str, name: &str, sql: &str) -> Result<()> {
    let job = Job {
        metadata: ObjectMeta {
            name: Some(name.into()),
            namespace: Some(ns.into()),
            ..Default::default()
        },
        spec: Some(k8s_openapi::api::batch::v1::JobSpec {
            backoff_limit: Some(0),
            ttl_seconds_after_finished: Some(120),
            template: PodTemplateSpec {
                metadata: Some(ObjectMeta {
                    labels: Some([("app.kubernetes.io/name".into(), name.into())].into_iter().collect()),
                    ..Default::default()
                }),
                spec: Some(PodSpec {
                    restart_policy: Some("Never".into()),
                    containers: vec![Container {
                        name: "psql".into(),
                        image: Some("postgis/postgis:18-3.6".into()),
                        command: Some(vec!["psql".into()]),
                        args: Some(vec![
                            "-v".into(),
                            "ON_ERROR_STOP=1".into(),
                            "-h".into(),
                            "postgis".into(),
                            "-U".into(),
                            "bootstrap_admin".into(),
                            "-d".into(),
                            "mars".into(),
                            "-c".into(),
                            sql.into(),
                        ]),
                        env: Some(vec![EnvVar {
                            name: "PGPASSWORD".into(),
                            value: Some("bootstrap_admin".into()),
                            ..Default::default()
                        }]),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
            },
            ..Default::default()
        }),
        ..Default::default()
    };
    let api: Api<Job> = Api::namespaced((*client).clone(), ns);
    // ignore AlreadyExists from a prior failed attempt within the same test
    // namespace; subsequent wait checks the freshly-named Job either way.
    let _ = api.create(&PostParams::default(), &job).await;
    wait::job_succeeded(client.clone(), ns, name, Duration::from_secs(120)).await?;
    let _ = api.delete(name, &DeleteParams::background()).await;
    Ok(())
}

fn cluster_api(client: &Arc<kube::Client>) -> Api<DynamicObject> {
    let mut ar = ApiResource::from_gvk(&GroupVersionKind::gvk("mars.forn.dk", "v1alpha1", "MarsServiceCluster"));
    ar.plural = "marsserviceclusters".into();
    Api::all_with((**client).clone(), &ar)
}

fn service_api(client: &Arc<kube::Client>, ns: &str) -> Api<DynamicObject> {
    let mut ar = ApiResource::from_gvk(&GroupVersionKind::gvk("mars.forn.dk", "v1alpha1", "MarsService"));
    ar.plural = "marsservices".into();
    Api::namespaced_with((**client).clone(), ns, &ar)
}

fn bootstrap_ready_condition(cr: &DynamicObject) -> Option<(&str, &str)> {
    let conditions = cr.data.get("status")?.get("conditions")?.as_array()?;
    let cond = conditions
        .iter()
        .find(|c| c.get("type").and_then(|v| v.as_str()) == Some("BootstrapReady"))?;
    let status = cond.get("status").and_then(|v| v.as_str())?;
    let reason = cond.get("reason").and_then(|v| v.as_str()).unwrap_or("");
    Some((status, reason))
}

fn cluster_source_job_name(cr: &DynamicObject, source_id: &str) -> Option<String> {
    cr.data
        .get("status")?
        .get("sources")?
        .as_array()?
        .iter()
        .find(|s| s.get("id").and_then(|v| v.as_str()) == Some(source_id))
        .and_then(|s| s.get("jobName"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn now_token() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| format!("{}", d.as_nanos()))
        .unwrap_or_else(|_| "0".into())
}

#[allow(dead_code)]
fn _silence(_: &str) {
    let _ = PUBLICATION;
    let _ = SLOT;
    let _ = PROVISIONED_ROLE;
}
