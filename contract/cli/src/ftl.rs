//! A strings table written in Fluent (`strings/<locale>.ftl`), read into the
//! MF2 texts every table holds (`exact_plan::strings`): each message's
//! value under its identifier, each attribute under `message.attribute`.
//!
//! Admitted: messages, attributes, terms, comments, multiline patterns,
//! string and number literals, `{ $variable }`, message and term
//! references without arguments, and select expressions on a variable. A
//! select whose keys are all CLDR plural categories or numbers selects on a
//! number (MF2's `:number`), any other on text (`:string`). A message's
//! selects, nested or one after another, become one `.match` with a column
//! per select. Functions, term arguments and term attributes are refused.

use std::collections::BTreeMap;

const PLURAL: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];
/// The most variants one message's selects multiply into.
const MAX_VARIANTS: usize = 256;

#[derive(Clone, Debug)]
enum El {
    Text(String),
    Var(String),
    Ref { id: String, term: bool },
    Select(Select),
}

#[derive(Clone, Debug)]
struct Select {
    var: String,
    /// Each variant's key (an identifier or a number) and pattern.
    variants: Vec<(String, Vec<El>)>,
    default: usize,
    /// The select's `.match` column, numbered after references resolve.
    column: usize,
}

/// A table's messages as MF2 texts, or each refusal with its line.
pub(crate) fn read(source: &str) -> Result<BTreeMap<String, String>, Vec<String>> {
    let mut p = Parser {
        s: source.as_bytes(),
        src: source,
        at: 0,
        errors: Vec::new(),
    };
    let mut messages: BTreeMap<String, (Vec<El>, usize)> = BTreeMap::new();
    let mut terms: BTreeMap<String, (Vec<El>, usize)> = BTreeMap::new();
    p.resource(&mut messages, &mut terms);
    let mut errors = std::mem::take(&mut p.errors);
    let mut out = BTreeMap::new();
    for (key, (pattern, line)) in &messages {
        let resolved = resolve(pattern, &messages, &terms, &mut vec![key.clone()]);
        let text = resolved.and_then(|mut els| {
            let mut column = 0;
            number(&mut els, &mut column);
            mf2(&els)
        });
        match text {
            Ok(text) => {
                debug_assert!(
                    exact_plan::strings::validate_message(&text).is_ok(),
                    "{text}"
                );
                out.insert(key.clone(), text);
            }
            Err(e) => errors.push(format!("line {line}: \"{key}\": {e}")),
        }
    }
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

struct Parser<'a> {
    s: &'a [u8],
    src: &'a str,
    at: usize,
    errors: Vec<String>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.at).copied()
    }

    fn line(&self) -> usize {
        1 + self.s[..self.at].iter().filter(|&&b| b == b'\n').count()
    }

    fn fail(&self, message: impl Into<String>) -> String {
        format!("line {}: {}", self.line(), message.into())
    }

    fn blank_inline(&mut self) -> usize {
        let from = self.at;
        while self.peek() == Some(b' ') {
            self.at += 1;
        }
        self.at - from
    }

    fn line_end(&mut self) -> bool {
        if self.s[self.at..].starts_with(b"\r\n") {
            self.at += 2;
            true
        } else if self.peek() == Some(b'\n') {
            self.at += 1;
            true
        } else {
            false
        }
    }

    /// Blank lines and inline blanks, as between a select's parts.
    fn blank(&mut self) {
        while self.blank_inline() > 0 || self.line_end() {}
    }

    fn skip_line(&mut self) {
        while self.peek().is_some() {
            if self.line_end() {
                return;
            }
            self.at += 1;
        }
    }

    fn identifier(&mut self) -> Option<String> {
        let from = self.at;
        if !self.peek().is_some_and(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        while self
            .peek()
            .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            self.at += 1;
        }
        Some(self.src[from..self.at].to_string())
    }

    fn resource(
        &mut self,
        messages: &mut BTreeMap<String, (Vec<El>, usize)>,
        terms: &mut BTreeMap<String, (Vec<El>, usize)>,
    ) {
        while self.at < self.s.len() {
            if self.line_end() {
                continue;
            }
            let at = self.at;
            self.blank_inline();
            if self.peek().is_none() || self.line_end() {
                continue;
            }
            self.at = at;
            if self.peek() == Some(b'#') {
                self.skip_line();
                continue;
            }
            if let Err(e) = self.entry(messages, terms) {
                self.errors.push(e);
                // Skip to the next line that can begin an entry.
                self.skip_line();
                while self
                    .peek()
                    .is_some_and(|b| !(b.is_ascii_alphabetic() || b == b'-' || b == b'#'))
                {
                    self.skip_line();
                }
            }
        }
    }

    fn entry(
        &mut self,
        messages: &mut BTreeMap<String, (Vec<El>, usize)>,
        terms: &mut BTreeMap<String, (Vec<El>, usize)>,
    ) -> Result<(), String> {
        let line = self.line();
        let term = self.peek() == Some(b'-');
        if term {
            self.at += 1;
        }
        let id = self.identifier().ok_or_else(|| {
            self.fail("an entry begins with a message identifier, `greeting = Hello`, a term, `-brand = …`, or a `#` comment")
        })?;
        self.blank_inline();
        if self.peek() != Some(b'=') {
            return Err(self.fail(format!("`{id}` is followed by `=` and its text")));
        }
        self.at += 1;
        self.blank_inline();
        let value = self.pattern()?;
        let mut attributes = Vec::new();
        loop {
            let at = self.at;
            let mut ends = 0;
            loop {
                let before = self.at;
                self.blank_inline();
                if self.line_end() {
                    ends += 1;
                } else {
                    self.at = before;
                    break;
                }
            }
            self.blank_inline();
            if ends == 0 || self.peek() != Some(b'.') {
                self.at = at;
                break;
            }
            let line = self.line();
            self.at += 1;
            let name = self
                .identifier()
                .ok_or_else(|| self.fail("an attribute is `.name = text`"))?;
            self.blank_inline();
            if self.peek() != Some(b'=') {
                return Err(self.fail(format!(
                    "attribute `.{name}` is followed by `=` and its text"
                )));
            }
            self.at += 1;
            self.blank_inline();
            let pattern = self.pattern()?;
            if pattern.is_empty() {
                return Err(self.fail(format!("attribute `.{name}` has no text")));
            }
            attributes.push((name, pattern, line));
        }
        if term {
            if !attributes.is_empty() {
                return Err(format!("line {line}: term attributes are not implemented"));
            }
            if value.is_empty() {
                return Err(format!("line {line}: term `-{id}` has no text"));
            }
            if terms.insert(id.clone(), (value, line)).is_some() {
                return Err(format!("line {line}: a second term `-{id}`"));
            }
            return Ok(());
        }
        if value.is_empty() && attributes.is_empty() {
            return Err(format!("line {line}: message `{id}` has no text"));
        }
        let mut add = |key: String, pattern: Vec<El>, line: usize| {
            if messages.insert(key.clone(), (pattern, line)).is_some() {
                Err(format!("line {line}: a second message `{key}`"))
            } else {
                Ok(())
            }
        };
        if !value.is_empty() {
            add(id.clone(), value, line)?;
        }
        for (name, pattern, line) in attributes {
            add(format!("{id}.{name}"), pattern, line)?;
        }
        Ok(())
    }

    /// A pattern: inline text and placeables, then indented lines, dedented
    /// by their common indent; trailing blanks are dropped.
    fn pattern(&mut self) -> Result<Vec<El>, String> {
        // (line ends before, indent, element) for each indented line's start.
        let mut parts: Vec<(usize, Option<usize>, El)> = Vec::new();
        loop {
            match self.peek() {
                Some(b'{') => {
                    let el = self.placeable()?;
                    parts.push((0, None, el));
                }
                Some(b'}') => {
                    return Err(self.fail("an unmatched `}`; write a brace in text as `{\"}\"}`"))
                }
                Some(b'\r' | b'\n') => {
                    let at = self.at;
                    let mut ends = 0;
                    loop {
                        let before = self.at;
                        self.blank_inline();
                        if self.line_end() {
                            ends += 1;
                        } else {
                            self.at = before;
                            break;
                        }
                    }
                    let indent = self.blank_inline();
                    match self.peek() {
                        Some(b'{') => {
                            let el = self.placeable()?;
                            parts.push((ends, Some(indent), el));
                        }
                        Some(b)
                            if indent > 0
                                && !matches!(b, b'[' | b'*' | b'.' | b'}' | b'\r' | b'\n') =>
                        {
                            let text = self.text();
                            parts.push((ends, Some(indent), El::Text(text)));
                        }
                        _ => {
                            self.at = at;
                            break;
                        }
                    }
                }
                None => break,
                Some(_) => {
                    let text = self.text();
                    parts.push((0, None, El::Text(text)));
                }
            }
        }
        let common = parts
            .iter()
            .filter_map(|(_, indent, _)| *indent)
            .min()
            .unwrap_or(0);
        let mut out: Vec<El> = Vec::new();
        for (i, (ends, indent, el)) in parts.into_iter().enumerate() {
            if let Some(indent) = indent {
                let lead = if i == 0 { 0 } else { ends };
                let prefix = "\n".repeat(lead) + &" ".repeat(indent - common);
                if !prefix.is_empty() {
                    out.push(El::Text(prefix));
                }
            }
            out.push(el);
        }
        // Join adjacent text and drop the pattern's trailing blanks.
        let mut joined: Vec<El> = Vec::new();
        for el in out {
            match (joined.last_mut(), el) {
                (Some(El::Text(a)), El::Text(b)) => a.push_str(&b),
                (_, el) => joined.push(el),
            }
        }
        if let Some(El::Text(t)) = joined.last_mut() {
            let kept = t.trim_end_matches([' ', '\n', '\r']).len();
            t.truncate(kept);
            if t.is_empty() {
                joined.pop();
            }
        }
        Ok(joined)
    }

    fn text(&mut self) -> String {
        let from = self.at;
        while self
            .peek()
            .is_some_and(|b| !matches!(b, b'{' | b'}' | b'\n' | b'\r'))
        {
            self.at += 1;
        }
        self.src[from..self.at].to_string()
    }

    /// `{ … }`: an inline expression, or a select on a variable.
    fn placeable(&mut self) -> Result<El, String> {
        self.at += 1;
        self.blank();
        let line = self.line();
        let el = self.inline_expression()?;
        self.blank();
        if self.s[self.at..].starts_with(b"->") {
            self.at += 2;
            let El::Var(var) = el else {
                return Err(format!(
                    "line {line}: a select chooses by a variable, `{{ $count -> … }}`"
                ));
            };
            let select = self.variants(var)?;
            self.blank();
            if self.peek() != Some(b'}') {
                return Err(self.fail("a select ends with `}` after its variants"));
            }
            self.at += 1;
            return Ok(El::Select(select));
        }
        if self.peek() != Some(b'}') {
            return Err(self.fail("a placeable ends with `}`"));
        }
        self.at += 1;
        Ok(el)
    }

    fn inline_expression(&mut self) -> Result<El, String> {
        match self.peek() {
            Some(b'"') => self.string_literal().map(El::Text),
            Some(b'$') => {
                self.at += 1;
                self.identifier()
                    .map(El::Var)
                    .ok_or_else(|| self.fail("a variable is `$name`"))
            }
            Some(b'{') => self.placeable(),
            Some(b'-') if self.s.get(self.at + 1).is_some_and(u8::is_ascii_digit) => {
                Ok(El::Text(self.number_literal()))
            }
            Some(b) if b.is_ascii_digit() => Ok(El::Text(self.number_literal())),
            Some(b'-') => {
                self.at += 1;
                let id = self
                    .identifier()
                    .ok_or_else(|| self.fail("a term reference is `-name`"))?;
                if self.peek() == Some(b'.') {
                    return Err(self.fail("term attributes are not implemented"));
                }
                self.blank();
                if self.peek() == Some(b'(') {
                    return Err(self.fail("term arguments are not implemented"));
                }
                Ok(El::Ref { id, term: true })
            }
            Some(b) if b.is_ascii_alphabetic() => {
                let mut id = self.identifier().expect("a letter");
                if self.peek() == Some(b'.') {
                    self.at += 1;
                    let attr = self
                        .identifier()
                        .ok_or_else(|| self.fail("a message attribute is `message.name`"))?;
                    id = format!("{id}.{attr}");
                }
                self.blank();
                if self.peek() == Some(b'(') {
                    return Err(self.fail(format!(
                        "Fluent functions (`{id}(…)`) are not implemented; select on the variable itself"
                    )));
                }
                Ok(El::Ref { id, term: false })
            }
            _ => Err(self.fail(
                "a placeable holds a `$variable`, a \"string\", a number, a message or `-term`, or a select",
            )),
        }
    }

    fn string_literal(&mut self) -> Result<String, String> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let Some(c) = self.src[self.at..].chars().next() else {
                return Err(self.fail("unclosed string literal"));
            };
            self.at += c.len_utf8();
            match c {
                '"' => return Ok(out),
                '\n' | '\r' => return Err(self.fail("a string literal ends on its line")),
                '\\' => {
                    let Some(e) = self.peek() else {
                        return Err(self.fail("unclosed string literal"));
                    };
                    self.at += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'u' | b'U' => {
                            let n = if e == b'u' { 4 } else { 6 };
                            let hex = self.src.get(self.at..self.at + n).unwrap_or("");
                            let c = u32::from_str_radix(hex, 16)
                                .ok()
                                .filter(|_| hex.len() == n)
                                .and_then(char::from_u32)
                                .ok_or_else(|| self.fail(format!("`\\{}` takes {n} hex digits of a character", e as char)))?;
                            self.at += n;
                            out.push(c);
                        }
                        _ => return Err(self.fail("a string literal escapes only `\\\"`, `\\\\`, `\\uXXXX` and `\\UXXXXXX`")),
                    }
                }
                c => out.push(c),
            }
        }
    }

    fn number_literal(&mut self) -> String {
        let from = self.at;
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
        if self.peek() == Some(b'.') && self.s.get(self.at + 1).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.at += 1;
            }
        }
        self.src[from..self.at].to_string()
    }

    fn variants(&mut self, var: String) -> Result<Select, String> {
        let mut variants: Vec<(String, Vec<El>)> = Vec::new();
        let mut default = None;
        loop {
            self.blank();
            let star = self.peek() == Some(b'*');
            if star {
                self.at += 1;
            }
            if self.peek() != Some(b'[') {
                if star {
                    return Err(self.fail("a default variant is `*[key] text`"));
                }
                break;
            }
            self.at += 1;
            self.blank();
            let key = match self.peek() {
                Some(b) if b.is_ascii_digit() || b == b'-' => self.number_literal(),
                _ => self
                    .identifier()
                    .ok_or_else(|| self.fail("a variant key is a name or a number, `[one]`"))?,
            };
            self.blank();
            if self.peek() != Some(b']') {
                return Err(self.fail("a variant key ends with `]`"));
            }
            self.at += 1;
            self.blank_inline();
            let pattern = self.pattern()?;
            if pattern.is_empty() {
                return Err(self.fail(format!("variant `[{key}]` has no text")));
            }
            if variants.iter().any(|(k, _)| *k == key) {
                return Err(self.fail(format!("a second variant `[{key}]`")));
            }
            if star {
                if default.is_some() {
                    return Err(self.fail("a select has one default variant, `*[…]`"));
                }
                default = Some(variants.len());
            }
            variants.push((key, pattern));
        }
        let default =
            default.ok_or_else(|| self.fail("a select needs a default variant, `*[other] …`"))?;
        Ok(Select {
            var,
            variants,
            default,
            column: 0,
        })
    }
}

/// `pattern` with every message and term reference replaced by its pattern.
fn resolve(
    pattern: &[El],
    messages: &BTreeMap<String, (Vec<El>, usize)>,
    terms: &BTreeMap<String, (Vec<El>, usize)>,
    stack: &mut Vec<String>,
) -> Result<Vec<El>, String> {
    let mut out = Vec::new();
    for el in pattern {
        match el {
            El::Ref { id, term } => {
                let (name, table) = if *term {
                    (format!("-{id}"), terms)
                } else {
                    (id.clone(), messages)
                };
                if stack.contains(&name) {
                    return Err(format!("`{name}` refers to itself"));
                }
                let Some((target, _)) = table.get(id) else {
                    return Err(format!("there is no `{name}` in this table"));
                };
                stack.push(name);
                out.extend(resolve(target, messages, terms, stack)?);
                stack.pop();
            }
            El::Select(select) => {
                let mut select = select.clone();
                for (_, variant) in &mut select.variants {
                    *variant = resolve(variant, messages, terms, stack)?;
                }
                out.push(El::Select(select));
            }
            el => out.push(el.clone()),
        }
    }
    Ok(out)
}

/// Number each select's column, in the order the pattern reads them.
fn number(pattern: &mut [El], column: &mut usize) {
    for el in pattern {
        if let El::Select(select) = el {
            select.column = *column;
            *column += 1;
            for (_, variant) in &mut select.variants {
                number(variant, column);
            }
        }
    }
}

fn selects(pattern: &[El], out: &mut Vec<(String, bool)>) {
    for el in pattern {
        if let El::Select(select) = el {
            let numeric = select.variants.iter().all(|(key, _)| {
                PLURAL.contains(&key.as_str())
                    || key.starts_with(|c: char| c.is_ascii_digit() || c == '-')
            });
            out.push((select.var.clone(), numeric));
            for (_, variant) in &select.variants {
                selects(variant, out);
            }
        }
    }
}

type Path = (BTreeMap<usize, Option<String>>, String);

/// Every way through the pattern's selects: the key each select took
/// (`None` for its default) and the MF2 pattern text it reads.
fn expand(pattern: &[El]) -> Result<Vec<Path>, String> {
    let mut paths: Vec<Path> = vec![(BTreeMap::new(), String::new())];
    for el in pattern {
        match el {
            El::Text(text) => {
                let escaped = escape(text);
                for (_, out) in &mut paths {
                    out.push_str(&escaped);
                }
            }
            El::Var(name) => {
                for (_, out) in &mut paths {
                    out.push_str(&format!("{{${name}}}"));
                }
            }
            El::Ref { .. } => unreachable!("references are resolved first"),
            El::Select(select) => {
                let mut next = Vec::new();
                for (keys, out) in &paths {
                    for (i, (key, variant)) in select.variants.iter().enumerate() {
                        let key = (i != select.default).then(|| key.clone());
                        for (more, text) in expand(variant)? {
                            let mut keys = keys.clone();
                            keys.insert(select.column, key.clone());
                            keys.extend(more);
                            next.push((keys, format!("{out}{text}")));
                            if next.len() > MAX_VARIANTS {
                                return Err(format!(
                                    "its selects make more than {MAX_VARIANTS} variants; split the message"
                                ));
                            }
                        }
                    }
                }
                paths = next;
            }
        }
    }
    Ok(paths)
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('{', "\\{")
        .replace('}', "\\}")
}

/// The MF2 text of a resolved, numbered pattern.
fn mf2(pattern: &[El]) -> Result<String, String> {
    let mut columns = Vec::new();
    selects(pattern, &mut columns);
    let paths = expand(pattern)?;
    if columns.is_empty() {
        let (_, text) = paths.into_iter().next().expect("one path");
        // A simple message cannot begin with `.`, which opens a declaration.
        return Ok(if text.trim_start().starts_with('.') {
            format!("{{{{{text}}}}}")
        } else {
            text
        });
    }
    let mut out = String::new();
    let mut declared: Vec<(&str, bool)> = Vec::new();
    for (var, numeric) in &columns {
        match declared.iter().find(|(v, _)| v == var) {
            Some((_, kind)) if kind != numeric => {
                return Err(format!(
                    "`${var}` is selected as a number in one select and as text in another"
                ))
            }
            Some(_) => {}
            None => {
                declared.push((var, *numeric));
                let function = if *numeric { "number" } else { "string" };
                out.push_str(&format!(".input {{${var} :{function}}}\n"));
            }
        }
    }
    out.push_str(".match");
    for (var, _) in &columns {
        out.push_str(&format!(" ${var}"));
    }
    out.push('\n');
    for (keys, text) in paths {
        for column in 0..columns.len() {
            match keys.get(&column) {
                Some(Some(key)) => out.push_str(key),
                _ => out.push('*'),
            }
            out.push(' ');
        }
        out.push_str(&format!("{{{{{text}}}}}\n"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::read;

    fn one(source: &str, key: &str) -> String {
        read(source).unwrap_or_else(|e| panic!("{e:?}"))[key].clone()
    }

    #[test]
    fn messages_attributes_and_multiline_text_read_as_mf2() {
        let table = read(
            "# A comment\n\
             hello = Hello, { $name }!\n\
             braces = Use {\"{\"} and {\"}\"} \\ here\n\
             long =\n    First line\n      indented\n\n    after a blank\n\
             menu = Menu\n    .open = Open { $what }\n    .close = Close\n\
             -brand = Exact\n\
             about = About { -brand }, { menu.close }\n\
             dot = {\".\"}hidden\n",
        )
        .unwrap();
        assert_eq!(table["hello"], "Hello, {$name}!");
        assert_eq!(table["braces"], r"Use \{ and \} \\ here");
        assert_eq!(table["long"], "First line\n  indented\n\nafter a blank");
        assert_eq!(table["menu"], "Menu");
        assert_eq!(table["menu.open"], "Open {$what}");
        assert_eq!(table["menu.close"], "Close");
        assert_eq!(table["about"], "About Exact, Close");
        assert_eq!(table["dot"], "{{.hidden}}");
        assert!(!table.contains_key("-brand"));
    }

    #[test]
    fn selects_become_one_match_with_a_column_each() {
        let text = one(
            "found =\n    { $count ->\n        [0] No cards\n        [one] One card\n       *[other] { $count } cards\n    }\n",
            "found",
        );
        assert_eq!(
            text,
            ".input {$count :number}\n.match $count\n0 {{No cards}}\none {{One card}}\n* {{{$count} cards}}\n"
        );
        let text = one(
            "seen = { $g ->\n    [f] Vue\n   *[m] Vu\n} { $n ->\n    [one] une fois\n   *[other] { $n } fois\n}\n",
            "seen",
        );
        assert!(text.starts_with(".input {$g :string}\n.input {$n :number}\n.match $g $n\n"));
        assert!(text.contains("f one {{Vue une fois}}"));
        assert!(text.contains("* * {{Vu {$n} fois}}"));
        let say = |g: &str, n: &str| {
            let pairs = [("g", g), ("n", n)];
            let mut en = "x".repeat(exact_plan::strings::PLURALS_LEN);
            en.replace_range(1..2, "o");
            exact_plan::strings::fill(
                &text,
                |name| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| *v),
                &en,
                100,
            )
            .unwrap()
        };
        assert_eq!(say("f", "1"), "Vue une fois");
        assert_eq!(say("m", "3"), "Vu 3 fois");
    }

    #[test]
    fn nested_selects_keep_the_outer_choice_first() {
        let text = one(
            "x = { $a ->\n  [yes] { $n ->\n     [one] A1\n    *[other] An\n  }\n *[no] B\n}\n",
            "x",
        );
        let say = |a: &str, n: &str| {
            let pairs = [("a", a), ("n", n)];
            let mut en = "x".repeat(exact_plan::strings::PLURALS_LEN);
            en.replace_range(1..2, "o");
            exact_plan::strings::fill(
                &text,
                |name| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| *v),
                &en,
                100,
            )
            .unwrap()
        };
        assert_eq!(say("yes", "1"), "A1");
        assert_eq!(say("yes", "2"), "An");
        assert_eq!(say("no", "1"), "B");
    }

    #[test]
    fn what_fluent_has_and_exact_does_not_is_refused_by_line() {
        let errors = |source: &str| read(source).unwrap_err().join("\n");
        assert!(errors("a = { NUMBER($n) }\n").contains("line 1: Fluent functions"));
        assert!(errors("a = ok\nb = { -t.gender }\n").contains("line 2: term attributes"));
        assert!(errors("a = { $n ->\n  [one] x\n}\n").contains("default variant"));
        assert!(errors("a = { missing }\n").contains("no `missing`"));
        assert!(errors("a = { b }\nb = { a }\n").contains("refers to itself"));
        assert!(errors("a = x\na = y\n").contains("a second message `a`"));
        assert!(errors("a.b = x\n").contains("`a` is followed by `=`"));
        assert!(errors(
            "a = { $n ->\n  [one] {$n}\n *[f] y\n} { $n ->\n  [one] z\n *[other] w\n}\n"
        )
        .contains("as a number in one select and as text"));
    }
}
