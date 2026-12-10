//! Extracting microsecond lyrics, chord marks, and decoded track names from Standard MIDI files.

use midly::{MetaMessage, Smf, TrackEventKind};
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::annotations::{self, ANNOTATION_MARK, ChordMark, Dialect};
use crate::encoding::TextDecoder;
use crate::spacing;
use crate::timeline::{BuildOptions, LineBreak, LyricTimeline, RawSyllable, build_timeline};

const SOFT_KARAOKE_MAGIC: &str = "@KMIDI KARAOKE FILE";
const DEFAULT_LYRIC_TRACK_NAMES: [&str; 6] =
    ["words", "lyrics", "lyric", "letra", "letras", "vocal"];
const MIN_CHORD_MARKS: usize = 8;
const MAX_CHORD_SYMBOL_CHARS: usize = 12;
const DOUBLED_SHARE_PERCENT: usize = 25;

/// Optional caller hints guiding MIDI lyric encoding resolution.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LyricsHints<'a> {
    /// Explicit WHATWG encoding label (wins when recognized).
    pub encoding: Option<&'a str>,
    /// BCP 47 language tag (e.g. `"pl"`, `"cs-CZ"`).
    pub language: Option<&'a str>,
    /// Explicit TLD hint (e.g. `b"pl"`, `b"cz"`), taking precedence over `language` if both set.
    pub domain: Option<&'a [u8]>,
}

/// Which MIDI lyric convention a file used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum KaraokeFlavor {
    /// Soft Karaoke (`.kar`, `@KMIDI KARAOKE FILE`).
    SoftKaraoke,
    /// Standard MIDI Lyric meta events (`0x05`).
    LyricEvents,
    /// Text meta events on a track named for lyrics.
    NamedTextTrack,
    /// No lyrics found.
    #[default]
    None,
}

/// Options controlling MIDI lyric extraction and timeline building.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiLyricsOptions {
    /// Timeline grouping and clean-up options.
    pub build: BuildOptions,
    /// Whether named text track matching uses substring matching (`true`) or exact case-insensitive
    /// matching (`false`).
    pub named_track_substring: bool,
    /// Track names recognized as lyric tracks in the named-text-track fallback.
    pub lyric_track_names: &'static [&'static str],
}

impl Default for MidiLyricsOptions {
    fn default() -> Self {
        Self {
            build: BuildOptions::default(),
            named_track_substring: false,
            lyric_track_names: &DEFAULT_LYRIC_TRACK_NAMES,
        }
    }
}

/// Result of extracting lyrics from a MIDI file.
#[derive(Debug, Clone)]
pub struct MidiLyrics {
    /// Built microsecond lyric timeline.
    pub timeline: LyricTimeline,
    /// Which MIDI lyric convention matched.
    pub flavor: KaraokeFlavor,
    /// Character encoding decoder resolved for the file.
    pub decoder: TextDecoder,
    /// `%`-marked chord symbols extracted from the fullest chord stream, in microseconds.
    pub chord_marks: Vec<ChordMark>,
    /// Decoded track names (one slot per MIDI track).
    pub track_names: Vec<Option<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Lyric,
    TrackName,
}

struct TickRaw {
    tick: u64,
    text: String,
    break_before: LineBreak,
    end_tick: Option<u64>,
}

/// Resolves the character encoding of a MIDI file's text/lyric events using `hints`.
#[must_use]
pub fn detect_midi_encoding(smf: &Smf<'_>, hints: LyricsHints<'_>) -> TextDecoder {
    let events = text_events(smf);
    let samples: Vec<&[u8]> = events.iter().map(|(_, _, _, bytes)| *bytes).collect();
    resolve_decoder(&samples, hints)
}

/// Extracts lyrics, chord marks, and decoded track names from `smf`, converting MIDI ticks to
/// microseconds via `tick_to_us`.
#[must_use]
pub fn extract_midi_lyrics(
    smf: &Smf<'_>,
    tick_to_us: impl Fn(u64) -> u64,
    hints: LyricsHints<'_>,
    options: &MidiLyricsOptions,
) -> MidiLyrics {
    let events = text_events(smf);
    let samples: Vec<&[u8]> = events.iter().map(|(_, _, _, bytes)| *bytes).collect();
    let decoder = resolve_decoder(&samples, hints);
    let decoded: Vec<(usize, u64, Kind, String)> = events
        .iter()
        .map(|&(track, tick, kind, bytes)| (track, tick, kind, decoder.decode(bytes)))
        .collect();

    let (flavor, tick_raws) = pick(&decoded, options);
    let raws: Vec<RawSyllable> = tick_raws
        .into_iter()
        .map(|r| RawSyllable {
            time_us: tick_to_us(r.tick),
            text: r.text,
            break_before: r.break_before,
            end_us: r.end_tick.map(&tick_to_us),
        })
        .collect();
    let timeline = build_timeline(raws, &options.build);

    let chord_marks = extract_chord_marks(&decoded)
        .into_iter()
        .map(|(tick, symbol)| ChordMark {
            time_us: tick_to_us(tick),
            symbol,
        })
        .collect();

    let mut track_names = vec![None; smf.tracks.len()];
    for (track, _, kind, name) in &decoded {
        if *kind == Kind::TrackName
            && let Some(slot) = track_names.get_mut(*track)
            && slot.is_none()
        {
            let name = name.trim_matches(|c: char| c.is_whitespace() || c == '\0');
            if !name.is_empty() {
                *slot = Some(name.to_owned());
            }
        }
    }

    MidiLyrics {
        timeline,
        flavor,
        decoder,
        chord_marks,
        track_names,
    }
}

fn resolve_decoder(samples: &[&[u8]], hints: LyricsHints<'_>) -> TextDecoder {
    if hints.domain.is_some() {
        TextDecoder::resolve_for_domain(samples, hints.encoding, hints.domain)
    } else {
        TextDecoder::resolve_for_language(samples, hints.encoding, hints.language)
    }
}

fn text_events<'a>(smf: &Smf<'a>) -> Vec<(usize, u64, Kind, &'a [u8])> {
    let mut events = Vec::new();
    for (track, events_of_track) in smf.tracks.iter().enumerate() {
        let mut tick = 0_u64;
        for event in events_of_track {
            tick += u64::from(event.delta.as_int());
            let (kind, bytes) = match event.kind {
                TrackEventKind::Meta(MetaMessage::Text(b)) => (Kind::Text, b),
                TrackEventKind::Meta(MetaMessage::Lyric(b)) => (Kind::Lyric, b),
                TrackEventKind::Meta(MetaMessage::TrackName(b)) => (Kind::TrackName, b),
                _ => continue,
            };
            events.push((track, tick, kind, bytes));
        }
    }
    events
}

fn pick(
    decoded: &[(usize, u64, Kind, String)],
    options: &MidiLyricsOptions,
) -> (KaraokeFlavor, Vec<TickRaw>) {
    let named = |track: usize, names: &[&str], substring: bool| {
        decoded.iter().any(|(t, _, kind, name)| {
            if *t != track || *kind != Kind::TrackName {
                return false;
            }
            let cleaned = name.trim_matches(|c: char| c.is_whitespace() || c == '\0');
            if substring {
                let lower = cleaned.to_lowercase();
                names.iter().any(|n| lower.contains(&n.to_lowercase()))
            } else {
                names.iter().any(|n| cleaned.eq_ignore_ascii_case(n))
            }
        })
    };

    // 1. Soft Karaoke.
    let magic = decoded
        .iter()
        .find(|(_, _, kind, text)| *kind == Kind::Text && text.trim() == SOFT_KARAOKE_MAGIC)
        .map(|(track, ..)| *track);
    if let Some(info_track) = magic {
        let mut counts: Vec<(usize, usize)> = Vec::new();
        for (track, _, kind, text) in decoded {
            if *kind != Kind::Text || text.starts_with('@') || text.trim().is_empty() {
                continue;
            }
            match counts.iter_mut().find(|(t, _)| t == track) {
                Some((_, n)) => *n += 1,
                None => counts.push((*track, 1)),
            }
        }
        let rank = |&(track, n): &(usize, usize)| (named(track, &["words"], false), n);
        let lyric_track = counts
            .iter()
            .filter(|(track, _)| *track != info_track)
            .max_by_key(|e| rank(e))
            .or_else(|| counts.iter().max_by_key(|e| rank(e)))
            .map(|(track, _)| *track);
        if let Some(lyric_track) = lyric_track {
            let raws = collect(decoded, |track, kind, text| {
                kind == Kind::Text && track == lyric_track && !text.starts_with('@')
            });
            if !raws.is_empty() {
                return (KaraokeFlavor::SoftKaraoke, raws);
            }
        }
    }

    // 2. Lyric meta events (excluding dedicated harmonica tab tracks).
    let tab_tracks = annotations::harmonica_tab_tracks(
        decoded
            .iter()
            .filter(|(_, _, kind, _)| *kind == Kind::Lyric)
            .map(|(track, _, _, text)| (*track, text.as_str())),
    );
    let raws = collect(decoded, |track, kind, _| {
        kind == Kind::Lyric && !tab_tracks.contains(&track)
    });
    if !raws.is_empty() {
        return (KaraokeFlavor::LyricEvents, raws);
    }

    // 3. Text events on a track named for lyrics.
    let track = decoded.iter().map(|(track, ..)| *track).find(|track| {
        named(
            *track,
            options.lyric_track_names,
            options.named_track_substring,
        )
    });
    match track {
        Some(lyric_track) => {
            let raws = collect(decoded, |track, kind, text| {
                kind == Kind::Text && track == lyric_track && !text.starts_with('@')
            });
            if raws.is_empty() {
                (KaraokeFlavor::None, Vec::new())
            } else {
                (KaraokeFlavor::NamedTextTrack, raws)
            }
        }
        None => (KaraokeFlavor::None, Vec::new()),
    }
}

fn collect(
    decoded: &[(usize, u64, Kind, String)],
    accept: impl Fn(usize, Kind, &str) -> bool,
) -> Vec<TickRaw> {
    let taken: Vec<(usize, u64, &str)> = decoded
        .iter()
        .filter(|(track, _, kind, text)| accept(*track, *kind, text))
        .map(|(track, tick, _, text)| (*track, *tick, text.as_str()))
        .collect();
    let dialect = Dialect::of(taken.iter().map(|(_, _, text)| *text));
    if let Some(raws) = once_per_singer(&taken, dialect) {
        return raws;
    }
    raws_of(taken.iter().map(|(_, tick, text)| (*tick, *text)), dialect)
}

type Marks = Vec<(u64, String)>;

fn extract_chord_marks(decoded: &[(usize, u64, Kind, String)]) -> Marks {
    let reading = Dialect {
        angle_starts_lines: true,
        ..Dialect::default()
    };
    let mut streams: Vec<((usize, Kind), Marks)> = Vec::new();
    for (track, tick, kind, text) in decoded {
        if *kind == Kind::TrackName {
            continue;
        }
        let (_, body, _) = annotations::split_marks(text, reading);
        let body: String = body.chars().filter(|c| !c.is_control()).collect();
        let Some(symbol) = body.strip_prefix(ANNOTATION_MARK).map(str::trim) else {
            continue;
        };
        if symbol.is_empty() {
            continue;
        }
        let key = (*track, *kind);
        let mark = (*tick, symbol.to_owned());
        match streams.iter_mut().find(|(k, _)| *k == key) {
            Some((_, marks)) => marks.push(mark),
            None => streams.push((key, vec![mark])),
        }
    }
    let mut best: Option<Marks> = None;
    for (_, marks) in streams {
        let mut ticks: Vec<u64> = marks.iter().map(|(tick, _)| *tick).collect();
        ticks.dedup();
        let short = marks
            .iter()
            .filter(|(_, symbol)| symbol.chars().count() <= MAX_CHORD_SYMBOL_CHARS)
            .count();
        if ticks.len() >= MIN_CHORD_MARKS
            && short * 2 >= marks.len()
            && best.as_ref().is_none_or(|b| marks.len() > b.len())
        {
            best = Some(marks);
        }
    }
    let mut marks = best.unwrap_or_default();
    marks.sort_by_key(|(tick, _)| *tick);
    marks
}

fn once_per_singer(taken: &[(usize, u64, &str)], dialect: Dialect) -> Option<Vec<TickRaw>> {
    let mut tracks: Vec<usize> = taken.iter().map(|(track, ..)| *track).collect();
    tracks.sort_unstable();
    tracks.dedup();
    if tracks.len() < 2 {
        return None;
    }
    let mut parts: Vec<Vec<TickRaw>> = tracks
        .iter()
        .map(|&track| {
            raws_of(
                taken
                    .iter()
                    .filter(|(t, ..)| *t == track)
                    .map(|(_, tick, text)| (*tick, *text)),
                dialect,
            )
        })
        .filter(|part| part.iter().any(|raw| !letters_of(&raw.text).is_empty()))
        .collect();
    if parts.len() < 2 || !sung_twice(&parts) {
        return None;
    }

    parts.sort_by_key(|part| {
        std::cmp::Reverse(
            part.iter()
                .map(|raw| letters_of(&raw.text).len())
                .sum::<usize>(),
        )
    });
    let marked = parts
        .iter()
        .flatten()
        .any(|raw| raw.break_before != LineBreak::None);
    let mut spans: Vec<(u64, u64)> = Vec::new();
    let mut kept: Vec<TickRaw> = Vec::new();
    for part in parts {
        let mut added = Vec::new();
        for mut line in lines_of(part) {
            if marked {
                line[0].break_before = line[0].break_before.max(LineBreak::Line);
            }
            let start = line[0].tick;
            let end = line
                .iter()
                .map(|raw| raw.end_tick.unwrap_or(raw.tick).max(raw.tick))
                .max()
                .unwrap_or(start);
            if spans.iter().any(|&(from, to)| start <= to && from <= end) {
                continue;
            }
            added.push((start, end));
            kept.extend(line);
        }
        spans.extend(added);
    }
    kept.sort_by_key(|raw| raw.tick);
    Some(kept)
}

fn lines_of(part: Vec<TickRaw>) -> Vec<Vec<TickRaw>> {
    let mut lines: Vec<Vec<TickRaw>> = Vec::new();
    for raw in part {
        match lines.last_mut() {
            Some(line) if raw.break_before == LineBreak::None => line.push(raw),
            _ => lines.push(vec![raw]),
        }
    }
    lines
}

fn sung_twice(parts: &[Vec<TickRaw>]) -> bool {
    let mut later = 0_usize;
    let mut repeated = 0_usize;
    for (n, part) in parts.iter().enumerate().skip(1) {
        for raw in part {
            let letters = letters_of(&raw.text);
            if letters.is_empty() {
                continue;
            }
            later += 1;
            if parts[..n].iter().any(|earlier| {
                earlier
                    .iter()
                    .any(|other| other.tick == raw.tick && letters_of(&other.text) == letters)
            }) {
                repeated += 1;
            }
        }
    }
    later > 0 && repeated * 100 >= later * DOUBLED_SHARE_PERCENT
}

fn letters_of(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn raws_of<'a>(taken: impl IntoIterator<Item = (u64, &'a str)>, dialect: Dialect) -> Vec<TickRaw> {
    let mut raws: Vec<TickRaw> = Vec::new();
    let mut pending = LineBreak::None;
    let mut after_key_annotation = false;
    for (tick, text) in taken {
        if text.is_empty() {
            if let Some(last) = raws.last_mut()
                && last.end_tick.is_none()
                && tick > last.tick
            {
                last.end_tick = Some(tick);
            }
            continue;
        }
        let untabbed;
        let text = if dialect.harmonica_tabs {
            untabbed = annotations::without_tabs(text);
            untabbed.as_str()
        } else {
            text
        };
        let (leading, mut body, trailing) = annotations::split_marks(text, dialect);
        let break_before = leading.max(pending);
        pending = trailing;

        if raws.is_empty() {
            let tail = after_key_annotation
                && annotations::annotation_tokens(body).next().is_some()
                && annotations::annotation_tokens(body)
                    .all(|(_, token)| annotations::is_accidental_run(token));
            let end = if tail {
                Some(body.len())
            } else {
                annotations::key_annotation_end(body)
            };
            if let Some(end) = end {
                after_key_annotation = true;
                body = &body[end..];
            }
        }

        let body: String = spacing::resolve(body)
            .chars()
            .filter(|c| !c.is_control())
            .collect();

        let annotation =
            dialect.annotations_are_marked && annotations::opens_with(&body, ANNOTATION_MARK);
        if body.is_empty() || annotation {
            pending = pending.max(break_before);
            continue;
        }
        raws.push(TickRaw {
            tick,
            text: body,
            break_before,
            end_tick: None,
        });
    }
    raws.sort_by_key(|r| r.tick);
    raws
}

#[cfg(test)]
mod tests {
    use midly::num::{u15, u28};
    use midly::{Format, Header, Timing, TrackEvent};

    use super::*;

    fn meta(delta: u32, message: MetaMessage<'static>) -> TrackEvent<'static> {
        TrackEvent {
            delta: u28::new(delta),
            kind: TrackEventKind::Meta(message),
        }
    }

    #[test]
    fn extracts_soft_karaoke_lyrics_in_microseconds() {
        let smf = Smf {
            header: Header::new(Format::Parallel, Timing::Metrical(u15::new(480))),
            tracks: vec![
                vec![meta(0, MetaMessage::Text(b"@KMIDI KARAOKE FILE"))],
                vec![
                    meta(0, MetaMessage::TrackName(b"Words")),
                    meta(480, MetaMessage::Text(b"/Hel")),
                    meta(480, MetaMessage::Text(b"lo ")),
                    meta(480, MetaMessage::Text(b"world")),
                ],
            ],
        };
        // 480 ticks = 500_000 us at 120 bpm.
        let extracted = extract_midi_lyrics(
            &smf,
            |tick| tick * 1_000_000 / 960,
            LyricsHints::default(),
            &MidiLyricsOptions::default(),
        );
        assert_eq!(extracted.flavor, KaraokeFlavor::SoftKaraoke);
        assert_eq!(extracted.timeline.line_count(), 1);
        assert_eq!(extracted.timeline.lines[0].text(), "Hello world");
        assert_eq!(extracted.timeline.lines[0].start_us, 500_000);
        assert_eq!(extracted.track_names[1].as_deref(), Some("Words"));
    }
}
