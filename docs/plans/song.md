# Plan: milestone 6 (`song` layer)

**What this is.** The design plan for moving the shared `song` layer crates (`sm-pkg`, `sm-fixes`,
`sm-melody`, and `sm-lyrics`) from KaraokeMachine and PianoMachine into `crates/song/`. This is the
design prerequisite noted in [`crate-layout.md`](crate-layout.md#6-song-last-and-needing-a-design-of-its-own).
Delete this plan together with `crate-layout.md` once both applications have switched and no copies
remain.

## Shared design decisions

1. **One wall-clock time base: `u64` microseconds (`start_us` / `end_us`).**
   - `sm-lyrics` stores all syllable and line timestamps in `u64` microseconds (`start_us`, `end_us`).
   - Rationale: self-contained without threading a `TempoMap` into every consumer (display, seek,
     suitability, melody alignment), matches `sm-melody` and lyrics suitability (which already
     compare in milliseconds), and treats MIDI, UltraStar, and LRC uniformly without fake
     `1 tick = 1 ms` SMPTE timebases.
   - Compatibility: KaraokeMachine's `.kmpkg` format and API persist UltraStar/LRC timelines using
     `start_tick` / `end_tick` (in milliseconds). `km-kmpkg` and `km-api` keep a thin serde
     compatibility layer (`start_tick` ms ↔ `start_us` µs) so existing packages load unchanged.
2. **One `LyricLine` and `LyricTimeline`:**
   - `Syllable { text: String, start_us: u64, end_us: u64 }`
   - `LyricLine { start_us: u64, end_us: u64, page: u16, syllables: Vec<Syllable>, contact_redacted: bool }`
   - `LyricTimeline { lines: Vec<LyricLine>, word_ends: WordEnds, lines_are_marked: bool }`
   - Product-specific build behavior (banner trimming at both ends vs preview-only, dropping
     contact-only lines vs keeping them, runaway line splitting strategy, syllable hold cap, chord
     mark extraction, named text track fallback names) is controlled by an options struct with
     sensible defaults.
3. **Shared `lyrics` + `sync` suitability rubric in `sm-lyrics`:**
   - `sm_lyrics::suitability` holds the shared `LyricContent::measure`, credit/chord-chart
     detection, `sync_alignment`, 0–3 `lyrics` and 0–3 `sync` scoring, and `SuitabilityThresholds`.
   - Each application keeps its own product-level aggregation (`km-suitability`'s combined 0–10
     `Suitability` and `ANALYSIS_REVISION`; `pm-suitability`'s separate 0–10 `LyricsSuitability`
     and `NoMelody` warning).
4. **Pure Rust, no heavy dependencies:**
   - Every `song` crate is pure Rust over bytes/in-memory structures (`crc32fast`, `flate2`,
     `encoding_rs`, `chardetng`, `midly`, `serde`, `serde_json`, `thiserror`), opening no device or
     GUI.

## Crates and order of implementation

### 1. `crates/song/sm-pkg`

Binary package container (16-byte header, back-to-back payloads, directory, 24-byte footer) plus
safe package file naming helpers.

- **From:** `km-kmpkg/src/container.rs` (base, includes v2 linked entries, streaming writer,
  `raw_copy`, `verify`, `read_capped`, write-order preservation) + `pm-pkg/src/container.rs`
  (whole-entry CRC-verified read) + identical `file_stem`, `name_slug`, `is_safe_name` from both
  `manifest.rs` files.
- **API:**
  - `Format { magic: [u8; 8], footer_magic: [u8; 8], allow_linked: bool }`
  - `Method { Stored, Deflate, Linked }`
  - `Entry { name, method, offset, stored_len, real_len, crc }`
  - `Container<R>`: `open(reader, format)`, `flags() -> u32`, `entry`, `contains`, `entries`,
    `read_entry` (streaming capped read, no CRC check), `read_verified` (capped read + length and
    CRC-32 verification), `verify`, `reader_mut`, `into_inner`.
  - `Writer<W>`: `new(writer, format)`, `with_flags(writer, format, flags)`, `write_entry`,
    `stream_entry`, `link_entry`, `raw_copy`, `finish`.
  - `read_capped`, `is_safe_linked_path`, `is_safe_name`, `name_slug`, `file_stem`.
  - `ContainerError` (`thiserror`, product-neutral messages).
- **Dependencies:** `crc32fast`, `flate2`, `thiserror`.

### 2. `crates/song/sm-fixes`

MIDI fix enum, wire-compatible JSON format, live `ChannelFixes` table, GM program names, and
time-base-agnostic automatic/suggested detectors.

- **From:** `km-fixes` (base: `ChannelFixes`, `resolve`, `describe`, `ignore_bank_select`,
  `recenter_bend` detector and `stranded_from`, GM1 program names) + `pm-song/src/fixes.rs`
  (`silent_channels` detector, `Display` impl, `Fix::Unknown` preservation) +
  `pm-pkg/src/fixes.rs` (same JSON schema).
- **API:**
  - `Fix` (`IgnoreBankSelect { channel }`, `MuteChannel { channel }`, `ForceProgram { channel, program }`,
    `RecenterBend { channel }`, `Unknown(String)`).
  - JSON serialization (optional `serde` feature, enabled by default): `#[serde(tag = "fix", rename_all = "snake_case")]`
    with `"recentre_bend"` preserved on the wire for `RecenterBend`, channel/program range
    validation, and lossless `Unknown` round-tripping.
  - `ChannelFixes` + `resolve(&[Fix]) -> ChannelFixes` (heap-free `Copy` table for audio threads).
  - `FixEvent { time: u64, channel: u8, kind: FixEventKind }` — time is opaque units (ticks in
    KaraokeMachine, microseconds in PianoMachine).
  - Detectors:
    - `ignore_bank_select::detect(events, drum_channels)`
    - `silent_channels::detect(events)`
    - `recenter_bend::detect(events, drum_channels, wait_gap)` and
      `recenter_bend::stranded_from(value, time, wait_gap)` (KaraokeMachine passes
      `ticks_per_quarter`, PianoMachine passes `500_000` µs).
  - `GM_PROGRAMS` and `program_name(u8)`, `force_program::allows(u8)`.
- **Dependencies:** `serde`, `serde_json` (behind `serde` feature, default on).

### 3. `crates/song/sm-melody`

Per-channel MIDI statistics and vocal melody channel detection/ranking.

- **From:** `km-suitability/src/{channel,melody,thresholds}.rs` and
  `pm-suitability/src/{channel,melody,thresholds}.rs`.
- **API:**
  - `MelodyThresholds` (`Default` matching the shared constants, plus `is_vocal_range`).
  - `ChannelStats` (shared fields + `onset_ms: Vec<u32>`, `sounding_us: u64`, `programs: Vec<u8>`).
  - `measure_notes` (from paired microsecond notes, for PianoMachine) and `measure_events` (from
    unpaired timed events + `to_ms` / `to_us` conversion, for KaraokeMachine).
  - `MelodyLyrics<'a>` (`syllable_ms`, `line_start_ms`, `letter_typed`) + `is_letter_typed`.
  - `MelodySignal`, `MelodyChannel`, `MelodyEvidence`, `Abstention`, `MelodyOutcome`.
  - `detect(channels, lyrics, thresholds)`, `rank(channels, lyrics, thresholds)`,
    `notes_on_the_words(lyrics, stats, thresholds)`.
- **Dependencies:** `serde` (behind `serde` feature, default on). Zero `midly`, `sm-lyrics`, or
  `tempo` dependency.

### 4. `crates/song/sm-lyrics`

Encoding detection, text folding, contact redaction, underscore/syllable spacing, musical
annotations and chord marks, notices/banners, shouted-text recasing, MIDI lyric extraction,
microsecond `LyricTimeline` building, and shared `lyrics` + `sync` suitability scoring.

- **From:** `km-song/src/{encoding,redact,spacing,karaoke,timeline,text}.rs` +
  `pm-song/src/lyrics.rs` and `pm-song/src/lyrics/*.rs` + shared lyrics/sync suitability from
  `km-suitability/src/suitability.rs` and `pm-suitability/src/lyrics.rs`.
- **Modules:**
  - `encoding`: `TextDecoder`, `EncodingSource`, `resolve` (declared label + optional BCP-47
    language or TLD domain hint, KM's Vietnamese/CJK/strict-multibyte/ornament-skip heuristics),
    `is_known_label`, `decode_text_file`, `from_utf16`.
  - `fold`: SQLite `unicode61`-compatible accent/case folding (`fold`, `FOLD_REVISION`).
  - `redact`: `MASK`, `contact_spans`, `redact`.
  - `spacing`: `SpaceMark`, `marks`, `resolve`, `SYLLABLE_DIVIDER`, `WordEnds`, `classify_word_ends`.
  - `annotations`: key signatures, harmonica tabs, `Dialect`, and `%` chord mark extraction
    (`ChordMark { time_us: u64, symbol: String }`).
  - `notices`: `looks_like_a_credit`, `is_only_a_legal_notice`, `looks_like_a_banner`,
    `trim_banners`.
  - `recase`: `recase_shouted`.
  - `timeline`: `Syllable`, `LyricLine`, `LyricTimeline`, `LyricGranularity`, `LineBreak`,
    `RawSyllable`, `BuildOptions`, `LineInference`, `build_timeline`, `preview`, `once_per_singer`.
  - `midi`: MIDI track extraction (`KaraokeFlavor`, `KaraokeMeta`, `MidiLyricsOptions`,
    `extract_midi_lyrics` over `midly::Smf` + tick-to-microsecond conversion).
  - `suitability`: `SuitabilityThresholds`, `LyricContent`, `LyricsAssessment`, `LyricsWarning`,
    `assess`, `is_credit_line`, `is_chord_symbol`, `sync_alignment`.
- **Dependencies:** `encoding_rs`, `chardetng`, `midly`, `serde` (optional, default on), `thiserror`.

## Finishing milestone 6

1. [x] Land all four crates in `songmachine-lib`, pass `task check`, and tag `v0.6.0` (`48e6b4d`).
2. [x] Switch PianoMachine (`pm-pkg`, `pm-song`, `pm-suitability`) to `v0.6.0`, delete the copied
   modules, and remove the corresponding rows from `docs/architecture/from-karaokemachine.md` (PR #123).
3. [x] Switch KaraokeMachine (`km-kmpkg`, `km-fixes`, `km-song`'s `encoding`/`redact`/`spacing`/`fold`,
   and `km-suitability`'s `melody`) to `v0.6.0` and delete the duplicated modules (PR #288).
4. [ ] Optional follow-up: migrate KaraokeMachine's tick-based `LyricTimeline` (`km-song`,
   `km-display`, `karaokemachine/src/sync.rs`, and `.kmpkg`/`km-api` serde compatibility shim) onto
   `sm_lyrics::LyricTimeline` in microseconds, then delete `docs/plans/song.md` and
   `docs/plans/crate-layout.md`.
