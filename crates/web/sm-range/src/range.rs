//! The `Range` and `Content-Range` headers, for a single range of bytes.

/// What a `Range` header asks of a file of known length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requested {
    /// No range, or one this server ignores (another unit, several ranges, bad syntax): the whole
    /// file, answered `200`.
    Whole,
    /// One range of bytes, `start..=end`, both inside the file: answered `206`.
    Part {
        /// First byte.
        start: u64,
        /// Last byte, inclusive.
        end: u64,
    },
    /// A well-formed range that starts past the end of the file: answered `416`.
    Unsatisfiable,
}

/// Interprets a `Range` header value against a file of `len` bytes.
///
/// Understands `bytes=a-b`, `bytes=a-` and the suffix form `bytes=-n`. A list of several ranges,
/// another unit, or anything malformed is [`Requested::Whole`], which RFC 9110 permits: a server
/// may always ignore `Range`.
#[must_use]
pub fn parse_range(value: &str, len: u64) -> Requested {
    let Some(spec) = value.trim().strip_prefix("bytes=") else {
        return Requested::Whole;
    };
    let spec = spec.trim();
    if spec.contains(',') {
        return Requested::Whole;
    }
    let Some((first, last)) = spec.split_once('-') else {
        return Requested::Whole;
    };
    let (first, last) = (first.trim(), last.trim());
    if first.is_empty() {
        // Suffix: the last `n` bytes.
        let Some(count) = parse_digits(last) else {
            return Requested::Whole;
        };
        if count == 0 || len == 0 {
            return Requested::Unsatisfiable;
        }
        return Requested::Part {
            start: len.saturating_sub(count),
            end: len - 1,
        };
    }
    let Some(start) = parse_digits(first) else {
        return Requested::Whole;
    };
    let end = if last.is_empty() {
        None
    } else {
        match parse_digits(last) {
            Some(end) if end >= start => Some(end),
            _ => return Requested::Whole,
        }
    };
    if start >= len {
        return Requested::Unsatisfiable;
    }
    Requested::Part {
        start,
        end: end.map_or(len - 1, |end| end.min(len - 1)),
    }
}

/// A parsed `Content-Range` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentRange {
    /// `bytes start-end/len`: the part a `206` carries.
    Part {
        /// First byte.
        start: u64,
        /// Last byte, inclusive.
        end: u64,
        /// The whole file's length.
        len: u64,
    },
    /// `bytes */len`: the length a `416` reports.
    Unsatisfied {
        /// The whole file's length.
        len: u64,
    },
}

/// Parses a `Content-Range` header value. A length of `*` (unknown) is refused.
#[must_use]
pub fn parse_content_range(value: &str) -> Option<ContentRange> {
    let rest = value.trim().strip_prefix("bytes ")?.trim();
    let (range, len) = rest.split_once('/')?;
    let len = parse_digits(len.trim())?;
    if range.trim() == "*" {
        return Some(ContentRange::Unsatisfied { len });
    }
    let (start, end) = range.trim().split_once('-')?;
    let (start, end) = (parse_digits(start)?, parse_digits(end)?);
    if start > end || end >= len {
        return None;
    }
    Some(ContentRange::Part { start, end, len })
}

fn parse_digits(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_three_single_range_forms() {
        assert_eq!(
            parse_range("bytes=0-9", 100),
            Requested::Part { start: 0, end: 9 }
        );
        assert_eq!(
            parse_range("bytes=90-", 100),
            Requested::Part { start: 90, end: 99 }
        );
        assert_eq!(
            parse_range("bytes=-10", 100),
            Requested::Part { start: 90, end: 99 }
        );
        assert_eq!(
            parse_range("bytes=-500", 100),
            Requested::Part { start: 0, end: 99 }
        );
        assert_eq!(
            parse_range("bytes=50-500", 100),
            Requested::Part { start: 50, end: 99 }
        );
    }

    #[test]
    fn a_range_past_the_end_is_unsatisfiable() {
        assert_eq!(parse_range("bytes=100-", 100), Requested::Unsatisfiable);
        assert_eq!(parse_range("bytes=100-200", 100), Requested::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-", 0), Requested::Unsatisfiable);
        assert_eq!(parse_range("bytes=-0", 100), Requested::Unsatisfiable);
    }

    #[test]
    fn anything_else_is_the_whole_file() {
        for value in [
            "",
            "bytes=",
            "bytes=a-b",
            "bytes=9-1",
            "bytes=0-1,5-6",
            "items=0-9",
            "bytes=--1",
        ] {
            assert_eq!(parse_range(value, 100), Requested::Whole, "{value}");
        }
    }

    #[test]
    fn content_range_round_trips_what_the_server_writes() {
        assert_eq!(
            parse_content_range("bytes 0-9/100"),
            Some(ContentRange::Part {
                start: 0,
                end: 9,
                len: 100
            })
        );
        assert_eq!(
            parse_content_range("bytes */0"),
            Some(ContentRange::Unsatisfied { len: 0 })
        );
        assert_eq!(parse_content_range("bytes 0-100/100"), None);
        assert_eq!(parse_content_range("bytes 0-9/*"), None);
    }
}
