//! Which language a surface speaks, and the messages it says in it.
//!
//! **The machinery is here and the words are not.** A [`Catalog`] is built by the crate whose words
//! they are, out of `.ftl` files that crate holds and `include_str!`s for itself — so a message and
//! the code that says it are never in two crates, and this one never grows a dependency on anything
//! it is translating. What is shared is the part every surface would otherwise answer separately:
//! what a locale is, how a browser's `Accept-Language` becomes one of ours, and what happens when a
//! key is missing.
//!
//! **A missing key renders the key**, in markers, rather than an empty string — see [`Catalog::msg`].
//! A blank line is a fault nobody can report; `⟦songs-range⟧` is a fault anybody can read out over
//! the phone. Tests are what stop it reaching a screen at all: see [`Catalog::missing_from`] and
//! [`check_catalogs`].
//!
//! Fluent, rather than a table of format strings, because two of the things Portuguese needs are
//! exactly the two a `&'static str` per key cannot express — choosing a plural by the number beside
//! it, and agreeing an article with the noun it introduces. Both are data in a `.ftl` file here and
//! a branch at the call site otherwise.

#[cfg(feature = "askama")]
pub mod filters;

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt;
use std::sync::OnceLock;

// **The concurrent bundle, not the default one.** They differ only in their memoizer, and the
// default's is a `RefCell` — so `FluentBundle<FluentResource>` is not `Sync`, and a `Catalog` built
// once and shared by every request on a multi-threaded runtime would not compile. That is exactly
// how every caller here uses one. `every_catalog_crosses_a_thread` is the test that says so.
/// A value passed to a message: a number (which a plural chooses by) or a string.
pub use fluent_bundle::FluentValue;
use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource};
use fluent_syntax::ast::Entry;
use unic_langid::LanguageIdentifier;

/// A language a surface can speak.
///
/// Deliberately a small closed set rather than "any tag Fluent will parse". Every value here has a
/// catalog behind it in every crate that has catalogs at all, which is what makes
/// [`Catalog::missing_from`] able to say a build is complete — and what stops a settings file
/// naming `de` and getting a screen half in German.
///
/// **`Locale`, never `Language`.** `language` means the language a *song* is sung in, so the
/// interface speaks a locale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Locale {
    /// US English, and the language every message is written in first.
    English,
    /// Brazilian Portuguese.
    BrazilianPortuguese,
}

impl Locale {
    /// Every locale, in the order a picker shows them.
    ///
    /// English first because it is the source language and the fallback, not because of where it
    /// sorts.
    pub const ALL: &'static [Locale] = &[Locale::English, Locale::BrazilianPortuguese];

    /// The BCP 47 tag — `en`, `pt-BR`.
    ///
    /// This is what `settings.json` stores, what a cookie carries and what `<html lang>` says.
    #[must_use]
    pub fn tag(self) -> &'static str {
        match self {
            Locale::English => "en",
            Locale::BrazilianPortuguese => "pt-BR",
        }
    }

    /// What this language calls itself.
    ///
    /// **Its own name, not its English one.** A picker offering `Portuguese (Brazil)` is naming the
    /// language to somebody who by definition cannot read the label; `Português (Brasil)` is legible
    /// to exactly the person who would choose it. This is the one string deliberately not in the
    /// reader's language, and it is why it lives in code rather than in a catalog — putting it in
    /// one would translate it, which is the mistake.
    #[must_use]
    pub fn endonym(self) -> &'static str {
        match self {
            Locale::English => "English",
            Locale::BrazilianPortuguese => "Português (Brasil)",
        }
    }

    /// Reads a tag back, or `None` for anything that is not one of ours.
    ///
    /// Case-insensitive, because a cookie and a settings file are both hand-editable and `pt-br` is
    /// the same request as `pt-BR`.
    #[must_use]
    pub fn parse(value: &str) -> Option<Locale> {
        Locale::ALL
            .iter()
            .copied()
            .find(|locale| locale.tag().eq_ignore_ascii_case(value))
    }

    /// The nearest locale to a tag, falling back to the language alone.
    ///
    /// `pt-PT` and `pt` both reach [`Locale::BrazilianPortuguese`], because a Portuguese speaker is
    /// far better served by Brazilian Portuguese than by English. `en-GB` reaches
    /// [`Locale::English`] for the same reason. What this does *not* do is reach across languages:
    /// `de` gets `None` and the caller falls back.
    #[must_use]
    pub fn best_match(tag: &str) -> Option<Locale> {
        if let Some(exact) = Locale::parse(tag) {
            return Some(exact);
        }
        let wanted = tag.split(['-', '_']).next()?;
        Locale::ALL
            .iter()
            .copied()
            .find(|locale| locale.tag().split('-').next() == Some(wanted))
    }

    /// The language identifier Fluent wants.
    #[must_use]
    pub fn langid(self) -> LanguageIdentifier {
        self.tag()
            .parse()
            .expect("every tag here is a valid BCP 47")
    }

    /// Whether Fluent picks a plural's `[one]` for zero in this language.
    ///
    /// CLDR's rule for Portuguese is `one: i = 0..1`, so `0` lands on `[one]` and reads as "0
    /// música" or "Uma música" for none. English takes zero as `other`. [`check_catalogs`] asks a
    /// catalog in such a language for a `[0]` beside every `[one]`.
    #[must_use]
    pub fn reads_zero_as_one(self) -> bool {
        matches!(self, Locale::BrazilianPortuguese)
    }

    /// The character between a number's whole part and its fraction: `.` in English, `,` in
    /// Portuguese.
    ///
    /// A [`Catalog`] writes every number passed to a message with it, so `{ $size } MB` reads `1.5 MB`
    /// in English and `1,5 MB` in Portuguese. No thousands separator: the numbers these surfaces
    /// show are small, and a grouped `1.024` would read as a decimal to the other language.
    #[must_use]
    pub fn decimal_separator(self) -> char {
        match self {
            Locale::English => '.',
            Locale::BrazilianPortuguese => ',',
        }
    }
}

impl Default for Locale {
    /// English, which is the language every message is written in before it is translated.
    fn default() -> Self {
        Locale::English
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.tag())
    }
}

/// Picks a locale from an `Accept-Language` header.
///
/// Quality values are honored, and an unparseable one is treated as `q=1` rather than as a reason to
/// discard the entry — a header this code cannot read is still a person asking for something.
/// `*` is ignored: it means "anything", and the caller's default already is the anything.
///
/// Returns `None` when nothing in the header is a language we have, which is the caller's cue to use
/// its own default rather than this function's idea of one.
///
/// ```
/// # use sm_locale::{Locale, negotiate};
/// assert_eq!(negotiate("pt-BR,pt;q=0.9,en;q=0.8"), Some(Locale::BrazilianPortuguese));
/// assert_eq!(negotiate("de,en;q=0.5"), Some(Locale::English));
/// assert_eq!(negotiate("de"), None);
/// ```
#[must_use]
pub fn negotiate(header: &str) -> Option<Locale> {
    let mut best: Option<(f32, Locale)> = None;
    for entry in header.split(',') {
        let mut parts = entry.split(';');
        let tag = parts.next().unwrap_or_default().trim();
        if tag.is_empty() || tag == "*" {
            continue;
        }
        let quality = parts
            .find_map(|part| {
                part.trim()
                    .strip_prefix("q=")
                    .map(str::trim)
                    .map(str::to_owned)
            })
            .and_then(|q| q.parse::<f32>().ok())
            .unwrap_or(1.0);
        let Some(locale) = Locale::best_match(tag) else {
            continue;
        };
        // Strictly greater, so the first entry at a given quality wins — a header is written in
        // preference order and two entries at `q=1` are not a tie the parser gets to break.
        if best.is_none_or(|(best_q, _)| quality > best_q) {
            best = Some((quality, locale));
        }
    }
    best.map(|(_, locale)| locale)
}

/// How long a chosen language is remembered on a device.
///
/// A year. What somebody prefers to read in does not go stale, and a shorter life would mean a
/// phone that was put down for a season coming back in whatever language its browser was installed
/// with.
pub const COOKIE_MAX_AGE: u32 = 60 * 60 * 24 * 365;

/// The `Set-Cookie` value that remembers a chosen language on this device under `cookie`.
///
/// Each application passes its own cookie name so that surfaces sharing an origin use the same
/// spelling and attributes: `Path=/`, `Max-Age`, `HttpOnly`, and `SameSite=Lax`.
///
/// `HttpOnly`, because nothing on any page has a reason to read this in script. `SameSite=Lax`
/// rather than `Strict`, so that following a link into a page arrives in the right language.
/// **No `Secure`**: these pages are served over plain HTTP on a home LAN or loopback, and marking
/// it would mean a browser silently discarding every one.
///
/// No escaping, and none is owed: a tag is [`Locale::tag`]'s own `&'static str` — letters and one
/// hyphen — rather than anything a reader typed.
///
/// ```
/// # use sm_locale::{Locale, set_cookie};
/// assert_eq!(
///     set_cookie("app_locale", Locale::BrazilianPortuguese),
///     "app_locale=pt-BR; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax"
/// );
/// ```
#[must_use]
pub fn set_cookie(cookie: &str, locale: Locale) -> String {
    format!(
        "{cookie}={}; Path=/; Max-Age={COOKIE_MAX_AGE}; HttpOnly; SameSite=Lax",
        locale.tag()
    )
}

/// What language to draw a page in, given what a request said.
///
/// **The cookie wins over the header.** The cookie is a choice somebody made on this device; the
/// header is what their browser happened to be installed with. Neither is an error when it names a
/// language this build does not have — a cookie is something anybody can edit — so both fall through
/// to English, which is what every message is written in first.
///
/// ```
/// # use sm_locale::{Locale, choose};
/// assert_eq!(choose(Some("pt-BR"), Some("en")), Locale::BrazilianPortuguese);
/// assert_eq!(choose(None, Some("pt-PT,pt;q=0.9")), Locale::BrazilianPortuguese);
/// assert_eq!(choose(Some("nonsense"), Some("pt-BR")), Locale::BrazilianPortuguese);
/// assert_eq!(choose(None, None), Locale::English);
/// ```
#[must_use]
pub fn choose(cookie: Option<&str>, accept_language: Option<&str>) -> Locale {
    if let Some(chosen) = cookie.and_then(Locale::parse) {
        return chosen;
    }
    accept_language.and_then(negotiate).unwrap_or_default()
}

/// One locale's messages, ready to look up.
///
/// Built by the crate that owns the words. The usual shape is a `&'static` per locale, resolved once
/// and handed to whatever renders:
///
/// ```
/// # use sm_locale::{Catalog, Locale};
/// let catalog = Catalog::new(Locale::English, "greeting = Hello\n").expect("the catalog parses");
/// assert_eq!(catalog.msg("greeting"), "Hello");
/// assert_eq!(catalog.msg("nope"), "⟦nope⟧");
/// ```
pub struct Catalog {
    locale: Locale,
    bundle: FluentBundle<FluentResource>,
    /// Every key, collected while the resource was still readable.
    ///
    /// `FluentBundle` can answer `has_message` for a key you already have but cannot list what it
    /// holds, and the resource is moved into it by `add_resource`. So the keys are taken on the way
    /// past — which is the only chance — and kept for [`Catalog::missing_from`], the test that stops
    /// an untranslated key reaching a screen.
    keys: BTreeSet<String>,
    /// The messages with a plural that has `[one]` and no `[0]`, read off the resource the way the
    /// keys are. A fault only in a language that [reads zero as one](Locale::reads_zero_as_one).
    one_without_zero: BTreeSet<String>,
}

/// Checks that every locale's catalog parses to exactly the keys the English one holds.
///
/// **This is the test every crate with catalogs owes**, and each one calls this rather than writing
/// its own. Fluent resolves a key at run time, so no compiler catches a missing one. A key only
/// English has reaches a screen as `⟦key⟧`. A key only a translation has is a leftover that nothing
/// looks up.
///
/// English is the reference, because a key is added there first. A translation falling behind is
/// the ordinary fault, and this names it.
///
/// # Errors
///
/// One line for each locale that disagrees, naming the keys it lacks, the keys only it has, and
/// any `[one]` plural missing a `[0]` in a language where zero reads as one.
pub fn check_catalogs(messages: impl Fn(Locale) -> &'static Catalog) -> Result<(), String> {
    let english = messages(Locale::English);
    let mut faults = Vec::new();
    for locale in Locale::ALL {
        let catalog = messages(*locale);
        if catalog.keys().is_empty() {
            faults.push(format!("{locale} parsed to nothing at all"));
            continue;
        }
        let missing = catalog.missing_from(english);
        let extra = english.missing_from(catalog);
        if !missing.is_empty() || !extra.is_empty() {
            faults.push(format!(
                "{locale} lacks {missing:?} and has {extra:?}, which English does not"
            ));
        }
        if catalog.locale().reads_zero_as_one() && !catalog.one_without_zero.is_empty() {
            faults.push(format!(
                "{locale} says zero with [one] in {:?}: add a [0] beside it",
                catalog.one_without_zero
            ));
        }
    }
    if faults.is_empty() {
        Ok(())
    } else {
        Err(faults.join("\n"))
    }
}

/// One crate's catalogs, one per locale, parsed on first use and kept for the life of the process.
///
/// **This is the loader every crate with catalogs uses**, beside [`check_catalogs`]. The sources are
/// compiled in, so a parse error is a build fault rather than anything a caller can cause. It panics
/// naming the crate, and that crate's `check_catalogs` test turns the panic into a failed build.
///
/// ```
/// # use sm_locale::{Catalogs, Locale};
/// static WORDS: Catalogs = Catalogs::new(
///     "example",
///     &[
///         (Locale::English, "greeting = Hello\n"),
///         (Locale::BrazilianPortuguese, "greeting = Olá\n"),
///     ],
/// );
/// assert_eq!(WORDS.get(Locale::BrazilianPortuguese).msg("greeting"), "Olá");
/// ```
pub struct Catalogs {
    owner: &'static str,
    sources: &'static [(Locale, &'static str)],
    parsed: OnceLock<Vec<(Locale, Catalog)>>,
}

impl Catalogs {
    /// The catalogs `owner` compiles in, one source per locale. Nothing is parsed until the first
    /// [`Catalogs::get`].
    #[must_use]
    pub const fn new(owner: &'static str, sources: &'static [(Locale, &'static str)]) -> Self {
        Self {
            owner,
            sources,
            parsed: OnceLock::new(),
        }
    }

    /// The catalog for one locale.
    ///
    /// # Panics
    ///
    /// When a compiled-in source does not parse, or names no source for `locale`. Both are build
    /// faults that the owning crate's `check_catalogs` test catches.
    pub fn get(&self, locale: Locale) -> &Catalog {
        let parsed = self.parsed.get_or_init(|| {
            self.sources
                .iter()
                .map(|(locale, source)| {
                    let catalog = Catalog::new(*locale, source).unwrap_or_else(|errors| {
                        panic!("{locale} {} catalog: {}", self.owner, errors.join("; "))
                    });
                    (*locale, catalog)
                })
                .collect()
        });
        parsed
            .iter()
            .find(|(candidate, _)| *candidate == locale)
            .map(|(_, catalog)| catalog)
            .unwrap_or_else(|| panic!("{} has no {locale} catalog", self.owner))
    }
}

impl Catalog {
    /// Parses a `.ftl` source into a catalog.
    ///
    /// **Isolating marks are off.** Fluent wraps interpolated values in U+2068/U+2069 by default, to
    /// keep a right-to-left name from rearranging the sentence around it. Those marks are not
    /// characters SDL3_ttf, a `<title>`, or a cp1252 encoder have any answer for; they would arrive
    /// as blank boxes in exactly the places a song title goes.
    ///
    /// # Errors
    ///
    /// Returns every parse error Fluent reported, as sentences. A catalog is compiled into the
    /// binary, so this failing is a build fault rather than anything a user can cause — the tests in
    /// each owning crate are what turn it into one.
    pub fn new(locale: Locale, source: &str) -> Result<Catalog, Vec<String>> {
        let resource = FluentResource::try_new(source.to_owned())
            .map_err(|(_, errors)| errors.iter().map(ToString::to_string).collect::<Vec<_>>())?;
        let keys = resource
            .entries()
            // Messages only. A `Term` (`-brand = …`) is a building block referenced from inside
            // another message and is never looked up by name, so counting one as a key would make
            // every parity test demand a translation for something nothing can ask for.
            .filter_map(|entry| match entry {
                Entry::Message(message) => Some(message.id.name.to_owned()),
                _ => None,
            })
            .collect();
        let one_without_zero = resource
            .entries()
            .filter_map(|entry| match entry {
                Entry::Message(message)
                    if message
                        .value
                        .iter()
                        .chain(message.attributes.iter().map(|attribute| &attribute.value))
                        .any(plural::has_one_without_zero) =>
                {
                    Some(message.id.name.to_owned())
                }
                _ => None,
            })
            .collect();
        let mut bundle = FluentBundle::new_concurrent(vec![locale.langid()]);
        bundle.set_use_isolating(false);
        if locale.decimal_separator() == ',' {
            bundle.set_formatter(Some(decimal_comma));
        }
        bundle
            .add_resource(resource)
            .map_err(|errors| errors.iter().map(ToString::to_string).collect::<Vec<_>>())?;
        Ok(Catalog {
            locale,
            bundle,
            keys,
            one_without_zero,
        })
    }

    /// Which locale this speaks.
    #[must_use]
    pub fn locale(&self) -> Locale {
        self.locale
    }

    /// A message with no arguments.
    ///
    /// A key that is not here renders as `⟦the-key⟧` rather than as nothing. See the module header:
    /// the point is that the failure is legible from across a room and quotable over a telephone,
    /// where a blank line is neither.
    #[must_use]
    pub fn msg(&self, key: &str) -> Cow<'_, str> {
        self.format(key, None)
    }

    /// A message with arguments, for a plural or an interpolation.
    ///
    /// ```
    /// # use sm_locale::{Catalog, Locale};
    /// let source = "songs = { $count ->\n    [one] { $count } song\n   *[other] { $count } songs\n }\n";
    /// let catalog = Catalog::new(Locale::English, source).expect("the catalog parses");
    /// assert_eq!(catalog.msg_with("songs", &[("count", 1.into())]), "1 song");
    /// assert_eq!(catalog.msg_with("songs", &[("count", 155.into())]), "155 songs");
    /// ```
    #[must_use]
    pub fn msg_with<'a>(&self, key: &str, args: &[(&'a str, FluentValue<'a>)]) -> Cow<'_, str> {
        let mut fluent_args = FluentArgs::new();
        for (name, value) in args {
            fluent_args.set(*name, value.clone());
        }
        self.format(key, Some(&fluent_args))
    }

    /// Every key this catalog defines.
    ///
    /// The raw material for the parity tests each owning crate writes.
    #[must_use]
    pub fn keys(&self) -> &BTreeSet<String> {
        &self.keys
    }

    /// The keys `other` has that this one does not.
    ///
    /// [`check_catalogs`] asserts this is empty in both directions against the English catalog.
    #[must_use]
    pub fn missing_from(&self, other: &Catalog) -> BTreeSet<String> {
        other.keys.difference(&self.keys).cloned().collect()
    }

    /// The lookup both `msg` methods funnel through.
    fn format(&self, key: &str, args: Option<&FluentArgs<'_>>) -> Cow<'_, str> {
        let Some(message) = self.bundle.get_message(key) else {
            return Cow::Owned(format!("⟦{key}⟧"));
        };
        let Some(pattern) = message.value() else {
            return Cow::Owned(format!("⟦{key}⟧"));
        };
        let mut errors = Vec::new();
        let rendered = self.bundle.format_pattern(pattern, args, &mut errors);
        // A resolution error still yields a best-effort string — a missing argument comes back as
        // `{$count}` rather than as nothing — so the rendering is kept and the fault is left to the
        // tests, which see it as an unresolvable reference rather than as a wrong sentence at 3am.
        rendered
    }
}

impl fmt::Debug for Catalog {
    /// `FluentBundle` is not `Debug`, and a catalog's interesting fact is which locale it is anyway.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Catalog")
            .field("locale", &self.locale)
            .field("keys", &self.keys().len())
            .finish()
    }
}

/// Writes a number with a decimal comma, for a locale whose
/// [`decimal_separator`](Locale::decimal_separator) is one.
///
/// Fluent's own number formatting writes a point whatever the locale, and calls this for every
/// number it renders; `None` would leave its rendering as it is. Only numbers are touched, so a
/// string argument such as a file name keeps its points.
fn decimal_comma<M>(value: &FluentValue<'_>, _memoizer: &M) -> Option<String> {
    let FluentValue::Number(number) = value else {
        return None;
    };
    Some(number.as_string().replace('.', ","))
}

/// Finding a plural that says zero with its `[one]`, for [`check_catalogs`].
mod plural {
    use fluent_syntax::ast::{Expression, InlineExpression, Pattern, PatternElement, VariantKey};

    /// Whether `pattern` holds a select, at any depth, with an `[one]` variant and no `[0]`.
    pub(super) fn has_one_without_zero(pattern: &Pattern<&str>) -> bool {
        pattern.elements.iter().any(|element| match element {
            PatternElement::Placeable { expression } => expression_has(expression),
            PatternElement::TextElement { .. } => false,
        })
    }

    fn expression_has(expression: &Expression<&str>) -> bool {
        match expression {
            Expression::Select { selector, variants } => {
                let named = |wanted: &str| {
                    variants.iter().any(|variant| match &variant.key {
                        VariantKey::Identifier { name } => *name == wanted,
                        VariantKey::NumberLiteral { value } => *value == wanted,
                    })
                };
                (named("one") && !named("0"))
                    || inline_has(selector)
                    || variants
                        .iter()
                        .any(|variant| has_one_without_zero(&variant.value))
            }
            Expression::Inline(inline) => inline_has(inline),
        }
    }

    fn inline_has(inline: &InlineExpression<&str>) -> bool {
        match inline {
            InlineExpression::Placeable { expression } => expression_has(expression),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plural with `[one]` and no `[0]` is a fault in Portuguese, which takes zero as `one`, and
    /// not in English, which takes it as `other`.
    #[test]
    fn a_plural_that_says_zero_with_one_is_named_where_zero_is_one() {
        fn leaked(locale: Locale, source: &str) -> &'static Catalog {
            Box::leak(Box::new(Catalog::new(locale, source).expect("parses")))
        }
        let source = "songs = { $count ->\n    [one] { $count } song\n   *[other] { $count } songs\n }\n\
             nested = Left { $n ->\n    [0] none\n   *[other] { $m ->\n        [one] one\n       *[other] many\n    }\n }\n";
        let english = leaked(Locale::English, source);
        let portuguese = leaked(Locale::BrazilianPortuguese, source);
        let fault = check_catalogs(|locale| {
            if locale == Locale::English {
                english
            } else {
                portuguese
            }
        })
        .expect_err("a [one] without a [0] says zero wrongly in Portuguese");
        assert!(fault.contains("\"songs\""), "{fault}");
        assert!(fault.contains("\"nested\""), "{fault}");
        assert!(
            check_catalogs(|_| english).is_ok(),
            "English takes zero as other"
        );

        let fixed = "songs = { $count ->\n    [0] { $count } songs\n    [one] { $count } song\n   *[other] { $count } songs\n }\n\
             nested = Left\n";
        let english = leaked(Locale::English, fixed);
        let portuguese = leaked(Locale::BrazilianPortuguese, fixed);
        assert!(
            check_catalogs(|locale| {
                if locale == Locale::English {
                    english
                } else {
                    portuguese
                }
            })
            .is_ok()
        );
    }

    /// The parity check names a locale that lacks a key and a key only a translation has.
    #[test]
    fn a_catalog_out_of_step_with_english_is_named() {
        fn leaked(locale: Locale, source: &str) -> &'static Catalog {
            Box::leak(Box::new(Catalog::new(locale, source).expect("parses")))
        }
        let english = leaked(Locale::English, "kept = Kept\nadded = Added\n");
        let behind = leaked(
            Locale::BrazilianPortuguese,
            "kept = Mantido\nleftover = Sobra\n",
        );
        let fault = check_catalogs(|locale| {
            if locale == Locale::English {
                english
            } else {
                behind
            }
        })
        .expect_err("a translation out of step is a fault");
        assert!(fault.contains("\"added\""), "{fault}");
        assert!(fault.contains("\"leftover\""), "{fault}");
        assert!(check_catalogs(|_| english).is_ok());
    }

    #[test]
    fn a_tag_reads_back_as_the_locale_that_wrote_it() {
        for locale in Locale::ALL {
            assert_eq!(Locale::parse(locale.tag()), Some(*locale), "{locale}");
        }
    }

    #[test]
    fn a_hand_edited_tag_is_read_case_insensitively() {
        // A cookie and a settings file are both things somebody types.
        assert_eq!(Locale::parse("PT-br"), Some(Locale::BrazilianPortuguese));
    }

    #[test]
    fn a_region_we_do_not_have_falls_back_to_the_language() {
        // European Portuguese is served far better by Brazilian Portuguese than by English.
        assert_eq!(
            Locale::best_match("pt-PT"),
            Some(Locale::BrazilianPortuguese)
        );
        assert_eq!(Locale::best_match("en-GB"), Some(Locale::English));
    }

    #[test]
    fn a_language_we_do_not_have_matches_nothing() {
        // Rather than reaching for whichever locale happens to sort first.
        assert_eq!(Locale::best_match("de"), None);
        assert_eq!(Locale::best_match("ja-JP"), None);
    }

    #[test]
    fn negotiation_honors_quality_rather_than_order() {
        assert_eq!(
            negotiate("en;q=0.5,pt-BR;q=0.9"),
            Some(Locale::BrazilianPortuguese)
        );
    }

    #[test]
    fn the_first_entry_wins_a_tie_because_a_header_is_written_in_preference_order() {
        assert_eq!(negotiate("pt-BR,en"), Some(Locale::BrazilianPortuguese));
        assert_eq!(negotiate("en,pt-BR"), Some(Locale::English));
    }

    #[test]
    fn a_header_naming_nothing_we_have_declines_rather_than_guessing() {
        // `None` is the caller's cue to use its own default, which is not the same as this function
        // having an opinion about which locale a German speaker wants.
        assert_eq!(negotiate("de,fr;q=0.8"), None);
        assert_eq!(negotiate(""), None);
    }

    #[test]
    fn a_wildcard_is_not_a_choice() {
        // `*` means "anything", and the caller's default already is the anything.
        assert_eq!(negotiate("*"), None);
        assert_eq!(negotiate("*,pt;q=0.1"), Some(Locale::BrazilianPortuguese));
    }

    #[test]
    fn an_unreadable_quality_is_still_somebody_asking() {
        assert_eq!(
            negotiate("pt-BR;q=banana"),
            Some(Locale::BrazilianPortuguese)
        );
    }

    #[test]
    fn a_missing_key_renders_the_key_rather_than_nothing() {
        let catalog = Catalog::new(Locale::English, "greeting = Hello\n").expect("it parses");
        // Legible from across a room and quotable over a telephone; a blank line is neither.
        assert_eq!(catalog.msg("absent"), "⟦absent⟧");
    }

    #[test]
    fn a_plural_is_chosen_by_the_number_beside_it() {
        let source =
            "songs = { $count ->\n    [one] { $count } song\n   *[other] { $count } songs\n }\n";
        let catalog = Catalog::new(Locale::English, source).expect("it parses");
        assert_eq!(catalog.msg_with("songs", &[("count", 1.into())]), "1 song");
        assert_eq!(catalog.msg_with("songs", &[("count", 0.into())]), "0 songs");
        assert_eq!(
            catalog.msg_with("songs", &[("count", 155.into())]),
            "155 songs"
        );
    }

    #[test]
    fn portuguese_chooses_its_own_plural_rule_rather_than_englishs() {
        let source = "songs = { $count ->\n    [0] { $count } músicas\n    [one] { $count } música\n   *[other] { $count } músicas\n }\n";
        let catalog = Catalog::new(Locale::BrazilianPortuguese, source).expect("it parses");
        assert_eq!(
            catalog.msg_with("songs", &[("count", 0.into())]),
            "0 músicas"
        );
        assert_eq!(
            catalog.msg_with("songs", &[("count", 1.into())]),
            "1 música"
        );
        assert_eq!(
            catalog.msg_with("songs", &[("count", 155.into())]),
            "155 músicas"
        );
    }

    #[test]
    fn an_interpolated_value_carries_no_isolating_marks() {
        // U+2068/U+2069 have no glyph in the bundled font and no answer in a cp1252 encoder, so a
        // song title wrapped in them would draw two blank boxes on a screen.
        let catalog =
            Catalog::new(Locale::English, "next = next: { $title }\n").expect("it parses");
        let rendered = catalog.msg_with("next", &[("title", "Tempo Perdido".into())]);
        assert_eq!(rendered, "next: Tempo Perdido");
        assert!(
            !rendered.contains('\u{2068}') && !rendered.contains('\u{2069}'),
            "{rendered:?} carries an isolating mark"
        );
    }

    #[test]
    fn missing_from_names_what_a_translation_has_not_caught_up_with() {
        let english =
            Catalog::new(Locale::English, "one = One\ntwo = Two\n").expect("english parses");
        let portuguese =
            Catalog::new(Locale::BrazilianPortuguese, "one = Um\n").expect("portuguese parses");
        assert_eq!(
            portuguese.missing_from(&english),
            BTreeSet::from(["two".to_owned()])
        );
        assert!(english.missing_from(&portuguese).is_empty());
    }

    #[test]
    fn every_locale_names_itself_in_its_own_language() {
        // The one string deliberately not in the reader's language: a picker offering `Portuguese`
        // is naming the language to somebody who by definition cannot read the label.
        assert_eq!(Locale::BrazilianPortuguese.endonym(), "Português (Brasil)");
        for locale in Locale::ALL {
            assert!(!locale.endonym().is_empty(), "{locale}");
        }
    }

    #[test]
    fn english_is_the_default_because_it_is_what_every_message_is_written_in() {
        assert_eq!(Locale::default(), Locale::English);
    }

    #[test]
    fn numbers_use_the_locales_decimal_separator() {
        let source = "size = { $size } MB, { $name }\nbars = { $count ->\n    [0] none\n    [one] { $count } bar\n   *[other] { $count } bars\n }\n";
        let args = |size: f64| -> [(&str, FluentValue<'_>); 2] {
            [("size", size.into()), ("name", "kit.v2.sf2".into())]
        };
        let english = Catalog::new(Locale::English, source).expect("the catalog parses");
        assert_eq!(english.msg_with("size", &args(1.5)), "1.5 MB, kit.v2.sf2");
        let portuguese =
            Catalog::new(Locale::BrazilianPortuguese, source).expect("the catalog parses");
        assert_eq!(
            portuguese.msg_with("size", &args(1.5)),
            "1,5 MB, kit.v2.sf2"
        );
        // A whole number has no separator, and still chooses its plural by its value.
        assert_eq!(
            portuguese.msg_with("bars", &[("count", 12.into())]),
            "12 bars"
        );
        assert_eq!(
            Locale::ALL
                .iter()
                .map(|locale| locale.decimal_separator())
                .collect::<String>(),
            ".,"
        );
    }

    #[test]
    fn every_catalog_crosses_a_thread() {
        // A catalog is built once and shared by every request on a multi-threaded runtime, so this
        // is the shape every caller needs. It is a compile-time assertion written as a test because
        // the failure it guards against — reaching for the default `FluentBundle`, whose memoizer is
        // a `RefCell` — is a one-word edit that looks harmless.
        fn shared<T: Send + Sync>() {}
        shared::<Catalog>();
        shared::<Locale>();
    }
}
