//! Safe package file stems and component names.

/// Fallback id when an id folds to nothing usable as a file name.
const UNNAMED_ID: &str = "package";

/// Maximum length of a generated package file stem in characters.
pub const MAX_STEM_CHARS: usize = 80;

/// Folds a human-readable package name into a cross-platform ASCII slug.
///
/// Lowercases, collapses spaces and dashes to single dashes, keeps ASCII letters, digits, dots,
/// and underscores, and returns `None` if no ASCII alphanumeric character remains.
#[must_use]
pub fn name_slug(name: &str) -> Option<String> {
    let mut slug = String::new();
    for character in name.trim().to_lowercase().chars() {
        match character {
            'a'..='z' | '0'..='9' | '.' | '_' => slug.push(character),
            ' ' | '-' if !slug.ends_with('-') => slug.push('-'),
            _ => {}
        }
    }
    let slug = slug.trim_matches('-').to_owned();
    slug.chars()
        .any(|character| character.is_ascii_alphanumeric())
        .then_some(slug)
}

/// Whether `value` is safe as a single path component: non-empty, no separators, no drive colon,
/// no control characters, and non-empty after stripping dots and whitespace.
#[must_use]
pub fn is_safe_name(value: &str) -> bool {
    !value.is_empty()
        && !value.contains(['/', '\\', ':'])
        && !value.chars().any(char::is_control)
        && value
            .trim_matches(|c: char| c == '.' || c.is_whitespace())
            .chars()
            .next()
            .is_some()
}

/// Builds the extension-free file stem for a package from its `id` and `name`.
///
/// Produces `<slug>-<id>` truncated to [`MAX_STEM_CHARS`], or just `<id>` when `name` folds to
/// nothing.
#[must_use]
pub fn file_stem(id: &str, name: &str) -> String {
    let id = nameable_id(id);
    let Some(mut slug) = name_slug(name) else {
        return id;
    };
    slug.truncate(MAX_STEM_CHARS.saturating_sub(id.chars().count() + 1));
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        return id;
    }
    format!("{slug}-{id}")
}

fn nameable_id(id: &str) -> String {
    let usable = if is_safe_name(id) {
        id.to_owned()
    } else {
        name_slug(id).unwrap_or_else(|| UNNAMED_ID.to_owned())
    };
    usable.chars().take(MAX_STEM_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_safe_file_stems() {
        assert_eq!(file_stem("abc123", "My Songbook"), "my-songbook-abc123");
        assert_eq!(file_stem("abc123", "!!!"), "abc123");
        assert_eq!(file_stem("a/b", "Rock"), "rock-ab");
        assert_eq!(file_stem("...", ""), "package");
        let long = file_stem("id1", &"a ".repeat(100));
        assert!(long.chars().count() <= MAX_STEM_CHARS);
        assert!(long.ends_with("-id1"));
    }

    #[test]
    fn validates_safe_names() {
        assert!(is_safe_name("pack-01"));
        assert!(!is_safe_name(""));
        assert!(!is_safe_name(".."));
        assert!(!is_safe_name("a/b"));
        assert!(!is_safe_name("a:b"));
        assert!(!is_safe_name("a\0b"));
    }
}
