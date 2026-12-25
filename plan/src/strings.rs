//! Localized texts (LLP 1060): the tables `t(...)` reads, the chain that
//! picks a table for the viewer, and the one placeholder grammar the
//! compiler checks and the runner fills.

use crate::{LocalesRow, Plan, PlanError, TypeKind};

/// Validate the admitted MF2 subset before a table is baked: a simple
/// message, or a complex one whose `.input` declarations annotate each
/// selector `:number` or `:string`, then a quoted pattern or a `.match`.
/// `{name}` is the Contract shorthand for MF2's `{$name}`.
pub fn validate_message(text: &str) -> Result<(), String> {
    parse(text).map(|_| ())
}

/// Variable names a validated message reads, its selectors' and its
/// placeholders', in order and with repeats.
pub fn placeholders(text: &str) -> Vec<&str> {
    let Ok(message) = parse(text) else {
        return Vec::new();
    };
    let mut names: Vec<&str> = message.selectors.iter().map(|(name, _)| *name).collect();
    for variant in &message.variants {
        names.extend(variant.pattern.iter().filter_map(|piece| match piece {
            Piece::Name { name, .. } => Some(*name),
            Piece::Text(_) => None,
        }));
    }
    names
}

/// How a `.match` selector compares its variable with a variant's keys:
/// `:number` by a number literal's value, then by the plural category of
/// the table's locale; `:string` by the text itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selector {
    /// `:number`: an exact number literal, then the plural category.
    Number,
    /// `:string`: equal text.
    String,
}

/// A validated message's selectors, in `.match` order.
pub fn selectors(text: &str) -> Vec<(&str, Selector)> {
    parse(text).map(|m| m.selectors).unwrap_or_default()
}

/// The CLDR plural categories, in the order of the letters a table's
/// plural data is spelled with (`zotfmx`).
pub const CATEGORIES: [(&str, u8); 6] = [
    ("zero", b'z'),
    ("one", b'o'),
    ("two", b't'),
    ("few", b'f'),
    ("many", b'm'),
    ("other", b'x'),
];

/// The length of a table's plural data: the category letters of 0–199,
/// then that of a nonzero multiple of a million. Another integer of 200 or
/// more takes the letter of 100 plus its last two digits.
pub const PLURALS_LEN: usize = 201;

/// The plural category of the number `value` prints, by a table's plural
/// data (`contract/lower/cldr/plurals.mjs`). A number with a fraction, past
/// 2^53 or not finite is `other`, as is every number with no data.
pub fn plural_category(value: &str, plurals: &str) -> &'static str {
    let Ok(n) = value.parse::<f64>() else {
        return "other";
    };
    let n = n.abs();
    if plurals.len() != PLURALS_LEN || n.fract() != 0.0 || n >= 9_007_199_254_740_992.0 {
        return "other";
    }
    let n = n as u64;
    let at = if n < 200 {
        n as usize
    } else if n % 1_000_000 == 0 {
        200
    } else {
        100 + (n % 100) as usize
    };
    let letter = plurals.as_bytes()[at];
    CATEGORIES
        .iter()
        .find(|(_, l)| *l == letter)
        .map_or("other", |(name, _)| name)
}

/// Whether `plurals` is empty or a table's plural data.
pub fn valid_plurals(plurals: &str) -> bool {
    plurals.is_empty()
        || (plurals.len() == PLURALS_LEN
            && plurals
                .bytes()
                .all(|b| CATEGORIES.iter().any(|(_, l)| *l == b)))
}

/// Fill a validated message, refusing malformed syntax and an expansion longer
/// than `limit` bytes before allocating it. A `.match` takes its best variant
/// (MF2's: each selector's exact key, then its plural category, then `*`, the
/// first selector deciding first); `plurals` is the table's plural data.
/// Unfilled variables keep their spelling.
pub fn fill<'v>(
    text: &str,
    value: impl Fn(&str) -> Option<&'v str>,
    plurals: &str,
    limit: usize,
) -> Option<String> {
    let message = parse(text).ok()?;
    let pattern = &message.choose(&value, plurals).pattern;
    let mut len = 0usize;
    let mut resolved = Vec::with_capacity(pattern.len());
    for piece in pattern {
        let text = match piece {
            Piece::Name { name, raw } => value(name).unwrap_or(raw),
            Piece::Text(text) => text,
        };
        len = len.checked_add(text.len()).filter(|len| *len <= limit)?;
        resolved.push(text);
    }
    let mut out = String::with_capacity(len);
    for text in resolved {
        out.push_str(text);
    }
    Some(out)
}

enum Piece<'a> {
    Text(&'a str),
    Name { name: &'a str, raw: &'a str },
}

struct Variant<'a> {
    /// One key per selector, `None` for `*`.
    keys: Vec<Option<std::borrow::Cow<'a, str>>>,
    pattern: Vec<Piece<'a>>,
}

struct Message<'a> {
    selectors: Vec<(&'a str, Selector)>,
    variants: Vec<Variant<'a>>,
}

impl<'a> Message<'a> {
    fn choose<'v>(&self, value: &impl Fn(&str) -> Option<&'v str>, plurals: &str) -> &Variant<'a> {
        let values: Vec<(Option<&str>, Selector)> = self
            .selectors
            .iter()
            .map(|(name, kind)| (value(name), *kind))
            .collect();
        let rank = |variant: &Variant<'_>| -> Option<Vec<u8>> {
            variant
                .keys
                .iter()
                .zip(&values)
                .map(|(key, (value, kind))| match (key, value) {
                    (None, _) => Some(2),
                    (Some(_), None) => None,
                    (Some(key), Some(value)) => match kind {
                        Selector::String => (key == value).then_some(0),
                        Selector::Number if number_literal(key) && same_number(key, value) => {
                            Some(0)
                        }
                        Selector::Number => (*key == plural_category(value, plurals)).then_some(1),
                    },
                })
                .collect()
        };
        let mut best: Option<(Vec<u8>, &Variant<'a>)> = None;
        for variant in &self.variants {
            if let Some(r) = rank(variant) {
                if best.as_ref().is_none_or(|(b, _)| r < *b) {
                    best = Some((r, variant));
                }
            }
        }
        // Validation keeps a variant of every `*`, which always ranks.
        best.map(|(_, v)| v).unwrap_or(&self.variants[0])
    }
}

/// MF2's number literal: `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][-+]?[0-9]+)?`.
fn number_literal(key: &str) -> bool {
    let b = key.strip_prefix('-').unwrap_or(key).as_bytes();
    let digits = |b: &[u8], at: usize| b[at..].iter().take_while(|c| c.is_ascii_digit()).count();
    let int = digits(b, 0);
    if int == 0 || (int > 1 && b[0] == b'0') {
        return false;
    }
    let mut at = int;
    if b.get(at) == Some(&b'.') {
        let frac = digits(b, at + 1);
        if frac == 0 {
            return false;
        }
        at += 1 + frac;
    }
    if matches!(b.get(at), Some(b'e' | b'E')) {
        at += 1;
        if matches!(b.get(at), Some(b'+' | b'-')) {
            at += 1;
        }
        let exp = digits(b, at);
        if exp == 0 {
            return false;
        }
        at += exp;
    }
    at == b.len()
}

fn same_number(key: &str, value: &str) -> bool {
    matches!((key.parse::<f64>(), value.parse::<f64>()), (Ok(a), Ok(b)) if a == b)
}

fn parse(text: &str) -> Result<Message<'_>, String> {
    let lead = text.trim_start();
    if !(lead.starts_with('.') || lead.starts_with("{{")) {
        let mut rest = text;
        let pattern = pattern(&mut rest, false)?;
        return Ok(Message {
            selectors: Vec::new(),
            variants: vec![Variant {
                keys: Vec::new(),
                pattern,
            }],
        });
    }
    let mut rest = lead;
    let mut inputs: Vec<(&str, Selector)> = Vec::new();
    loop {
        rest = rest.trim_start();
        if !rest.starts_with('.') {
            break;
        }
        let keyword_end = rest[1..]
            .find(|c: char| !c.is_ascii_alphabetic())
            .map_or(rest.len(), |at| at + 1);
        let keyword = &rest[..keyword_end];
        match keyword {
            ".input" => {
                rest = &rest[keyword_end..];
                let (name, kind) = input(&mut rest)?;
                if inputs.iter().any(|(n, _)| *n == name) {
                    return Err(format!("`${name}` is declared twice"));
                }
                inputs.push((name, kind));
            }
            ".match" => break,
            _ => {
                return Err(format!(
                    "MF2 `{keyword}` declarations are not implemented; declare a selector with `.input {{$name :number}}` or `{{$name :string}}`"
                ))
            }
        }
    }
    if rest.starts_with("{{") {
        rest = &rest[2..];
        let pattern = pattern(&mut rest, true)?;
        if !rest.trim().is_empty() {
            return Err("text after a message's quoted pattern".into());
        }
        return Ok(Message {
            selectors: Vec::new(),
            variants: vec![Variant {
                keys: Vec::new(),
                pattern,
            }],
        });
    }
    let Some(after) = rest.strip_prefix(".match") else {
        return Err("a complex message ends with a quoted pattern `{{…}}` or a `.match`".into());
    };
    rest = after;
    let mut selectors = Vec::new();
    loop {
        let trimmed = rest.trim_start();
        let Some(after) = trimmed.strip_prefix('$') else {
            break;
        };
        let end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(after.len());
        let name = &after[..end];
        if !valid_name(name) {
            return Err("a `.match` selector is a variable, `$name`".into());
        }
        let Some((_, kind)) = inputs.iter().find(|(n, _)| *n == name) else {
            return Err(format!(
                "`.match` selects on `${name}`, which no `.input {{${name} :number}}` or `{{${name} :string}}` declares"
            ));
        };
        selectors.push((name, *kind));
        rest = &after[end..];
    }
    if selectors.is_empty() {
        return Err("`.match` names at least one selector, `.match $count`".into());
    }
    let mut variants: Vec<Variant<'_>> = Vec::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let mut keys = Vec::new();
        while !rest.starts_with("{{") {
            if rest.is_empty() {
                return Err("a variant's keys are followed by its quoted pattern `{{…}}`".into());
            }
            keys.push(key(&mut rest)?);
            rest = rest.trim_start();
        }
        rest = &rest[2..];
        let pattern = pattern(&mut rest, true)?;
        if keys.len() != selectors.len() {
            return Err(format!(
                "a variant has {} keys for {} selectors",
                keys.len(),
                selectors.len()
            ));
        }
        if variants.iter().any(|v| v.keys == keys) {
            return Err("two variants have the same keys".into());
        }
        variants.push(Variant { keys, pattern });
    }
    if !variants.iter().any(|v| v.keys.iter().all(Option::is_none)) {
        return Err("a `.match` needs a variant whose keys are all `*`".into());
    }
    Ok(Message {
        selectors,
        variants,
    })
}

fn valid_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// ` {$name :number}` or ` {$name :string}`, after `.input`.
fn input<'a>(rest: &mut &'a str) -> Result<(&'a str, Selector), String> {
    const USAGE: &str =
        "an `.input` declares a selector, `.input {$count :number}` or `.input {$name :string}`";
    let s = rest.trim_start();
    let s = s.strip_prefix('{').ok_or(USAGE)?;
    let end = s.find('}').ok_or(USAGE)?;
    let mut words = s[..end].split_whitespace();
    let name = words
        .next()
        .and_then(|w| w.strip_prefix('$'))
        .filter(|n| valid_name(n))
        .ok_or(USAGE)?;
    let kind = match words.next() {
        Some(":number") => Selector::Number,
        Some(":string") => Selector::String,
        Some(function) if function.starts_with(':') => {
            return Err(format!(
                "MF2 function `{function}` is not implemented; a selector is `:number` or `:string`"
            ))
        }
        _ => return Err(USAGE.into()),
    };
    if words.next().is_some() {
        return Err("MF2 options and attributes are not implemented".into());
    }
    *rest = &s[end + 1..];
    Ok((name, kind))
}

/// One variant key: `*`, `|quoted|` or an unquoted literal.
fn key<'a>(rest: &mut &'a str) -> Result<Option<std::borrow::Cow<'a, str>>, String> {
    if let Some(after) = rest.strip_prefix('*') {
        *rest = after;
        return Ok(None);
    }
    if let Some(after) = rest.strip_prefix('|') {
        let mut out = String::new();
        let mut chars = after.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                '|' => {
                    *rest = &after[at + 1..];
                    return Ok(Some(std::borrow::Cow::Owned(out)));
                }
                '\\' => match chars.next() {
                    Some((_, c @ ('|' | '\\' | '{' | '}'))) => out.push(c),
                    _ => return Err("invalid MF2 escape in a quoted key".into()),
                },
                c => out.push(c),
            }
        }
        return Err("unclosed quoted key `|…|`".into());
    }
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+')))
        .unwrap_or(rest.len());
    if end == 0 {
        return Err("a variant key is `*`, a name or number, or `|quoted|`".into());
    }
    let key = &rest[..end];
    *rest = &rest[end..];
    Ok(Some(std::borrow::Cow::Borrowed(key)))
}

/// A pattern's pieces up to the end of `rest`, or, `quoted`, up to and
/// past its closing `}}`.
fn pattern<'a>(rest: &mut &'a str, quoted: bool) -> Result<Vec<Piece<'a>>, String> {
    let mut pieces = Vec::new();
    loop {
        if rest.is_empty() {
            if quoted {
                return Err("unclosed MF2 quoted pattern; close it with `}}`".into());
            }
            return Ok(pieces);
        }
        let end = rest.find(['{', '}', '\\', '\0']).unwrap_or(rest.len());
        if end > 0 {
            pieces.push(Piece::Text(&rest[..end]));
            *rest = &rest[end..];
            continue;
        }
        if rest.starts_with('\\') {
            if !matches!(rest.as_bytes().get(1), Some(b'{' | b'}' | b'\\' | b'|')) {
                return Err("invalid MF2 escape; escape only braces, bars and backslashes".into());
            }
            pieces.push(Piece::Text(&rest[1..2]));
            *rest = &rest[2..];
            continue;
        }
        if quoted && rest.starts_with("}}") {
            *rest = &rest[2..];
            return Ok(pieces);
        }
        if !rest.starts_with('{') {
            return Err("unescaped closing brace or NUL in MF2 text".into());
        }
        if rest.starts_with("{{") {
            return Err("a quoted pattern `{{…}}` begins a complex message; escape a brace in text as `\\{`".into());
        }
        let end = rest.find('}').ok_or("unclosed MF2 brace")?;
        let expression = rest[1..end].trim();
        if expression.starts_with(['#', '/']) {
            return Err("MF2 markup is not implemented".into());
        }
        if let Some(at) = expression.find(':') {
            let function = expression[at..].split_whitespace().next().unwrap();
            return Err(format!("MF2 function `{function}` is not implemented"));
        }
        if expression.contains(',') {
            return Err(
                "ICU plural/select syntax is not implemented; select with MF2's `.match`".into(),
            );
        }
        if expression.contains('@') {
            return Err("MF2 attributes are not implemented".into());
        }
        let name = expression.strip_prefix('$').unwrap_or(expression);
        if !valid_name(name) {
            return Err(
                "MF2 literal or expression is not implemented; use {$name} or {name}".into(),
            );
        }
        pieces.push(Piece::Name {
            name,
            raw: &rest[..=end],
        });
        *rest = &rest[end + 1..];
    }
}

/// The hour cycle a locale's Unicode extension forces (`hc-h23` in
/// `ca-gregory-hc-h23`): `h12` or `h23`, the two the format data carries;
/// `h11` and `h24` force none.
pub fn hour_cycle(extension: &str) -> Option<&str> {
    let mut subtags = extension.split('-');
    while let Some(key) = subtags.next() {
        if key.eq_ignore_ascii_case("hc") {
            return match subtags.next()? {
                c if c.eq_ignore_ascii_case("h12") => Some("h12"),
                c if c.eq_ignore_ascii_case("h23") => Some("h23"),
                _ => None,
            };
        }
    }
    None
}

/// The hour cycle `tag`'s Unicode extension forces (`en-US-u-hc-h23`).
fn tag_hour_cycle(tag: &str) -> Option<&str> {
    hour_cycle(tag.find("-u-").map_or("", |at| &tag[at + 3..]))
}

/// The format locale (LLP 1054.000.003 D6): the resolved table's whole
/// name, then, apart by a space no tag holds, the hour cycle the viewer's
/// regional format forces (`exactTime()`'s `formatLocale`,
/// `en-US-u-hc-h23`), unless the table's own name forces one: `de h23`,
/// `de-u-ca-gregory`.
pub fn format_tag(table: &str, format_locale: &str) -> String {
    match tag_hour_cycle(format_locale).filter(|_| tag_hour_cycle(table).is_none()) {
        Some(cycle) => format!("{table} {cycle}"),
        None => table.to_owned(),
    }
}

impl Plan {
    /// The table the viewer's `requested` locale (BCP 47) reads: the
    /// longest subtag prefix a table is named for, compared without case
    /// (RFC 4647 lookup: `zh-Hant-TW`, `zh-Hant`, `zh`), else the base.
    /// `None` when the plan has no strings.
    pub fn resolve_locale(&self, requested: &str) -> Option<&str> {
        let base = self.locales.first()?;
        let mut tag = requested;
        loop {
            if let Some(row) = self
                .locales
                .iter()
                .find(|row| self.str(row.name).eq_ignore_ascii_case(tag))
            {
                return Some(self.str(row.name));
            }
            match tag.rfind('-') {
                Some(end) => tag = &tag[..end],
                None => return Some(self.str(base.name)),
            }
        }
    }

    /// `key`'s text in the table named `locale`, or in the base when that
    /// table lacks it (a translation that is behind is still readable).
    pub fn localized(&self, locale: &str, key: &str) -> Option<&str> {
        self.localized_message(locale, key).map(|(text, _)| text)
    }

    /// [`Plan::localized`]'s text with the plural data of the table it
    /// came from, which its `:number` selectors read.
    pub fn localized_message(&self, locale: &str, key: &str) -> Option<(&str, &str)> {
        let find = |row: &LocalesRow| {
            let texts = &self.texts[row.texts.start as usize..][..row.texts.len as usize];
            texts
                .binary_search_by(|t| self.str(t.key).cmp(key))
                .ok()
                .map(|i| (self.str(texts[i].text), self.str(row.plurals)))
        };
        self.locales
            .iter()
            .find(|row| self.str(row.name) == locale)
            .and_then(find)
            .or_else(|| find(self.locales.first()?))
    }

    /// The format data of the table a format locale names ([`format_tag`]'s
    /// `de h23`), and the hour cycle it forces, `h12` or `h23`: the one
    /// after the space, else the table name's own (LLP 1054.000.003 D6).
    /// `None` for a table the plan does not have or that carries no data.
    pub fn format_data<'a>(&'a self, locale: &'a str) -> Option<(&'a str, Option<&'a str>)> {
        let (table, cycle) = match locale.split_once(' ') {
            Some((table, cycle)) => (table, Some(cycle).filter(|c| matches!(*c, "h12" | "h23"))),
            None => (locale, tag_hour_cycle(locale)),
        };
        let data = self
            .locales
            .iter()
            .find(|row| self.str(row.name) == table)
            .map(|row| self.str(row.format))
            .filter(|data| !data.is_empty())?;
        Some((data, cycle))
    }

    /// Strings and their slot come together; each table is sorted by key
    /// (lookup is a binary search) and named once.
    pub(crate) fn validate_texts(&self) -> Result<(), PlanError> {
        let bad = |table, row: usize, field| PlanError::BadReference {
            table,
            row: row as u32,
            field,
        };
        match self.locale {
            Some(id) => {
                let slot = self.slot(id);
                if self.type_(slot.ty).kind != TypeKind::String
                    || slot.owner.is_some()
                    || self.locales.is_empty()
                {
                    return Err(bad("header", 0, "locale"));
                }
            }
            None if !self.locales.is_empty() => return Err(bad("locales", 0, "name")),
            None => {}
        }
        // The format slot comes with format data in every row, as the
        // compiler bakes it (LLP 1054.000.003 D6).
        let formats = self
            .locales
            .iter()
            .filter(|row| !self.str(row.format).is_empty())
            .count();
        match self.format {
            Some(id) => {
                let slot = self.slot(id);
                if self.type_(slot.ty).kind != TypeKind::String
                    || slot.owner.is_some()
                    || slot.late
                    || slot.persist
                    || self.locale == Some(id)
                    || formats != self.locales.len()
                    || formats == 0
                {
                    return Err(bad("header", 0, "format"));
                }
            }
            None if formats > 0 => return Err(bad("locales", 0, "format")),
            None => {}
        }
        for (i, row) in self.locales.iter().enumerate() {
            let name = self.str(row.name);
            if name.is_empty()
                || self.locales[..i]
                    .iter()
                    .any(|other| self.str(other.name).eq_ignore_ascii_case(name))
            {
                return Err(bad("locales", i, "name"));
            }
            if !valid_plurals(self.str(row.plurals)) {
                return Err(bad("locales", i, "plurals"));
            }
            let texts = &self.texts[row.texts.start as usize..][..row.texts.len as usize];
            if texts
                .iter()
                .any(|text| validate_message(self.str(text.text)).is_err())
            {
                return Err(bad("locales", i, "texts"));
            }
            if texts
                .windows(2)
                .any(|pair| self.str(pair[0].key) >= self.str(pair[1].key))
            {
                return Err(bad("locales", i, "texts"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mf2_names_and_escapes_are_shared_by_validation_and_filling() {
        let text = r"Hi {$name}, {count} \{literal\} \\";
        validate_message(text).unwrap();
        assert_eq!(placeholders(text), ["name", "count"]);
        assert_eq!(
            fill(text, |_| Some("Ada"), "", 100).unwrap(),
            r"Hi Ada, Ada {literal} \"
        );
        assert!(fill("{$n :number}", |_| Some("1"), "", 100).is_none());
        assert_eq!(
            fill("{$missing}", |_| None, "", 10).as_deref(),
            Some("{$missing}")
        );
    }

    #[test]
    fn expansion_counts_bytes_literals_and_unfilled_names_before_allocating() {
        assert_eq!(fill("{x}{x}", |_| Some("é"), "", 4).as_deref(), Some("éé"));
        assert_eq!(fill("{x}{x}", |_| Some("é"), "", 3), None);
        assert_eq!(fill("!{x}", |_| Some("abc"), "", 3), None);
        assert_eq!(fill("{missing}", |_| None, "", 8), None);
        assert_eq!(
            fill("{missing}", |_| None, "", 9).as_deref(),
            Some("{missing}")
        );
        assert_eq!(fill("literal", |_| None, "", 6), None);
        assert_eq!(fill("{x}", |_| Some(""), "", 0).as_deref(), Some(""));
    }

    /// en's data: 1 is `one`, every other integer `other`.
    fn en() -> String {
        let mut data = "x".repeat(PLURALS_LEN);
        data.replace_range(1..2, "o");
        data
    }

    /// fr's: 0 and 1 are `one`, a nonzero multiple of a million `many`.
    fn fr() -> String {
        let mut data = "x".repeat(PLURALS_LEN);
        data.replace_range(0..2, "oo");
        data.replace_range(200..201, "m");
        data
    }

    fn with<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<&'a str> + 'a {
        move |name| pairs.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }

    #[test]
    fn a_number_selects_its_exact_key_then_its_category_then_the_catch_all() {
        let text =
            ".input {$n :number}\n.match $n\n0 {{No cards}}\none {{{$n} card}}\n* {{{$n} cards}}";
        validate_message(text).unwrap();
        assert_eq!(selectors(text), [("n", Selector::Number)]);
        assert_eq!(placeholders(text), ["n", "n", "n"]);
        let say = |n: &str, plurals: &str| fill(text, with(&[("n", n)]), plurals, 100).unwrap();
        assert_eq!(say("0", &en()), "No cards");
        assert_eq!(say("1", &en()), "1 card");
        assert_eq!(say("-1", &en()), "-1 card");
        assert_eq!(say("2", &en()), "2 cards");
        assert_eq!(say("1.5", &en()), "1.5 cards");
        assert_eq!(say("0", &fr()), "No cards");
        assert_eq!(say("1", ""), "1 cards");
    }

    #[test]
    fn plural_data_covers_every_integer_by_its_last_two_digits_or_a_million() {
        let mut data = "x".repeat(PLURALS_LEN);
        data.replace_range(101..102, "o");
        data.replace_range(200..201, "m");
        assert_eq!(plural_category("101", &data), "one");
        assert_eq!(plural_category("2301", &data), "one");
        assert_eq!(plural_category("3000000", &data), "many");
        assert_eq!(plural_category("3000001", &data), "one");
        assert_eq!(plural_category("1e+21", &data), "other");
        assert_eq!(plural_category("NaN", &data), "other");
        assert_eq!(plural_category("Infinity", &data), "other");
        assert_eq!(plural_category("1000000", &fr()), "many");
        assert!(valid_plurals(&fr()));
        assert!(valid_plurals(""));
        assert!(!valid_plurals("xo"));
    }

    #[test]
    fn strings_select_by_their_text_and_the_first_selector_decides_first() {
        let text = ".input {$g :string} .input {$n :number} .match $g $n\nf one {{elle}} f * {{elles}} * one {{il}} * * {{ils}}";
        let say = |g: &str, n: &str| fill(text, with(&[("g", g), ("n", n)]), &en(), 100).unwrap();
        assert_eq!(say("f", "1"), "elle");
        assert_eq!(say("f", "3"), "elles");
        assert_eq!(say("m", "1"), "il");
        assert_eq!(say("m", "3"), "ils");
        assert_eq!(fill(text, |_| None, &en(), 100).unwrap(), "ils");
        let quoted = ".input {$k :string} .match $k |a b| {{spaced}} * {{\\{other\\}}}";
        assert_eq!(
            fill(quoted, with(&[("k", "a b")]), "", 100).unwrap(),
            "spaced"
        );
        assert_eq!(
            fill(quoted, with(&[("k", "c")]), "", 100).unwrap(),
            "{other}"
        );
        assert_eq!(
            fill("{{.leading dot}}", |_| None, "", 100).unwrap(),
            ".leading dot"
        );
    }

    #[test]
    fn malformed_matches_are_refused_by_name() {
        let refused = |text: &str| validate_message(text).unwrap_err();
        assert!(refused(".match $n * {{x}}").contains("no `.input"));
        assert!(refused(".input {$n :number} .match $n one {{x}}").contains("all `*`"));
        assert!(
            refused(".input {$n :number} .match $n one two {{x}} * {{y}}").contains("2 keys for 1")
        );
        assert!(refused(".input {$n :number} .match $n * {{x}} * {{y}}").contains("same keys"));
        assert!(refused(".input {$n :integer} .match $n * {{x}}").contains("`:integer`"));
        assert!(refused(".local $x = {1} {{x}}").contains("`.local`"));
        assert!(refused(".input {$n :number} .match $n * {{x}").contains("brace"));
        assert!(refused("{count, plural, one {#}}").contains("`.match`"));
        assert!(refused("text {{x}}").contains("quoted pattern"));
    }
}
