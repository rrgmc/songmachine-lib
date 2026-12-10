# Plan: the crate layout, and moving the shared code in

**What this is.** The rules for naming and placing every crate in this repository, and the order in
which code moves in from the three applications: KaraokeMachine (`km-`), PianoMachine (`pm-`) and
TickTapDrum (`dm-`). Each application holds copies of the others' code today. PianoMachine lists its
copies in its `docs/architecture/from-karaokemachine.md`. This plan ends those copies.

**How it is used.** Other agents carry out the milestones. Each milestone merges directly to
`master` from a worktree here (`stage: early`), plus the matching switch in each application. The
standing rules now live in [`docs/decisions/repository.md`](../decisions/repository.md) and the
layer table in [`docs/ARCHITECTURE.md`](../ARCHITECTURE.md); this plan tracks the moves. Delete the
plan in the change that finishes the last milestone.

## The rules

### What enters, and what stays out

1. **A crate enters only when two applications use it**, or when one application holds a copy of
   another's code. Nothing moves in on the guess that it will be shared one day.
2. **Product logic stays in its application**: the queue, the catalogs, the curation databases, the
   API controllers, the screens, each product's suitability rules and package manifests, and its
   own bank. This repository holds the parts the products are built from, not the products.
3. **Start from the most complete copy, wherever it lives.** PianoMachine is the first application
   to switch, but text drawing starts from KaraokeMachine's version, because that one has the
   outline ring and the CJK flag.
4. **Anything product-specific is passed in by the application**: catalogs and their keys, theme
   colors, a package's magic number, a log tag, file names. A crate here never names a product.

### Names

1. **`sm-<noun>`**, with the folder named the same as the crate and the library as `sm_<noun>`. The
   noun names what the crate holds: `sm-lyrics`, `sm-text`, `sm-bank`.
2. **No grab-bag crates.** Never use `sm-common`, `sm-core`, `sm-utils`, `sm-shared`, `sm-misc` or
   `sm-helpers`. Code that fits no crate gets a crate with a noun for a name, or stays in its
   application. A grab-bag is how code ends up all over the place.
3. **No product words in a name**: no `karaoke`, `piano`, `drum`, `km`, `pm` or `dm`. A crate that
   needs one belongs in that product.
4. **Two words only when one is ambiguous**, joined with a hyphen: `sm-audio-out`, `sm-midi-io`. A
   crate for a single operating system is named after it: `sm-android`, `sm-ios`.
5. **One spelling for one concept, in every crate**: a feature means the same thing wherever it
   appears (`serde`, `askama`, `testing`). Everything is written in US English. Data that the
   applications already read keeps its spelling, such as the fixes JSON's `recentre_bend`.
6. **Code that only one platform compiles goes in a file named for that platform** (`android.rs`,
   `ios.rs`, `windows.rs`, `macos.rs`, `linux.rs`). Every other platform's stand-in goes in
   `other.rs`. This is the family's existing rule.

### Layers

Crates live in `crates/<layer>/sm-<noun>`. The layer says which heavy dependencies a crate may pull
in and which other layers it may use. `tools/dev/check-layers.sh` reads `cargo metadata` and fails
on any dependency that breaks the table below. It runs first in `task check`.

| Layer | Holds | May depend on (ours) | Heavy dependencies allowed |
|---|---|---|---|
| `platform` | The operating system: locale, opening files, logging, folders, file associations, the mobile glue | nothing | `jni`/`ndk` (Android), `objc2` (Apple) |
| `song` | Reading music files: lyrics, fixes, the package container, melody detection | `platform` | none: pure Rust, reads bytes, opens no device |
| `audio` | Sound and MIDI out of and into the machine: the output stream, the banks, MIDI ports | `platform`, `song` | `cpal`, `rustysynth`, `midir`, `ureq` (bank fetch) |
| `screen` | Drawing with SDL3: text, widgets, pictures, QR codes | `platform` | `sdl3`, `sdl3-ttf-sys`, `qrcode` |
| `web` | Pages and windows for the web tools: the request guards, the static assets, the folder picker, the webview window | `platform` | `axum`, `tokio`, `askama`, `tao`, `wry` |
| `testing` | What more than one crate's tests need | anything, as a dev-dependency only | as needed |

`audio` and `screen` never depend on each other. A crate that wants both is an application.

## How the applications use it

- **Through git, pinned to a tag.** Each application's `[workspace.dependencies]` has one line per
  crate: `sm-ui = { git = "https://github.com/rrgmc/songmachine-lib", tag = "vX.Y.Z" }`. Never pin
  to a branch, so a release tag of an application always rebuilds the same code.
- **One version for the whole workspace**, tagged `vX.Y.Z` and recorded in `CHANGELOG.md` through
  `changelog.d/` fragments, as the applications do it.
- **Working on this repository and an application together** uses a
  `[patch."https://github.com/rrgmc/songmachine-lib"]` that points at a local path. It goes in a
  cargo config file in the folder above the checkouts, never in a tracked file, because a tracked
  file must not name a local path.
- **Pinned versions follow the applications.** The toolchain is pinned to the applications'
  channel and raised together with theirs, in a change of its own. The same holds for `sdl3`,
  `sdl3-ttf-sys`, `cpal` and the `rustysynth` fork.
- **The SDL linking split is declared in every `screen` crate**: static SDL everywhere except
  Android, shared `build-from-source` SDL on Android, and KaraokeMachine's Tizen softfp target with
  `use-pkg-config`. That rule is in effect from the first `screen` crate on.
- **Each move happens in three steps**: the code moves in here, each application holding a copy
  switches to the crate and deletes the copy, and the copy's row comes out of PianoMachine's
  `from-karaokemachine.md`. A milestone is done when no copy is left, not when the crate exists.

## Milestones

### 0. The skeleton

- [x] `Cargo.toml` workspace with `members = ["crates/*/*"]`, `rust-toolchain.toml`,
      `rustfmt.toml`, `LICENSE` (MIT, as in PianoMachine and TickTapDrum; KaraokeMachine's
      `MIT OR Apache-2.0` accepts an MIT dependency), `.gitignore`, `.gitattributes`,
      `.editorconfig`, `changelog.d/` and `CHANGELOG.md`.
- [x] `AGENTS.md` (conventions, commands and pointers, kept short) and a `CLAUDE.md` that only
      imports it, as in PianoMachine; a `README.md` for the people using the crates.
- [x] `docs/decisions/repository.md` with the rules, `docs/ARCHITECTURE.md` with the layer table,
      and `docs/plans/README.md`.
- [x] `Taskfile.yml` with `check`: local references, the layers, fmt, clippy `-D warnings`, tests.
      Also `tools/dev/check-layers.sh` and `tools/dev/check-no-local-refs.sh`.
- [x] `.github/personal-rules.yml` with `stage: early` (milestones merge directly to `master` from
      git worktrees, no PRs or CI yet).
- [x] The first crate lands in milestone 1, since a workspace with no members does not build (Cargo
      steps in `Taskfile.yml` and `check-layers.sh` skip cleanly until crates exist).

### 1. Platform, from PianoMachine

Done (`v0.1.0`): all four crates landed in `crates/platform/`, both PianoMachine and KaraokeMachine
switched and deleted their copies, and the rows were removed from PianoMachine's
`docs/architecture/from-karaokemachine.md`.

| Crate | From | Then switches | Notes |
|---|---|---|---|
| [x] `sm-locale` | `pm-locale` | PianoMachine, KaraokeMachine | Fluent catalogs, locale from cookie and `Accept-Language`, Portuguese `[0]` plural check, the askama `\|t` filter behind the `askama` feature. Cookie name is passed by the application. TickTapDrum uses `fluent-bundle` directly; it switches only if it wants the filter or the locale choice. |
| [x] `sm-osopen` | `pm-osopen` | PianoMachine, KaraokeMachine | `open`, `open_url`, the Windows quoting. |
| [x] `sm-androidlog` | `pm-androidlog` | PianoMachine, KaraokeMachine | `Logcat` takes its tag from the application; includes `install_panic_logger`. |
| [x] `sm-register` | `pm-register` | PianoMachine, KaraokeMachine | File-type association per user, with multi-size Linux icon sets. Extensions, ProgIDs, desktop entries and icons are passed in. |

### 2. Screen, from PianoMachine's `pm-ui`

Done (`v0.2.0`): all three crates landed in `crates/screen/`, PianoMachine switched (deleting
`pm-ui` and `pm-display/src/qr.rs`, updating `from-karaokemachine.md` and the theme decision), and
KaraokeMachine's `km-display` switched to `sm-text` and `sm-qr` (`sm-ui` is ready for
KaraokeMachine's native interface when it lands).

| Crate | From | Then switches | Notes |
|---|---|---|---|
| [x] `sm-text` | `km-display/src/text.rs`, with `pm-ui/src/text.rs`'s additions | PianoMachine, then KaraokeMachine's `km-display` | KaraokeMachine's version is the base: outline ring, `TextCache`, CJK flag. PianoMachine adds the tiny size, Hangul second, and Thai with the Android `/system/fonts` fallbacks. The preferred font is passed in. Kerning stays off (SDL3_ttf without HarfBuzz). |
| [x] `sm-ui` | `pm-ui` (`widget`, `glyph`, `shapes`, `color`) | PianoMachine (deletes `pm-ui`), then KaraokeMachine's native interface | Draws its words through `sm-text`. **The theme becomes a value the application passes in**, replacing constants; this amends PianoMachine's "One look, fixed" decision. **New**: focus for a D-pad (an index over the widgets that take a press, moved by direction, the method of KaraokeMachine's `Keypad::move_focus`) and a TV `Scale` next to touch and mouse. Both are needed for KaraokeMachine on Android TV and Tizen. |
| [x] `sm-qr` | `pm-display/src/qr.rs` `QrMatrix` (from `km-display`'s `connect.rs`) | PianoMachine, KaraokeMachine | Module grid, dark runs, quiet zone. |

`pm-staff` stays in PianoMachine: only PianoMachine draws staves. It moves only if a second
application wants staves.

### 3. Audio

Done (`v0.3.0` / `v0.3.1`): all three crates landed in `crates/audio/`, the Colombo GM GS2 archive
is hosted once on `songmachine-lib`'s `bank-colombogmgs2-17.11` release (recorded in
[`docs/decisions/repository.md`](../decisions/repository.md#where-shared-soundfont-archives-are-hosted)),
and all three applications switched — PianoMachine (PR #120, updating `from-karaokemachine.md`),
KaraokeMachine (PR #285, deleting `km-banks` and `km-audio`'s `apartment.rs`), and TickTapDrum
(PR #56, updating `docs/DESIGN.md`).

| Crate | From | Then switches | Notes |
|---|---|---|---|
| [x] `sm-audio-out` | `pm-audio/src/output.rs` (from `km-audio`'s `audio.rs` and `level.rs`) | PianoMachine, KaraokeMachine, TickTapDrum | The `cpal` stream, which errors end it (`DeviceNotAvailable`, `StreamInvalidated`), COM's multithreaded apartment on Windows, and the audio-thread rules (64-sample blocks, no allocation or lock in the callback). Each product keeps its own sequencer. |
| [x] `sm-bank` | `km-banks` (the known-bank table, digest), `pm-machine-core/src/fetch.rs`, `dm-bank` | all three | Known banks, the download with its status thread and size checks, verification, install. The Colombo archive is the same bytes in all three; one hosting place, recorded in a decision. Bundled banks (`pm-bank`'s GeneralUser GS) stay in the product. |
| [x] `sm-midi-io` | `pm-midi` and `dm-midi` | PianoMachine, TickTapDrum | MIDI ports in and out, the Active Sensing watch (`liveness`). Output level stays in PianoMachine unless TickTapDrum wants it. |

### 4. Mobile glue

Done (`v0.4.0`): both crates landed in `crates/platform/` without pulling `sdl3` into the
`platform` layer, and both applications switched — PianoMachine (PR #121, deleting
`pm-machine-core/src/audiofocus*`, dropping direct `jni`/`ndk-context` dependencies, and updating
`from-karaokemachine.md`) and KaraokeMachine (PR #286, switching `androidctx`, `androidassets`,
`audiofocus`, `ioscfg`, `settings/paths.rs`, and `km-machine-ios`, and dropping direct
`jni`/`ndk-context` dependencies).

| Crate | From | Then switches | Notes |
|---|---|---|---|
| [x] `sm-android` | `pm-machine-core`'s `androidctx.rs`, `androidassets.rs`, `audiofocus.rs`, `folders::device_dirs`'s Android branch (all from KaraokeMachine) | PianoMachine, KaraokeMachine | The `JavaVM` kept from `JNI_OnLoad`, SDL's activity, the APK asset `MANIFEST`, audio focus, storage folders. The Kotlin side stays in each port. |
| [x] `sm-ios` | `pm-machine-core/src/ioscfg.rs`, the `staticlib` shim's `guard` and `read` | PianoMachine, KaraokeMachine | The C surface's helpers, the folders. Each application keeps its own exports and header. |
| [x] (in `sm-android` and `sm-ios`) | `phone.rs` `install_panic_logger` | PianoMachine, KaraokeMachine | |

### 5. Web tools

Done (`v0.5.0`): all four crates landed in `crates/web/`, and both applications switched —
PianoMachine (PR #122, switching `pm-api` and `pm-package-builder`, deleting its copied static
assets and `desktop/{windows,macos}.rs`, splitting product-specific parts CSS/JS into `parts.css`
and `parts.js`, and updating `from-karaokemachine.md`) and KaraokeMachine (PR #287, switching
`km-remote`, `km-admin`, `km-package-builder`, `km-package-simple`, and `km-song-sync`, and
deleting `km-folders`, `km-webshell`, and `km-package-builder/static/`).

| Crate | From | Then switches | Notes |
|---|---|---|---|
| [x] `sm-web-guard` | `pm-api`'s and the package builders' loopback, `Host` and `Origin` guards | PianoMachine, KaraokeMachine | Only the guards. The routes and the `Controller` stay in each product. |
| [x] `sm-web-static` | The package builders' `style.css`, `ui.js`, `htmx.min.js` and its license | both package builders | Served from `include_bytes!`. PianoMachine's `rows-changed` branch and a `window.smUi` toast hook live in `sm-web-static`; PianoMachine's parts-editor CSS/JS stay in `pm-package-builder`. |
| [x] `sm-folders` | `km-folders` | KaraokeMachine, then PianoMachine's builder | One page of folders for a folder picker in a web page. |
| [x] `sm-webshell` | `km-webshell`, PianoMachine's `desktop.rs` | both package builders, `km-remote`, `km-admin`, `km-package-simple`, `km-song-sync` | Opening window geometry and both Windows icon slots (`with_icons` / `with_icons_or`). Each application keeps its own event loop, tray, menu bar, and 20-line `build.rs` `winresource` call. |

### 6. Song: last, and needing a design of its own

Done (`v0.6.0`, design in [`song.md`](song.md)): all four crates landed in `crates/song/` using
`u64` microseconds as the shared time base, and both applications switched — PianoMachine
(PR #123, switching `pm-pkg`, `pm-song`, and `pm-suitability`, deleting `container.rs` and
`pm-song/src/lyrics/*`, and updating `from-karaokemachine.md`) and KaraokeMachine (PR #288,
switching `km-kmpkg`, `km-fixes`, `km-song`'s `encoding`, `redact`, `spacing`, and `text::fold`,
and `km-suitability`'s `melody`, deleting `linked.rs` and the duplicated `km-fixes` modules).
Migrating KaraokeMachine's remaining tick-based `LyricTimeline` (`km-display`, `sync.rs`,
`.kmpkg` serde shim) onto `sm_lyrics::LyricTimeline` in microseconds is tracked as a follow-up in
[`song.md`](song.md#finishing-milestone-6).

| Crate | From | Notes |
|---|---|---|
| [x] `sm-lyrics` | `km-song`'s karaoke, timeline, encoding, redact and spacing; `pm-song`'s `lyrics/` | Microsecond `LyricTimeline`, clean-up modules, MIDI extraction, and shared `lyrics` + `sync` suitability rubric. |
| [x] `sm-fixes` | `km-fixes`, `pm-song/src/fixes.rs` | Wire-compatible JSON (`recentre_bend`), `ChannelFixes`, GM1 program names, and time-base-agnostic detectors with `wait_gap` parameter. |
| [x] `sm-pkg` | `km-kmpkg`'s and `pm-pkg`'s `container.rs`, `linked.rs`, and naming helpers | Parameterized `Format`, bundled/linked container, linked path validation, and `file_stem`/`name_slug`/`is_safe_name`. |
| [x] `sm-melody` | `km-suitability`'s and `pm-suitability`'s `melody.rs`, `channel.rs` and the melody thresholds | Melody detection and per-channel note/event measurement in milliseconds. |

## Stays in the applications

These are not moving, so nobody needs to ask again:

- **KaraokeMachine**: `km-queue`, `km-catalog`, `km-curation`, `km-api`, `km-display`, `km-cdg`,
  `km-video`, `km-stream`, `km-loudness`, `km-songcode`, `km-songbook`, `km-langguess`, the
  remotes, the admin pages, and the logging crates (`km-logfile`, `km-logtap`, `km-logsettings`,
  `km-ecapplog`, `km-console`) until a second application wants them.
- **PianoMachine**: `pm-display`, `pm-staff`, `pm-machine-core`, `pm-curation`, `pm-bank`,
  `pm-api`'s routes, the apps.
- **TickTapDrum**: `dm-project`, `dm-groove`, `dm-tab`, and `dm-ui`, whose interface is egui
  rather than SDL, so `sm-ui` does not apply to it.

## Open questions

- **KaraokeMachine's logging crates**: PianoMachine logs through `tracing` with its own small
  setup. Moving KaraokeMachine's five logging crates is worth it only if PianoMachine wants a log
  file or a live log view.
