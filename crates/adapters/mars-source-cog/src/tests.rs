//! unit tests for parts of the COG adapter that don't need a live COG.
//! end-to-end coverage against a real fixture lives in `tests/read_tile.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

#[test]
fn parsed_uri_s3_splits_bucket_and_key() {
    let p = ParsedUri::parse("s3://my-bucket/path/to/data.tif").unwrap();
    assert_eq!(p.scheme, "s3");
    assert_eq!(p.authority, "my-bucket");
    assert_eq!(p.object_path, "path/to/data.tif");
}

#[test]
fn parsed_uri_gs_splits_bucket_and_key() {
    let p = ParsedUri::parse("gs://b/k.tif").unwrap();
    assert_eq!(p.scheme, "gs");
    assert_eq!(p.authority, "b");
    assert_eq!(p.object_path, "k.tif");
}

#[test]
fn parsed_uri_file_strips_leading_slash() {
    let p = ParsedUri::parse("file:///tmp/x.tif").unwrap();
    assert_eq!(p.scheme, "file");
    assert_eq!(p.authority, "");
    assert_eq!(p.object_path, "tmp/x.tif");
}

#[test]
fn parsed_uri_https_splits_host_and_path() {
    let p = ParsedUri::parse("https://example.org/cogs/dem.tif").unwrap();
    assert_eq!(p.scheme, "https");
    assert_eq!(p.authority, "example.org");
    assert_eq!(p.object_path, "cogs/dem.tif");
}

#[test]
fn parsed_uri_rejects_missing_scheme() {
    let err = ParsedUri::parse("just-a-path.tif").unwrap_err();
    assert!(matches!(err, SourceError::InvalidBinding(_)));
}

#[test]
fn parsed_uri_rejects_unknown_scheme() {
    let err = ParsedUri::parse("ftp://host/file.tif").unwrap_err();
    assert!(matches!(err, SourceError::InvalidBinding(_)));
}

#[test]
fn parsed_uri_rejects_empty_bucket_or_key() {
    assert!(matches!(
        ParsedUri::parse("s3:///key").unwrap_err(),
        SourceError::InvalidBinding(_)
    ));
    assert!(matches!(
        ParsedUri::parse("s3://bucket/").unwrap_err(),
        SourceError::InvalidBinding(_)
    ));
}

#[test]
fn parsed_uri_rejects_https_without_host() {
    assert!(matches!(
        ParsedUri::parse("https:///path").unwrap_err(),
        SourceError::InvalidBinding(_)
    ));
}
