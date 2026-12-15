# Architecture

How `songmachine-lib` is laid out, layered and checked. Why these choices were made is in
[`docs/decisions/repository.md`](decisions/repository.md).

## Workspace layout

The repository is a single Cargo workspace (`Cargo.toml`, `members = ["crates/*/*"]`, edition 2024)
holding one version in `[workspace.package]`. Every member crate lives under
`crates/<layer>/sm-<noun>` and inherits `version`, `edition`, `rust-version`, `license`,
`repository`, `publish = false` and `[lints]` from the workspace.

## Layers

The layer folder says which other `sm-*` layers and which heavy third-party crates a member may
depend on. `tools/dev/check-layers.sh` checks every crate against this table via `cargo metadata`.

| Layer | Holds | May depend on (ours) | Heavy dependencies allowed |
|---|---|---|---|
| `platform` | The operating system: locale, opening files, logging, folders, file associations, the mobile glue | nothing | `jni`/`ndk` (Android), `objc2` (Apple) |
| `song` | Reading music files: lyrics, fixes, the package container, melody detection | `platform` | none: pure Rust, reads bytes, opens no device |
| `audio` | Sound and MIDI out of and into the machine: the output stream, the banks, MIDI ports | `platform`, `song` | `cpal`, `rustysynth`, `midir`, `ureq` (bank fetch) |
| `screen` | Drawing with SDL3: text, widgets, pictures, QR codes | `platform` | `sdl3`, `sdl3-ttf-sys`, `qrcode` |
| `web` | Pages and windows for the web tools: the request guards, the static assets, the folder picker, the webview window; finding services on the network over mDNS; files served and read by byte range; folders mirrored from a server by name and checksum | `platform` | `axum`, `tokio`, `askama`, `tao`, `wry`, `ureq` (range and mirror clients) |
| `testing` | What more than one crate's tests need | anything, as a dev-dependency only | as needed |

`audio` and `screen` never depend on each other. A crate that wants both is an application.

## Platform-specific code

Code that only one platform compiles goes in a file named for that platform (`android.rs`,
`ios.rs`, `windows.rs`, `macos.rs`, `linux.rs`), with the stand-in for every other platform in
`other.rs`.

Every `screen` crate declares the family's SDL linking split: static SDL everywhere except Android,
shared `build-from-source` SDL on Android, and `use-pkg-config` for KaraokeMachine's Tizen softfp
target.

## Toolchain and checks

- The Rust toolchain is pinned in [`rust-toolchain.toml`](../rust-toolchain.toml) and matched by
  `rust-version` in [`Cargo.toml`](../Cargo.toml), raised together with the applications.
- `task check` runs the full local verification pass:
  1. `tools/dev/check-no-local-refs.sh` — rejects machine-local paths, LAN addresses and home
     directories in tracked files.
  2. `tools/dev/check-layers.sh` — verifies internal layer edges, dev-only `testing` usage and
     allowed heavy dependencies per layer.
  3. `cargo fmt --all --check`
  4. `cargo clippy --workspace --all-targets -- -D warnings`
  5. `cargo test --workspace`

Until the first crate arrives in milestone 1, the Cargo-backed checks skip cleanly when
`crates/*/*` has no member manifests.
