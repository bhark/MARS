#![allow(clippy::unwrap_used)]

use mars_config::ServiceOp;
use mars_types::LayerId;

use super::*;

#[tokio::test]
async fn wms_error_emits_per_protocol_counter() {
    let metrics = mars_observability::Metrics::new().unwrap();
    let _ = wms_error_response(WmsVersion::V130, &metrics, mars_wms::WmsError::MissingParam("LAYERS"));
    let _ = wms_error_response(
        WmsVersion::V130,
        &metrics,
        mars_wms::WmsError::InvalidParam {
            name: "WIDTH",
            reason: "negative".to_owned(),
        },
    );
    let text = metrics.encode_text().unwrap();
    assert!(text.contains("mars_wms_error_total"), "{text}");
    assert!(text.contains(r#"code="missing_param""#), "{text}");
    assert!(text.contains(r#"code="invalid_param""#), "{text}");
}

#[tokio::test]
async fn wmts_error_emits_per_protocol_counter() {
    let metrics = mars_observability::Metrics::new().unwrap();
    let _ = wmts_error_response(&metrics, mars_wmts::WmtsError::MissingParam("LAYER"));
    let text = metrics.encode_text().unwrap();
    assert!(text.contains("mars_wmts_error_total"), "{text}");
    assert!(text.contains(r#"code="missing_param""#), "{text}");
}

#[tokio::test]
async fn operation_not_permitted_maps_to_403_with_operation_not_supported() {
    let e = mars_wms::WmsError::OperationNotPermitted {
        layer: LayerId::new("roads"),
        op: ServiceOp::WmsGetMap,
    };
    let metrics = mars_observability::Metrics::new().unwrap();
    let resp = wms_error_response(WmsVersion::V130, &metrics, e);
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    let body = std::str::from_utf8(&bytes).unwrap();
    assert!(body.contains("ServiceException"));
    assert!(body.contains("code=\"OperationNotSupported\""));
    assert!(body.contains("roads"));
}
