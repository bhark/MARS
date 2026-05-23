//! Operator-side interfaces overlay: the marsservice template carries
//! `spec.interfaces.wfs.enabled = true` (set outside the inline render
//! definition), so the operator must merge it through compose into the
//! runnable Config and the runtime must mount /wfs. asserting on
//! GetCapabilities proves the CRD->compose->runtime path is wired
//! end-to-end.

use anyhow::{Result, anyhow};
use mars_e2e_kind::{http, wait};
use std::time::Duration;

use super::scenario::Scenario;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wfs_capabilities_responds_when_enabled_via_spec_overlay() -> Result<()> {
    let scenario = Scenario::up("interfaces").await?;
    let client = scenario.client.clone();
    let ns = &scenario.ns.name;

    wait::until("runtime /readyz returns 200", Duration::from_secs(300), || async {
        let r = http::get(client.clone(), ns, "mars-e2e-runtime", 8080, "/readyz").await?;
        if r.status == 200 { Ok(Some(())) } else { Ok(None) }
    })
    .await?;

    let caps = http::get(
        client.clone(),
        ns,
        "mars-e2e-runtime",
        8080,
        "/wfs?service=WFS&version=2.0.0&request=GetCapabilities",
    )
    .await?;
    if caps.status != 200 {
        return Err(anyhow!(
            "WFS GetCapabilities status {} body={}",
            caps.status,
            snippet_bytes(&caps.body)
        ));
    }
    let body = std::str::from_utf8(&caps.body).map_err(|e| anyhow!("capabilities body not utf-8: {e}"))?;
    if !body.contains("WFS_Capabilities") {
        return Err(anyhow!(
            "WFS GetCapabilities body missing WFS_Capabilities root: {}",
            snippet(body)
        ));
    }
    Ok(())
}

fn snippet(s: &str) -> String {
    s.chars().take(200).collect()
}

fn snippet_bytes(b: &[u8]) -> String {
    String::from_utf8_lossy(&b[..b.len().min(200)]).into_owned()
}
