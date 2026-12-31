# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.9.3] - 2026-12-31

### Changed

- `sm-bank` downloads with the system's TLS on iOS, through the Security framework, instead of rustls and `ring`. An app that uses only the system's encryption needs no encryption documents for the App Store. Other platforms do not change. `sm-mirror` and `sm-range` still use rustls on iOS.

## [0.9.2] - 2026-12-15

### Added

- `TextCache::set_budget_px` and `TextCache::budget_px` set and read how much pixel area the cache may hold, so a caller drawing to a large screen can give it room for that screen's larger strings. `TextCache::held_px` says how much it holds now, and `sm_text::cache::DEFAULT_BUDGET_PX` is the 4 megapixels a new cache starts with.

### Fixed

- `sm-text`'s `TextCache` no longer evicts a string used this frame or the one before. A string built near the top of a frame used to evict a row further down that the last frame had drawn, so a caller that skips a string until it is built showed that row blinking off each time a new string arrived. The cache now goes over budget while two frames' strings do not fit.

## [0.9.1] - 2026-12-15

### Added

- `sm-range` sends request headers: `Options::headers` goes with every range request, the first one included, so a client can read from a server that wants `Authorization: Bearer <token>`. It takes the same shape as `sm-mirror`'s `Options::headers`.

### Fixed

- The workspace needs `ureq` 3.5.2 or later. With 3.4.0 every `sm-range` read failed with "response body is larger than request limit", because each read body is exactly as long as its limit.

## [0.9.0] - 2026-12-15

### Added

- `sm-discover`: advertise and find a service on the local network over mDNS, moved out of KaraokeMachine's `km_api::discover` with the service type, default port, fallback name and opt-out variable passed in as a `Service`. It holds the advertiser and its re-publish policy (`Advert`, `advert_action`), the one-shot `browse` and the long-lived `watch::Watcher` over one `Registry`, the shape-checked `url` TXT record (`sighting_url`), and `known`: the remembered service, `choose`, and the id-over-address rule. It enters now because KaraokeMachine's library server uses it and PianoMachine adopts it in the library-server plan's milestone 8.
- `sm-mirror`: keep a folder of files in step with a server's list, by name, size and SHA-256. `Manifest::of_dir` lists a folder; `router` (or `serve_manifest` and `serve_entry`) serves its `manifest.json` and its files by range through `sm-range`; `sync` downloads what is missing or changed into verified temporary files and only then deletes what the server no longer lists and renames the new files in, so a server that does not answer, a name that leaves the folder or a corrupted download leaves the folder exactly as it was. It enters now because KaraokeMachine copies its song library's wallpaper packs into each machine's folder with it, and PianoMachine adopts it in the library-server plan's milestone 8.
- `sm-pkg`: `Window` is an owned, seekable window over one stored entry, from `Container::into_window`. It reads through whatever source the container was opened from, so a package fetched by byte range over the network gives a decoder the same window a `File` does, and `Window<File>` stays the default.
- `sm-range`: a file served and read by HTTP byte range. `serve_file` answers an axum request with `206` and `Content-Range`, `200` for the whole file, or `416` past the end, with an `ETag` and `If-Range`; `Client` opens a URL as a `RemoteFile`, a `Read + Seek + Send + Sync` source that reads ahead and keeps blocks in a disk cache bounded in bytes. A server that does not answer is told apart as `RangeError::Unreachable`, and a file seen before still opens from the cache without it. Used by KaraokeMachine's song library, and adopted by PianoMachine's in the same plan.
- `sm-web-guard`: behind the new `password` feature (off by default), `PasswordGate` exchanges a password for a bearer token, and the `require_token` middleware refuses a request without a valid one. `PasswordGate::read()` is open until a read password is set and issues tokens a client can keep; `PasswordGate::admin()` is closed until a password is set, and never accepts a read token. Passwords are stored as Argon2id hashes, tokens are HMAC-signed with no session table, and logins are rate-limited per address and overall. For the library server's optional read password; KaraokeMachine adopts it there, and PianoMachine in the library plan's milestone 8.

## [0.8.2] - 2026-12-15

### Fixed

- `sm-ui`: `fit` accepts words up to half a pixel wider than their room and keeps a word whole when cutting it would not save room, so a short label such as a language code no longer draws as nothing in a rectangle a float hair narrower than the word; `PopupPicker` sizes its box with a pixel of slack, so its widest row is never exact-fit.

## [0.8.1] - 2026-12-13

### Added

- `sm-text` and `sm-ui`: add `Text::load` and `*_cached` drawing methods (`Layer::draw_cached`, `ScrollView::draw_cached`, `PopupPicker::draw_cached`, `Tooltip::draw_cached`, `draw_label_cached`) plus generic `Canvas<T: RenderTarget>` support on `Shapes::draw` and `outline_rect`, so widgets render onto off-screen software surfaces as well as windows.

## [0.8.0] - 2026-12-13

### Added

- `sm-ui`: add `TextInput`, `TextInputHost`, and `Kind::TextField` (`Layer::text_field`) for single-line editable text input with caret blink timing, UTF-8 cursor movement, word editing, and `SDL_StartTextInput` lifecycle synchronization.
- `sm-ui`: add `ScrollState` and `ScrollView` for clipped scrollable viewports with wheel and touch-drag scrolling, draggable scrollbar thumb, and D-pad focus auto-scrolling.
- `sm-ui`: add `Kind::Slider` (`Layer::slider`, `Layer::slider_with_range`, `slider_value_at`, `slider_step`) for horizontal seek bars and sliders with optional range highlights and D-pad stepping.
- `sm-ui`: add `Tooltip` and `TooltipDelay` for hover/focus key-hint callouts, `PopupPicker` / `PopupItem` for anchored scrollable dropdown pickers with pointer, touch, and D-pad support, and `Glyph::Check`.

## [0.7.3] - 2026-12-13

### Fixed

- `sm-fixes`: the recenter-bend detector reads bends that share a timestamp as one step, the last of them, so a return squeezed into one tick in shuffled order is still found when it stops short of center.

## [0.7.2] - 2026-12-11

### Changed

- Every version has a GitHub release page, with its changelog section as the notes. The code is the same as 0.7.1.

## [0.7.1] - 2026-12-10

### Fixed

- `sm-lyrics` reads Shift-JIS lyrics and titles as Shift-JIS when arrows, stars and other symbols outnumber the kana and kanji (`↓VIB`), or when one byte in the file is not valid Shift-JIS, instead of falling back to windows-1252.

## [0.7.0] - 2026-12-10

### Added

- `sm-text`'s `TextCache::prepare` and `TextCache::prepare_wiped_line` build a string's texture ahead of need, a stage per call until a deadline, with the outline composited a band of scanlines at a time. Drawing a string whose build is in progress finishes it, and the texture is byte for byte the one drawing would have built.

## [0.6.2] - 2026-12-10

### Added

- `sm-locale` writes numbers with a decimal comma in Brazilian Portuguese (`1,5 MB`), with `Locale::decimal_separator` saying which.

## [0.6.1] - 2026-12-10

### Added

- Extend `sm-lyrics` timeline helpers with `LyricTimeline::page_count`, `plain_text`, `line_containing`, `preview_of`, `preview_of_plain_text`, gap-based runaway line splitting (`BuildOptions::split_runaway_by_gap`), and `BuildOptions::break_unmarked_at_word_only`.

## [0.6.0] - 2026-12-10

### Added

- Add the `song` layer crates: `sm-pkg` (binary package container, linked-file path validation, and safe file naming), `sm-fixes` (MIDI fix types, wire-compatible JSON format, `ChannelFixes` table, GM program names, and time-base-agnostic detectors), `sm-melody` (per-channel note/event measurement and vocal melody channel detection/ranking), and `sm-lyrics` (encoding detection, text folding, contact redaction, spacing/word-end classification, annotations/chord marks, notices/banners, shouted-text recasing, microsecond `LyricTimeline`, MIDI lyric extraction, and shared `lyrics` + `sync` suitability scoring).

## [0.5.0] - 2026-12-10

### Added

- Add the `web` layer crates: `sm-web-guard` (loopback `Host` and same-origin/CSRF guards for axum), `sm-web-static` (embedded `style.css`, `ui.js`, and vendored htmx 2.0.4), `sm-folders` (paginated folder/file picker listing and OS shortcuts), and `sm-webshell` (shared `tao` opening geometry and Windows two-slot icon helpers).

## [0.4.0] - 2026-12-10

### Added

- Add the mobile glue crates in `platform`: `sm-android` (JNI context publishing for `cpal`/`midir`, Activity calls, APK `MANIFEST` asset unpacking, audio focus policy and JNI plumbing, internal/external storage queries, panic guard and logger) and `sm-ios` (container directory handoff, C FFI panic guard and string reader, and panic logger).

## [0.3.1] - 2026-12-09

### Fixed

- Removed `ureq`'s `timeout_per_read` call in `sm-bank` so the crate builds cleanly against `ureq` 3.4.0 as well as 3.5+.

## [0.3.0] - 2026-12-09

### Added

- Add the `audio` layer crates: `sm-audio-out` (`cpal` output stream helpers, Windows COM MTA guard, default-device watching, and audio-thread constants), `sm-bank` (known General MIDI SoundFont catalog, digest verification, and HTTPS archive download/install), and `sm-midi-io` (MIDI port listing/matching/opening, reconnection state machine, and Active Sensing liveness watch).

## [0.2.0] - 2026-12-09

### Added

- Add the `screen` layer crates: `sm-qr` (QR matrix encoding and SDL3 drawing), `sm-text` (font discovery, CJK/Thai fallbacks, outlined composition, `TextCache`, and multi-size `Text`), and `sm-ui` (SDL3 widgets, glyphs, shapes, color math, `Theme` value, TV `Scale`, and D-pad focus).

## [0.1.0] - 2026-12-09

### Added

- Add the initial `platform` layer crates: `sm-locale` (with optional `askama` filter), `sm-osopen`, `sm-androidlog`, and `sm-register`.
