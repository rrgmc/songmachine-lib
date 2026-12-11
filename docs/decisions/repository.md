# The repository itself

> Repository decisions, each with the reasoning that produced it. Part of
> [`docs/decisions/`](README.md); how the workspace is built is in
> [`docs/ARCHITECTURE.md`](../ARCHITECTURE.md).

## How the documents are organized

**Each document answers one question** (2026-12-09), following the family's layout:

- [`docs/decisions/`](README.md): why something is the way it is. Authoritative.
- [`docs/ARCHITECTURE.md`](../ARCHITECTURE.md): how the workspace is laid out and built.
- [`docs/plans/`](../plans/README.md): what is being moved or built, in which milestones. A plan is
  deleted in the change that finishes it, once what it found has moved to `docs/ARCHITECTURE.md` and
  here.
- [`AGENTS.md`](../../AGENTS.md): short conventions and pointers for coding agents (`CLAUDE.md` only
  imports it).
- [`README.md`](../../README.md): the front page for people using the crates.

## What enters, and what stays out

**A crate enters only when two applications use it** (2026-12-09), or when one application holds a
copy of another's code. Nothing moves in on the guess that it will be shared one day.

- **Product logic stays in its application**: the queue, the catalogs, the curation databases, the
  API controllers, the screens, each product's suitability rules and package manifests, and its own
  bank. This repository holds the parts the products are built from, not the products.
- **Start from the most complete copy, wherever it lives.** For example, text drawing starts from
  KaraokeMachine's version because it has the outline ring and the CJK flag, with PianoMachine's
  additions folded in.
- **Anything product-specific is passed in by the application**: catalogs and their keys, theme
  colors, a package's magic number, a log tag, file names. A crate here never names a product.

## Crate names

**Every crate is `sm-<noun>` under `crates/<layer>/sm-<noun>`** (2026-12-09), with the folder named
the same as the crate and the library as `sm_<noun>`.

1. **The noun names what the crate holds**: `sm-lyrics`, `sm-text`, `sm-bank`.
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
   `other.rs`.

## Layers

**Crates are placed into six layers that bound both internal and heavy dependencies** (2026-12-09).
The layer table lives in [`docs/ARCHITECTURE.md`](../ARCHITECTURE.md#layers).

- `audio` and `screen` never depend on each other. A crate that wants both is an application.
- `testing` crates may be used as dev-dependencies only.
- `tools/dev/check-layers.sh` reads `cargo metadata` and fails on any internal cross-layer edge or
  disallowed heavy dependency that breaks the table. It runs as part of `task check`.

## How the applications use it

**Applications depend on this repository through git, pinned to a tag** (2026-12-09). It is not
published to crates.io.

- Each application's `[workspace.dependencies]` pins one line per crate:
  `sm-ui = { git = "https://github.com/rrgmc/songmachine-lib", tag = "vX.Y.Z" }`. Never pin to a
  branch, so a release tag of an application always rebuilds the same code.
- **One version for the whole workspace**, kept in `[workspace.package] version`, tagged `vX.Y.Z`,
  and recorded in `CHANGELOG.md` through `changelog.d/` fragments.
- **Every version has a GitHub release page** (2026-12-11), so what each tag holds can be read
  without the repository. Pushing the tag runs `.github/workflows/release.yml`: it checks the
  version in `Cargo.toml`, runs the full CI on the tag and publishes the release with the
  version's `CHANGELOG.md` section as its notes. There are no release files: applications build
  from the tag.
- **Working on this repository and an application together** uses a
  `[patch."https://github.com/rrgmc/songmachine-lib"]` pointing at a local path in an untracked
  cargo config file above the checkouts, never in a tracked file.
- **Pinned versions follow the applications.** The Rust toolchain (`rust-toolchain.toml` and
  `rust-version`), `sdl3`, `sdl3-ttf-sys`, `cpal` and the `rustysynth` fork are raised together
  with the applications, in a change of their own.
- **The SDL linking split is declared in every `screen` crate**: static SDL everywhere except
  Android, shared `build-from-source` SDL on Android, and KaraokeMachine's Tizen softfp target with
  `use-pkg-config`. That rule is in effect from the first `screen` crate on.
- **Each move happens in three steps**: the code moves in here, each application holding a copy
  switches to the crate and deletes the copy, and the copy's row comes out of PianoMachine's
  `docs/architecture/from-karaokemachine.md`. A milestone is done when no copy is left, not when
  the crate exists.

## License

**The repository is MIT-licensed** (2026-12-09), in [`LICENSE`](../../LICENSE) and
`[workspace.package] license = "MIT"`. This matches PianoMachine and TickTapDrum, and
KaraokeMachine's `MIT OR Apache-2.0` accepts an MIT dependency.

## What a committed file may say about the machine it was written on

**Nothing committed describes the machine it was written on** (2026-12-09): no local drive or
folder, LAN address, personal hardware or person in code, docs, comments, test data or images.
Machine-local facts go in `CLAUDE.local.md` or `local/`, both gitignored. Invented samples such as
`D:\tunes\...` or `<your projects folder>` are used in documentation instead.
`tools/dev/check-no-local-refs.sh` checks the mechanical shapes in `task check`.

## Where shared SoundFont archives are hosted

**Shared SoundFont archives that cannot be fetched from a stable upstream URL are hosted as
releases on `songmachine-lib`** (2026-12-09). Colombo GM GS2 Vanilla 17.11
(`ColomboGMGS2_VANILLA.zip`, SHA-256
`5ed5ba3516bcc139d4c9e3854338c892510e8d6f34a40fb2a9b423692eff411a`) is served from this
repository's `bank-colombogmgs2-17.11` release rather than duplicated across each product's
releases, so `sm-bank` names no product and all three applications fetch the same verified bytes. A
new version from the publisher gets a new release tag, never a replaced asset.

## How work reaches master

**Work reaches `master` through pull requests on a green CI (`stage: established`)** (2026-12-10),
recorded in [`.github/personal-rules.yml`](../../.github/personal-rules.yml). Every change is made
in a worktree under `.claude/worktrees/<branch>`, verified locally with `task check`, pushed, and
merged with `gh pr merge --merge` once the required check `CI result` passes and the branch is up
to date. A ruleset on `master` forbids direct pushes, force pushes and squash or rebase merges. CI
is tiered: a pull request builds on Linux, plus Windows or macOS when their own files
(`windows.rs`, `macos.rs`) change, or every platform with the label `ci:full`; pushes to `master`
build every platform.

Until 2026-12-10 (`stage: early`) changes merged locally with `git merge --no-ff` and there was no
CI, while the initial milestones landed.
