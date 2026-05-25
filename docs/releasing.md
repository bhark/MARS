# Releasing MARS

Tagged builds (`v*`) trigger `.github/workflows/release.yml`, which builds
release tarballs and container images for the targets enumerated in the
`matrix-setup` job. Each tarball is attached to the GitHub Release alongside a
`.sha256` checksum.

## Supported binary targets

| Target                          | Runner             | libc / runtime |
| ------------------------------- | ------------------ | -------------- |
| `x86_64-unknown-linux-gnu`      | `ubuntu-22.04`     | glibc 2.35     |
| `aarch64-unknown-linux-gnu`     | `ubuntu-22.04-arm` | glibc 2.35     |
| `x86_64-unknown-linux-musl`     | `ubuntu-22.04`     | musl (static)  |
| `aarch64-unknown-linux-musl`    | `ubuntu-22.04-arm` | musl (static)  |
| `x86_64-apple-darwin`           | `macos-13`         | system libc    |
| `aarch64-apple-darwin`          | `macos-14`         | system libc    |

The musl tarballs are statically linked and have no libc dependency at all;
they run on any modern x86_64 / aarch64 Linux kernel regardless of the host
distribution (alpine, distroless static, scratch, etc).

The Linux GNU tarballs are built on `ubuntu-22.04` so glibc stays at 2.35,
which is forward-compatible with the distroless `cc-debian12` runtime images
(glibc 2.36) that the container job ships.

## macOS quarantine (v1 limitation)

The macOS tarballs are **not codesigned or notarised**. After extracting the
tarball the Gatekeeper quarantine attribute must be cleared by hand before the
binaries will execute:

```sh
xattr -d com.apple.quarantine /path/to/mars
xattr -d com.apple.quarantine /path/to/mars-compile
xattr -d com.apple.quarantine /path/to/mars-import-mapfile
xattr -d com.apple.quarantine /path/to/mars-operator
```

Codesigning + notarisation will be added once an Apple Developer ID is
provisioned for the project; tracked as a v1.x follow-up.

## PROJ C library

Linux GNU and Linux musl builds vendor PROJ via `proj-sys`' embedded cmake
build, so the resulting binaries don't need PROJ on the host. The musl
builds use [`cross`](https://github.com/cross-rs/cross) so the C++ toolchain
that PROJ's cmake build needs is available against musl libc; the cmake
configure step is set up in `Cross.toml` (`pre-build`).

macOS builds link against the homebrew `proj` formula installed in the
build job; downstream users will need `brew install proj` on the same major
version on their machines.
