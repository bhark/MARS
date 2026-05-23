//! WFS 2.0 `ExceptionReport` XML builder. Schema:
//!   <ows:ExceptionReport version="2.0.0" xmlns:ows="...">
//!     <ows:Exception exceptionCode="..." [locator="..."]>
//!       <ows:ExceptionText>...</ows:ExceptionText>
//!     </ows:Exception>
//!   </ows:ExceptionReport>

use std::io::Cursor;

use quick_xml::Writer;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};

use crate::{WfsError, WfsVersion};

const NS_OWS: &str = "http://www.opengis.net/ows/1.1";

/// Render an `ows:ExceptionReport` XML document tagged with the negotiated
/// protocol version.
#[must_use]
pub fn exception_report(version: WfsVersion, code: &str, locator: Option<&str>, message: &str) -> String {
    let mut buf = Cursor::new(Vec::new());
    let mut w = Writer::new(&mut buf);

    write_decl(&mut w);

    let mut root = BytesStart::new("ows:ExceptionReport");
    root.push_attribute(("version", version.as_str()));
    root.push_attribute(("xmlns:ows", NS_OWS));
    let _ = w.write_event(Event::Start(root));

    let mut exc = BytesStart::new("ows:Exception");
    exc.push_attribute(("exceptionCode", code));
    if let Some(l) = locator {
        exc.push_attribute(("locator", l));
    }
    let _ = w.write_event(Event::Start(exc));

    let _ = w.write_event(Event::Start(BytesStart::new("ows:ExceptionText")));
    let _ = w.write_event(Event::Text(BytesText::new(message)));
    let _ = w.write_event(Event::End(BytesEnd::new("ows:ExceptionText")));

    let _ = w.write_event(Event::End(BytesEnd::new("ows:Exception")));
    let _ = w.write_event(Event::End(BytesEnd::new("ows:ExceptionReport")));

    // utf-8 always valid; if conversion fails surface a stub document.
    String::from_utf8(buf.into_inner()).unwrap_or_else(|_| String::from("<ows:ExceptionReport/>"))
}

/// Map a `WfsError` into `(code, locator)` per the OWS exception-code table.
#[must_use]
pub fn error_to_code(err: &WfsError) -> (&'static str, Option<&'static str>) {
    match err {
        WfsError::MissingParam(name) => ("MissingParameterValue", Some(*name)),
        WfsError::InvalidParam { name, .. } => ("InvalidParameterValue", Some(*name)),
        WfsError::NotImplemented { .. } => ("OperationNotSupported", None),
        WfsError::UnsupportedVersion { .. } => ("VersionNegotiationFailed", Some("version")),
        WfsError::UnknownTypeName { .. } => ("InvalidParameterValue", Some("typeNames")),
        WfsError::RasterOnlyType { .. } => ("InvalidParameterValue", Some("typeNames")),
        WfsError::OperationNotPermitted { .. } => ("OperationNotSupported", None),
        WfsError::UnsupportedFormat { .. } => ("InvalidParameterValue", Some("outputFormat")),
        WfsError::FilterParseError { .. } => ("InvalidParameterValue", Some("filter")),
        WfsError::Backend { .. } => ("NoApplicableCode", None),
    }
}

fn write_decl<W: std::io::Write>(w: &mut Writer<W>) {
    let _ = w.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)));
}

#[cfg(test)]
mod tests;
