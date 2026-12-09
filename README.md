# songmachine-lib

The Rust crates shared by three applications that play music through a SoundFont:

| Application | What it is |
|---|---|
| [KaraokeMachine](https://github.com/rrgmc/karaokemachine) | A karaoke machine like a home unit, with synced words |
| [PianoMachine](https://github.com/rrgmc/pianomachine) | Learn to play songs from MIDI and KAR files, on any instrument |
| [TickTapDrum](https://github.com/rrgmc/ticktapdrum) | Drum beats made by tapping boxes in a grid |

Today each of them holds copies of the others' code. This repository is where those copies end
up, once, under one set of names.

**Nothing has moved in yet.** [`docs/plans/crate-layout.md`](docs/plans/crate-layout.md) says how
the crates are named and layered, and in which order the code arrives, starting with PianoMachine's.

## What is in it

Crates are named `sm-<noun>` and live in `crates/<layer>/`:

| Layer | Holds |
|---|---|
| `platform` | The operating system: locale, opening files, logging, file associations, the Android and iOS glue |
| `song` | Reading music files: lyrics, fixes, the package container, melody detection |
| `audio` | The audio output, SoundFont banks, MIDI ports |
| `screen` | Drawing with SDL3: text, widgets, QR codes |
| `web` | The web tools' request guards, static assets and window |

## Using it

Not published to crates.io. An application depends on it through git, pinned to a tag:

```toml
[workspace.dependencies]
sm-ui = { git = "https://github.com/rrgmc/songmachine-lib", tag = "v0.1.0" }
```

## License

MIT is planned. The `LICENSE` file arrives with the plan's milestone 0.
