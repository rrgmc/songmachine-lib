# <img src="docs/icon/songmachine-lib.svg" alt="" width="48" height="48" align="top"> songmachine-lib

The Rust crates shared by three applications that play music through a SoundFont:

| Application | What it is |
|---|---|
| [KaraokeMachine](https://github.com/rrgmc/karaokemachine) | A karaoke machine like a home unit, with synced words |
| [PianoMachine](https://github.com/rrgmc/pianomachine) | Learn to play songs from MIDI and KAR files, on any instrument |
| [TickTapDrum](https://github.com/rrgmc/ticktapdrum) | Drum beats made by tapping boxes in a grid |

See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for how the workspace is laid out and layered,
and [`docs/decisions/repository.md`](docs/decisions/repository.md) for the naming, inclusion, and
versioning rules.

## What is in it

Crates are named `sm-<noun>` and live in `crates/<layer>/`:

| Layer | Holds |
|---|---|
| `platform` | The operating system: locale, opening files, logging, file associations, the Android and iOS glue |
| `song` | Reading music files: lyrics, fixes, the package container, melody detection |
| `audio` | The audio output, SoundFont banks, MIDI ports |
| `screen` | Drawing with SDL3: text, widgets, QR codes |
| `web` | The web tools' request guards, static assets and window; finding services on the network; files served and read by byte range; folders mirrored from a server |

## Using it

Not published to crates.io. An application depends on it through git, pinned to a tag:

```toml
[workspace.dependencies]
sm-ui = { git = "https://github.com/rrgmc/songmachine-lib", tag = "v0.1.0" }
```

## License

[MIT](LICENSE).

## Author

Rangel Reale (realerangel@gmail.com)
