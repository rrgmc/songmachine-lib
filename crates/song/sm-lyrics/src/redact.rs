//! Masking email addresses, web addresses, and telephone numbers in lyric lines.

use std::ops::Range;

/// Replacement string for each redacted contact-detail span.
pub const MASK: &str = "—";

/// Returns non-overlapping, ordered byte ranges of `line` that contain contact details.
///
/// Empty when the line is clean.
#[must_use]
pub fn contact_spans(line: &str) -> Vec<Range<usize>> {
    let mut spans: Vec<Range<usize>> = Vec::new();
    let mut addressed = false;

    for (start, token) in tokens(line) {
        let lower = token.to_lowercase();
        if is_web(&lower) || is_email(&lower) {
            spans.push(start..start + token.len());
            addressed = true;
        }
    }

    let contact_shaped = !line.split_whitespace().any(|token| {
        let lower = token.to_lowercase();
        !is_telephone(token)
            && !is_web(&lower)
            && !is_email(&lower)
            && token.chars().any(char::is_alphabetic)
    });

    if addressed || contact_shaped {
        for (start, token) in tokens(line) {
            let range = start..start + token.len();
            if spans.iter().any(|span| overlaps(span, &range)) {
                continue;
            }
            if is_telephone(token) {
                spans.push(range);
            }
        }
    }

    spans.sort_by_key(|span| span.start);
    spans
}

/// Replaces every range reported by [`contact_spans`] with [`MASK`], or returns `None` if clean.
#[must_use]
pub fn redact(line: &str) -> Option<String> {
    let spans = contact_spans(line);
    if spans.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(line.len());
    let mut cursor = 0_usize;
    for span in spans {
        out.push_str(&line[cursor..span.start]);
        out.push_str(MASK);
        cursor = span.end;
    }
    out.push_str(&line[cursor..]);
    Some(out)
}

fn tokens(line: &str) -> impl Iterator<Item = (usize, &str)> {
    line.split_whitespace()
        .map(move |token| (offset_of(line, token), token))
}

fn offset_of(line: &str, token: &str) -> usize {
    token.as_ptr() as usize - line.as_ptr() as usize
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

fn is_email(token: &str) -> bool {
    let Some((before, host)) = token.rsplit_once('@') else {
        return false;
    };
    if before.chars().filter(|c| c.is_alphanumeric()).count() == 0 {
        return false;
    }
    let host = host.trim_end_matches(|c: char| !c.is_alphanumeric());
    host.contains('.') && host.len() > 3
}

fn is_web(token: &str) -> bool {
    token.contains("http://") || token.contains("https://") || token.contains("www.")
}

fn is_telephone(token: &str) -> bool {
    let digits = token.chars().filter(char::is_ascii_digit).count();
    if digits < 7 {
        return false;
    }
    token
        .chars()
        .all(|c| c.is_ascii_digit() || "()-. /+*".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_addresses_and_preserves_lyrics() {
        assert_eq!(
            redact("Sung by someone@example.com tonight").as_deref(),
            Some("Sung by — tonight")
        );
        assert_eq!(
            redact("Visit https://example.test/kar now").as_deref(),
            Some("Visit — now")
        );
        assert_eq!(redact("867-5309 I got it"), None);
        assert_eq!(
            redact("call 867-5309 or www.example.com").as_deref(),
            Some("call — or —")
        );
        assert_eq!(redact("meet me @ the corner"), None);
    }

    #[test]
    fn handles_repeated_tokens_and_multibyte_chars() {
        assert_eq!(
            redact("www.example.com www.example.com").as_deref(),
            Some("— —")
        );
        assert_eq!(
            redact("coração someone@example.com coração").as_deref(),
            Some("coração — coração")
        );
    }
}
