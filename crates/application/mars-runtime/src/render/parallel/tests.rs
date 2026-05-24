#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_observability::Metrics;
use mars_render_port::{Canvas, DrawOp, EncodeError, Encoder, Pixmap, RenderError, Renderer, TextMetrics};
use mars_style::ResolvedLabelStyle;
use mars_types::ImageFormat;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::paint_layers_and_encode;

/// renderer fake that records per-call op counts and synthesises a uniform
/// pixmap so composite can run. lets the test assert one paint call fires
/// per layer and `composite` sees exactly `layers.len()` inputs.
#[derive(Debug, Default)]
struct LayerCountingRenderer {
    layer_ops: Arc<parking_lot::Mutex<Vec<usize>>>,
    composite_inputs: AtomicUsize,
}

impl Renderer for LayerCountingRenderer {
    fn render(&self, canvas: Canvas, ops: &[DrawOp]) -> Result<Pixmap, RenderError> {
        self.layer_ops.lock().push(ops.len());
        let n = canvas.width as usize * canvas.height as usize * 4;
        Ok(Pixmap::new_owned(canvas.width, canvas.height, vec![0u8; n]))
    }
    fn composite(&self, canvas: Canvas, layers: &[&Pixmap]) -> Result<Pixmap, RenderError> {
        self.composite_inputs.fetch_add(layers.len(), Ordering::Relaxed);
        let n = canvas.width as usize * canvas.height as usize * 4;
        Ok(Pixmap::new_owned(canvas.width, canvas.height, vec![0u8; n]))
    }
    fn measure_text(&self, _text: &str, _style: &ResolvedLabelStyle) -> Result<TextMetrics, RenderError> {
        Ok(TextMetrics {
            advance_x: 0.0,
            ascent: 0.0,
            descent: 0.0,
        })
    }
}

#[derive(Debug)]
struct SizeEncoder;
impl Encoder for SizeEncoder {
    fn encode(&self, pixmap: &Pixmap, _format: ImageFormat) -> Result<Vec<u8>, EncodeError> {
        Ok(vec![0u8; pixmap.premultiplied_rgba().len()])
    }
}

#[test]
fn paints_each_layer_then_composites_in_order() {
    let renderer = LayerCountingRenderer::default();
    let encoder = SizeEncoder;
    let metrics = Metrics::new().unwrap();
    let canvas = Canvas {
        width: 4,
        height: 4,
        background: None,
    };
    let layers = vec![vec![], vec![], vec![]];
    let bytes =
        paint_layers_and_encode(&renderer, &encoder, &metrics, canvas, &layers, ImageFormat::Png, 0).expect("paint");
    assert_eq!(renderer.layer_ops.lock().len(), 3, "one paint call per layer");
    assert_eq!(
        renderer.composite_inputs.load(Ordering::Relaxed),
        3,
        "all layers composited"
    );
    assert_eq!(bytes.len(), 4 * 4 * 4);
}
