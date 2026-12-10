//! Recognizing producer credits, publisher notices, labels, and ornaments in lyric lines.

use crate::fold::fold;

const LEGAL: [&str; 10] = [
    "©",
    "(c)",
    "copyright",
    "rights reserved",
    "rights secured",
    "todos os direitos",
    "not for broadcast",
    "transmission of any kind",
    "do not duplicate",
    "not for rental",
];

/// Whether `value` looks like a producer or arranger credit.
#[must_use]
pub fn looks_like_a_credit(value: &str) -> bool {
    const PHRASES: [&str; 16] = [
        "karaoke by",
        "kar by",
        "midi by",
        "sequenced by",
        "sequence by",
        "arranged by",
        "transcribed by",
        "created by",
        "produced by",
        "www.",
        "by:",
        "realizado por",
        "editado por",
        "produzido por",
        "gravado por",
        "arranjo de",
    ];
    const WORDS: [&str; 2] = ["karaok", "sequenc"];

    let lower = value.to_lowercase();
    PHRASES.iter().any(|phrase| lower.contains(phrase))
        || WORDS.iter().any(|word| lower.contains(word))
}

/// Whether `line` is exclusively a publisher's legal notice (safe to drop anywhere in a song).
#[must_use]
pub fn is_only_a_legal_notice(line: &str) -> bool {
    let lower = line.trim().to_lowercase();
    if lower.is_empty() {
        return false;
    }
    if !LEGAL.iter().any(|mark| lower.contains(mark)) {
        return false;
    }

    let folded = fold(line);
    let mut allowed: Vec<&str> = Vec::new();
    let marks: Vec<String> = LEGAL.iter().map(|mark| fold(mark)).collect();
    for mark in &marks {
        allowed.extend(mark.split(' ').filter(|word| !word.is_empty()));
    }
    allowed.extend([
        "all",
        "international",
        "not",
        "for",
        "of",
        "any",
        "kind",
        "or",
        "and",
        "no",
        "reservados",
        "reservadas",
    ]);

    folded
        .split(' ')
        .filter(|word| !word.is_empty())
        .all(|word| allowed.contains(&word) || is_a_year(word))
}

fn is_a_year(word: &str) -> bool {
    word.len() == 4
        && word.chars().all(|c| c.is_ascii_digit())
        && (word.starts_with("19") || word.starts_with("20"))
}

/// Whether `line` looks like a non-sung banner (credit, contact info, legal notice, track label,
/// single stray char, bare digits, ornament, or telephone number).
#[must_use]
pub fn looks_like_a_banner(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_lowercase();

    if looks_like_a_credit(trimmed) {
        return true;
    }
    if lower.contains("http://") || lower.contains("https://") {
        return true;
    }
    if let Some((_, rest)) = lower.split_once('@')
        && let Some(host) = rest.split_whitespace().next()
        && host.contains('.')
        && host.len() > 3
    {
        return true;
    }
    if LEGAL.iter().any(|mark| lower.contains(mark)) {
        return true;
    }

    const LABELS: [&str; 22] = [
        "midi",
        "vocals",
        "vocal",
        "vocal line",
        "voice",
        "melody",
        "words",
        "lyrics",
        "lyric",
        "text",
        "track",
        "untitled",
        "intro",
        "outro",
        "chorus",
        "refrao",
        "instrumental",
        "song title",
        "title",
        "artist",
        "song artist",
        "performer",
    ];
    let folded = fold(trimmed);
    if LABELS.contains(&folded.as_str()) {
        return true;
    }
    if folded.chars().count() == 1 {
        return true;
    }
    if trimmed.chars().all(|ch| ch.is_ascii_digit()) {
        return true;
    }

    const CREDIT_WORDS: [&str; 2] = ["producoes", "sincroniz"];
    if CREDIT_WORDS.iter().any(|word| folded.contains(word)) {
        return true;
    }
    if !trimmed.chars().any(char::is_alphanumeric) {
        return true;
    }

    let digits = trimmed.chars().filter(char::is_ascii_digit).count();
    let solid = trimmed.chars().filter(|ch| !ch.is_whitespace()).count();
    digits >= 7 && digits * 2 >= solid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_pure_legal_notices_from_named_banners_and_lyrics() {
        assert!(is_only_a_legal_notice("DO NOT DUPLICATE. NOT FOR RENTAL."));
        assert!(is_only_a_legal_notice("Todos os direitos reservados"));
        assert!(!is_only_a_legal_notice("Copyright 1994 Some Publisher"));
        assert!(looks_like_a_banner("Copyright 1994 Some Publisher"));
        assert!(!is_only_a_legal_notice(
            "All the rights and wrongs of loving you"
        ));
        assert!(!looks_like_a_banner("1, 2, 3, 4"));
        assert!(!looks_like_a_banner("meet me @ the corner"));
    }
}
