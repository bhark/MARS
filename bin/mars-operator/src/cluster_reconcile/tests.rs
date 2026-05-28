#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use kube::core::ObjectMeta;
use mars_config::SourceBackend;
use serde_json::json;

use super::SecretKeyRef;
use super::jobs::{JobKind, build_job, synthesise_config};
use super::plan::{
    CatalogBootstrapPlan, cluster_bootstrap_job_name, cluster_teardown_job_name, plan_hash, plan_jobs,
    teardown_plan_hash,
};
use super::{CLUSTER_FINALIZER, needs_finalizer};
use crate::crd::cluster::{MarsServiceCluster, MarsServiceClusterSpec, TeardownPolicy};
use crate::owner::owner_reference;

fn cluster(name: &str, catalog: Vec<serde_json::Value>) -> MarsServiceCluster {
    let mut spec = MarsServiceClusterSpec::baseline_for_tests();
    spec.sources_catalog = catalog;
    MarsServiceCluster {
        metadata: ObjectMeta {
            name: Some(name.into()),
            uid: Some("00000000-0000-0000-0000-000000000099".into()),
            ..ObjectMeta::default()
        },
        spec,
        status: None,
    }
}

fn postgis_source_with_bootstrap(id: &str) -> serde_json::Value {
    json!({
        "id": id,
        "native_crs": "EPSG:25832",
        "type": "postgis",
        "dsn": "postgresql://catalog/db",
        "change_feed": {
            "type": "pgoutput",
            "publication": "mars_pub",
            "slot": "mars_slot"
        },
        "bootstrap": {
            "enabled": true,
            "adminSecretRef": { "name": "admin", "key": "dsn" },
            "role": "mars_replicator",
            "schemas": ["public", "geo"]
        }
    })
}

fn postgis_source_no_bootstrap(id: &str) -> serde_json::Value {
    json!({
        "id": id,
        "native_crs": "EPSG:25832",
        "type": "postgis",
        "dsn": "postgresql://catalog/db"
    })
}

#[test]
fn plan_jobs_picks_only_entries_with_bootstrap() {
    let cr = cluster(
        "prod-eu",
        vec![
            postgis_source_with_bootstrap("kf_postgis"),
            postgis_source_no_bootstrap("ogr_pg"),
        ],
    );
    let plans = plan_jobs(&cr).expect("plan ok");
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].source_id, "kf_postgis");
    assert_eq!(plans[0].cluster_name, "prod-eu");
}

#[test]
fn plan_jobs_returns_empty_when_no_bootstrap_configured() {
    let cr = cluster(
        "prod-eu",
        vec![postgis_source_no_bootstrap("a"), postgis_source_no_bootstrap("b")],
    );
    let plans = plan_jobs(&cr).expect("plan ok");
    assert!(plans.is_empty());
}

#[test]
fn plan_jobs_skips_non_postgis_entries_with_bootstrap() {
    let mut entry = json!({
        "id": "ogr",
        "native_crs": "EPSG:25832",
        "type": "vectorfile",
        "cache_dir": "/var/cache/mars/vectorfile"
    });
    // splice a bootstrap block onto a vectorfile entry: not supported
    entry["bootstrap"] = json!({ "role": "r", "schemas": ["public"] });
    let cr = cluster("prod-eu", vec![entry]);
    let plans = plan_jobs(&cr).expect("plan ok");
    assert!(plans.is_empty());
}

#[test]
fn plan_jobs_skips_entries_that_fail_to_deserialise() {
    // missing the `type` tag means SourceBackend can't pick a variant
    let bad = json!({
        "id": "broken",
        "native_crs": "EPSG:25832",
        "bootstrap": { "role": "r", "schemas": ["s"] }
    });
    let cr = cluster("prod-eu", vec![bad]);
    let plans = plan_jobs(&cr).expect("plan ok");
    assert!(plans.is_empty());
}

#[test]
fn plan_jobs_captures_bootstrap_orchestration_knobs() {
    let entry = json!({
        "id": "kf_postgis",
        "native_crs": "EPSG:25832",
        "type": "postgis",
        "dsn": "postgresql://catalog/db",
        "change_feed": {
            "type": "pgoutput",
            "publication": "mars_pub",
            "slot": "mars_slot"
        },
        "bootstrap": {
            "enabled": false,
            "adminCredentialsRef": {
                "secretName": "pg-superuser"
            },
            "runtimePasswordSecretRef": { "name": "rt-pw", "key": "password" },
            "teardownOnDelete": { "slot": false, "publication": false, "role": false },
            "role": "mars_replicator",
            "schemas": ["public"]
        }
    });
    let cr = cluster("prod-eu", vec![entry]);
    let plans = plan_jobs(&cr).expect("plan ok");
    assert_eq!(plans.len(), 1);
    let bs = &plans[0].bootstrap;
    assert!(!bs.enabled);
    assert!(bs.admin_credentials_ref.is_some());
    assert!(bs.runtime_password_secret_ref.is_some());
    assert!(!bs.teardown_on_delete.slot);
}

#[test]
fn job_name_is_deterministic_for_identical_plan_inputs() {
    let plan = sample_plan();
    let admin = SecretKeyRef {
        name: "admin".into(),
        key: "dsn".into(),
    };
    let runtime = SecretKeyRef {
        name: "rt-pw".into(),
        key: "password".into(),
    };
    let h1 = plan_hash(&plan, &admin, "100", &runtime, "200");
    let h2 = plan_hash(&plan, &admin, "100", &runtime, "200");
    assert_eq!(h1, h2);
    assert_eq!(h1.len(), 10);
    assert_eq!(
        cluster_bootstrap_job_name(&plan.cluster_name, &plan.source_id, &h1),
        format!("prod-eu-bootstrap-kf_postgis-{h1}")
    );
}

#[test]
fn plan_hash_rolls_on_schema_change() {
    let plan = sample_plan();
    let admin = SecretKeyRef {
        name: "admin".into(),
        key: "dsn".into(),
    };
    let runtime = SecretKeyRef {
        name: "rt-pw".into(),
        key: "password".into(),
    };
    let h1 = plan_hash(&plan, &admin, "100", &runtime, "200");
    let mut other = plan.clone();
    if let SourceBackend::Postgis(pg) = &mut other.source.backend
        && let Some(bs) = pg.bootstrap.as_mut()
    {
        bs.schemas.push("extra".into());
    }
    let h2 = plan_hash(&other, &admin, "100", &runtime, "200");
    assert_ne!(h1, h2);
}

#[test]
fn plan_hash_independent_of_schema_order() {
    let mut plan = sample_plan();
    if let SourceBackend::Postgis(pg) = &mut plan.source.backend
        && let Some(bs) = pg.bootstrap.as_mut()
    {
        bs.schemas = vec!["a".into(), "b".into()];
    }
    let admin = SecretKeyRef {
        name: "admin".into(),
        key: "dsn".into(),
    };
    let runtime = SecretKeyRef {
        name: "rt-pw".into(),
        key: "password".into(),
    };
    let h1 = plan_hash(&plan, &admin, "100", &runtime, "200");

    if let SourceBackend::Postgis(pg) = &mut plan.source.backend
        && let Some(bs) = pg.bootstrap.as_mut()
    {
        bs.schemas = vec!["b".into(), "a".into()];
    }
    let h2 = plan_hash(&plan, &admin, "100", &runtime, "200");
    assert_eq!(h1, h2);
}

#[test]
fn synthesise_config_validates() {
    let plan = sample_plan();
    let cfg = synthesise_config(&plan).expect("synth ok");
    assert_eq!(cfg["service"]["name"], "prod-eu-kf_postgis-bootstrap");
    assert_eq!(cfg["sources"][0]["id"], "kf_postgis");
}

#[test]
fn force_teardown_requested_reads_annotation() {
    use super::{FORCE_TEARDOWN_ANNOTATION, force_teardown_requested};

    let mut cr = cluster("prod-eu", vec![]);
    assert!(!force_teardown_requested(&cr), "no annotations means no force");

    cr.metadata.annotations = Some([(FORCE_TEARDOWN_ANNOTATION.to_string(), "false".to_string())].into());
    assert!(!force_teardown_requested(&cr));

    cr.metadata.annotations = Some([(FORCE_TEARDOWN_ANNOTATION.to_string(), "true".to_string())].into());
    assert!(force_teardown_requested(&cr));

    // case-insensitive truthiness
    cr.metadata.annotations = Some([(FORCE_TEARDOWN_ANNOTATION.to_string(), "TRUE".to_string())].into());
    assert!(force_teardown_requested(&cr));

    // an unrelated annotation does not trip it
    cr.metadata.annotations = Some([("other".to_string(), "true".to_string())].into());
    assert!(!force_teardown_requested(&cr));
}

#[test]
fn owner_reference_carries_cluster_uid() {
    let cr = cluster("prod-eu", vec![]);
    let owner = owner_reference(&cr).expect("owner ok");
    assert_eq!(owner.kind, "MarsServiceCluster");
    assert_eq!(owner.name, "prod-eu");
    assert_eq!(owner.uid, "00000000-0000-0000-0000-000000000099");
    assert_eq!(owner.controller, Some(true));
    assert_eq!(owner.block_owner_deletion, Some(true));
}

fn meta_with(finalizers: Option<Vec<String>>, deleting: bool) -> ObjectMeta {
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
    use k8s_openapi::jiff::Timestamp;
    ObjectMeta {
        finalizers,
        deletion_timestamp: deleting.then_some(Time(Timestamp::UNIX_EPOCH)),
        ..ObjectMeta::default()
    }
}

#[test]
fn needs_finalizer_when_absent_and_live() {
    // brand-new CR: no finalizers at all.
    assert!(needs_finalizer(&meta_with(None, false), CLUSTER_FINALIZER));
    // upgrade path: pre-existing CR with an empty finalizers array.
    assert!(needs_finalizer(&meta_with(Some(vec![]), false), CLUSTER_FINALIZER));
    // upgrade path: pre-existing CR carrying only a foreign finalizer.
    assert!(needs_finalizer(
        &meta_with(Some(vec!["other.example/keep".into()]), false),
        CLUSTER_FINALIZER
    ));
}

#[test]
fn needs_finalizer_skips_when_already_present() {
    assert!(!needs_finalizer(
        &meta_with(Some(vec![CLUSTER_FINALIZER.into()]), false),
        CLUSTER_FINALIZER
    ));
    assert!(!needs_finalizer(
        &meta_with(Some(vec!["other.example/keep".into(), CLUSTER_FINALIZER.into()]), false),
        CLUSTER_FINALIZER
    ));
}

#[test]
fn needs_finalizer_skips_while_deleting() {
    // once deletion is underway, re-adding would wedge the delete; the kube
    // helper owns removal in that phase.
    assert!(!needs_finalizer(&meta_with(None, true), CLUSTER_FINALIZER));
    assert!(!needs_finalizer(&meta_with(Some(vec![]), true), CLUSTER_FINALIZER));
}

fn sample_plan() -> CatalogBootstrapPlan {
    let cr = cluster("prod-eu", vec![postgis_source_with_bootstrap("kf_postgis")]);
    let mut plans = plan_jobs(&cr).expect("plan ok");
    plans.remove(0)
}

#[test]
fn teardown_job_name_differs_from_bootstrap() {
    let plan = sample_plan();
    let admin = SecretKeyRef {
        name: "admin".into(),
        key: "dsn".into(),
    };
    let bh = plan_hash(
        &plan,
        &admin,
        "100",
        &SecretKeyRef {
            name: "rt".into(),
            key: "password".into(),
        },
        "200",
    );
    let th = teardown_plan_hash(&plan, &admin, "100");
    let b = cluster_bootstrap_job_name(&plan.cluster_name, &plan.source_id, &bh);
    let t = cluster_teardown_job_name(&plan.cluster_name, &plan.source_id, &th);
    assert!(b.contains("bootstrap"));
    assert!(t.contains("teardown"));
    assert_ne!(b, t);
}

#[test]
fn teardown_plan_hash_rolls_on_policy_flags() {
    let mut plan = sample_plan();
    let admin = SecretKeyRef {
        name: "admin".into(),
        key: "dsn".into(),
    };
    plan.bootstrap.teardown_on_delete = TeardownPolicy {
        slot: true,
        publication: true,
        role: false,
    };
    let h_default = teardown_plan_hash(&plan, &admin, "rv-1");

    plan.bootstrap.teardown_on_delete = TeardownPolicy {
        slot: true,
        publication: true,
        role: true,
    };
    let h_role = teardown_plan_hash(&plan, &admin, "rv-1");
    assert_ne!(h_default, h_role);

    plan.bootstrap.teardown_on_delete = TeardownPolicy {
        slot: false,
        publication: true,
        role: false,
    };
    let h_no_slot = teardown_plan_hash(&plan, &admin, "rv-1");
    assert_ne!(h_default, h_no_slot);
}

#[test]
fn build_job_teardown_emits_expected_args_and_no_runtime_password() {
    let plan = sample_plan();
    let owner = owner_reference(&cluster("prod-eu", vec![])).expect("owner ok");
    let admin = SecretKeyRef {
        name: "admin".into(),
        key: "dsn".into(),
    };
    let policy = TeardownPolicy {
        slot: true,
        publication: true,
        role: true,
    };
    let job = build_job(
        &plan.cluster_name,
        &plan.source_id,
        "ops",
        "prod-eu-teardown-kf_postgis-abc",
        "prod-eu-bootstrap-kf_postgis-config",
        "mars:dev",
        &admin,
        None,
        owner,
        JobKind::Teardown(&policy),
    );
    let pod = job.spec.expect("spec").template.spec.expect("podspec");
    let container = pod.containers.first().expect("one container").clone();
    let args = container.args.expect("args set");
    assert_eq!(args[0], "teardown");
    assert!(args.iter().any(|a| a == "--drop-slot"));
    assert!(args.iter().any(|a| a == "--drop-publication"));
    assert!(args.iter().any(|a| a == "--drop-role"));
    let env = container.env.expect("env set");
    assert_eq!(env.len(), 1, "teardown must not mount MARS_RUNTIME_PASSWORD");
    assert_eq!(env[0].name, "MARS_ADMIN_DSN");
}

#[test]
fn build_job_teardown_omits_optional_drops_when_policy_disabled() {
    let plan = sample_plan();
    let owner = owner_reference(&cluster("prod-eu", vec![])).expect("owner ok");
    let admin = SecretKeyRef {
        name: "admin".into(),
        key: "dsn".into(),
    };
    let policy = TeardownPolicy {
        slot: true,
        publication: false,
        role: false,
    };
    let job = build_job(
        &plan.cluster_name,
        &plan.source_id,
        "ops",
        "prod-eu-teardown-kf_postgis-abc",
        "prod-eu-bootstrap-kf_postgis-config",
        "mars:dev",
        &admin,
        None,
        owner,
        JobKind::Teardown(&policy),
    );
    let pod = job.spec.expect("spec").template.spec.expect("podspec");
    let container = pod.containers.first().expect("one container").clone();
    let args = container.args.expect("args set");
    assert!(args.iter().any(|a| a == "--drop-slot"));
    assert!(!args.iter().any(|a| a == "--drop-publication"));
    assert!(!args.iter().any(|a| a == "--drop-role"));
}

#[test]
fn build_job_bootstrap_carries_runtime_password() {
    let plan = sample_plan();
    let owner = owner_reference(&cluster("prod-eu", vec![])).expect("owner ok");
    let admin = SecretKeyRef {
        name: "admin".into(),
        key: "dsn".into(),
    };
    let rt = SecretKeyRef {
        name: "rt".into(),
        key: "password".into(),
    };
    let job = build_job(
        &plan.cluster_name,
        &plan.source_id,
        "ops",
        "prod-eu-bootstrap-kf_postgis-abc",
        "prod-eu-bootstrap-kf_postgis-config",
        "mars:dev",
        &admin,
        Some(&rt),
        owner,
        JobKind::Bootstrap,
    );
    let pod = job.spec.expect("spec").template.spec.expect("podspec");
    let container = pod.containers.first().expect("one container").clone();
    let args = container.args.expect("args set");
    assert_eq!(args, vec!["setup", "--config", "/etc/mars/mars.json"]);
    let env_names: Vec<String> = container.env.expect("env").into_iter().map(|e| e.name).collect();
    assert!(env_names.contains(&"MARS_ADMIN_DSN".into()));
    assert!(env_names.contains(&"MARS_RUNTIME_PASSWORD".into()));
}
