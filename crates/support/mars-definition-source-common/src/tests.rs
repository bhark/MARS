use std::io::Write;
use std::path::Path;

use bytes::Bytes;
use flate2::Compression;
use flate2::write::GzEncoder;

use super::{extract, is_gzip, normalise_tar_path};

fn build_tar(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for (name, body) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_cksum();
        builder.append_data(&mut header, name, &body[..]).unwrap();
    }
    builder.into_inner().unwrap()
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(data).unwrap();
    gz.finish().unwrap()
}

#[test]
fn gzip_magic_detected() {
    let tar = build_tar(&[("a", b"a")]);
    assert!(!is_gzip(&tar));
    let gz = gzip(&tar);
    assert!(is_gzip(&gz));
}

#[test]
fn extract_plain_tar_reads_every_regular_file() {
    let tar = build_tar(&[
        ("service.cue", b"service content"),
        ("tokens.cue", b"tokens content"),
        ("cue.mod/module.cue", b"module: \"x\""),
    ]);
    let files = extract(Bytes::from(tar)).unwrap();
    assert_eq!(files.len(), 3);
    assert_eq!(files["service.cue"], b"service content");
    assert_eq!(files["cue.mod/module.cue"], b"module: \"x\"");
}

#[test]
fn extract_gzipped_tar_reads_every_regular_file() {
    let tar = build_tar(&[("service.cue", b"hi")]);
    let gz = gzip(&tar);
    let files = extract(Bytes::from(gz)).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files["service.cue"], b"hi");
}

#[test]
fn normaliser_rejects_absolute_and_parent_escape() {
    assert!(normalise_tar_path(Path::new("/etc/passwd")).is_none());
    assert!(normalise_tar_path(Path::new("../escape.cue")).is_none());
    assert!(normalise_tar_path(Path::new("ok/../also-escape")).is_none());
    assert_eq!(
        normalise_tar_path(Path::new("./service.cue")).as_deref(),
        Some("service.cue"),
    );
    assert_eq!(
        normalise_tar_path(Path::new("cue.mod/module.cue")).as_deref(),
        Some("cue.mod/module.cue"),
    );
}

#[test]
fn extract_skips_directory_entries() {
    let mut builder = tar::Builder::new(Vec::new());
    let mut dir_header = tar::Header::new_gnu();
    dir_header.set_size(0);
    dir_header.set_mode(0o755);
    dir_header.set_entry_type(tar::EntryType::Directory);
    dir_header.set_cksum();
    builder.append_data(&mut dir_header, "cue.mod/", &b""[..]).unwrap();
    let mut file_header = tar::Header::new_gnu();
    let body = b"x";
    file_header.set_size(body.len() as u64);
    file_header.set_mode(0o644);
    file_header.set_entry_type(tar::EntryType::Regular);
    file_header.set_cksum();
    builder
        .append_data(&mut file_header, "cue.mod/module.cue", &body[..])
        .unwrap();
    let tar = builder.into_inner().unwrap();
    let files = extract(Bytes::from(tar)).unwrap();
    assert_eq!(files.len(), 1);
    assert!(files.contains_key("cue.mod/module.cue"));
}
