# songmachine-lib

The crates KaraokeMachine (`km-`), PianoMachine (`pm-`) and TickTapDrum (`dm-`) share, named
`sm-`. **This file is conventions and pointers, and stays short.** It is the instructions for every
coding agent; `CLAUDE.md` only imports it, so edit this file. Machine-local facts go in
`CLAUDE.local.md`, which git does not carry; never copy them into a tracked file.

## The documents

| Read this | To answer |
|---|---|
| [`docs/decisions/repository.md`](docs/decisions/repository.md) | Why something is the way it is: naming, inclusion, layering, versioning and workflow rules |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | How the workspace is laid out, layered and built |
| [`docs/plans/README.md`](docs/plans/README.md) | Active plans, if any |
| [`README.md`](README.md) | The front page |

## Commands

Run everything through `Taskfile.yml` (`task` alone lists all tasks):

- `task check` — full check: local references, layer rules, `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test`
- `task check:local-refs` — `tools/dev/check-no-local-refs.sh`
- `task check:layers` — `tools/dev/check-layers.sh`
- `task fmt` — format the workspace (`cargo fmt --all`)
- `task lint` — clippy with `-D warnings`
- `task test` — run workspace tests

## Crates

- **`crates/<layer>/sm-<noun>`**, the noun naming what the crate holds. Layers: `platform`, `song`,
  `audio`, `screen`, `web`, `testing`; what each may depend on is in
  [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md#layers) and checked by `tools/dev/check-layers.sh`.
- **Never a grab-bag** (`sm-common`, `sm-core`, `sm-utils`, `sm-shared`, `sm-misc`). Code that fits
  no crate gets a noun of its own, or stays in its application.
- **No product in a name or an API.** Catalogs, theme colors, magic numbers, log tags and file
  names are passed in by the application.
- **A crate enters only when two applications use it**, or one holds a copy of another's code.
  Product logic (queues, catalogs, screens, suitability rules) stays in the applications.
- **A move is finished when the copies are gone**: each application switched and its copy deleted,
  and the row taken out of PianoMachine's `docs/architecture/from-karaokemachine.md`.
- **Code only one platform compiles goes in a file named for it** (`android.rs`, `ios.rs`,
  `windows.rs`, `macos.rs`, `linux.rs`), with the others' stand-in in `other.rs`.

## Working here

- **Always work in a git worktree, never in the main checkout**: `EnterWorktree`, or
  `git worktree add -b <branch> .claude/worktrees/<branch> master`. Keep the main checkout on a
  clean `master`. After merging, remove the worktree and delete the branch.
- **Merging**: `.github/personal-rules.yml` is `stage: established` — after `task check` passes,
  push the branch, open a pull request and merge it with `gh pr merge --merge` once `CI result`
  passes. `master` takes no direct pushes. CI does not run `task check:layers` or
  `check:local-refs`: run them locally.
- **Conventional Commits**, lower case: `feat(sm-ui): …`, `docs(plans): …`.
- **US English everywhere**: text, identifiers, comments, docs. Data the applications already read
  keeps its spelling.
- **Nothing committed names the machine it was written on**: no local drive or folder, LAN
  address, personal hardware or person. A local `[patch]` pointing an application at a checkout of
  this repository goes in an untracked cargo config above the checkouts, never in a tracked file.
- **Pinned versions follow the applications**: the toolchain, `sdl3`, `sdl3-ttf-sys`, `cpal` and
  the `rustysynth` fork are raised together with theirs, in a change of their own.
- **The applications pin a tag, never a branch.** A change an application needs is released as a
  tag before that application switches to it.
