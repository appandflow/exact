//! `t("key", name=value)` against the app's strings tables (LLP 1060 D2).

use super::{err, infer, Ref, Scope, Shapes, Ty, TypeError};
use contract_syntax::{Expr, Span};
use std::collections::BTreeMap;

/// The app's strings tables (LLP 1060 D1), as the driver read them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Strings {
    /// The locale every `t` is checked against and every table falls back to.
    pub base: String,
    /// Locale → key → text, the base's table included.
    pub tables: BTreeMap<String, BTreeMap<String, String>>,
    /// Locale → its table's file name in `strings/` (`en.json`, `fr.ftl`).
    pub files: BTreeMap<String, String>,
}

impl Strings {
    /// The base locale's table.
    pub fn base_table(&self) -> &BTreeMap<String, String> {
        &self.tables[&self.base]
    }

    /// `strings/` and the file name of `locale`'s table.
    pub fn file(&self, locale: &str) -> String {
        match self.files.get(locale) {
            Some(name) => format!("strings/{name}"),
            None => format!("strings/{locale}.json"),
        }
    }
}

/// Whether the call `name(…)` at `span` is the strings call: `t`, unless a
/// scoped action or action prop of that name is being called.
pub fn is_text_call(name: &str, span: Span, scope: &Scope, shapes: &Shapes) -> bool {
    name == "t"
        && !matches!(
            crate::calls::callee(name, span, scope, shapes),
            Some((Ref::Action(_) | Ref::Prop(_), _))
        )
}

/// `setLocale(tag)`: one string, the BCP 47 tag of the language the strings
/// read (`"de"`, `"pt-BR"`), or `""` for the host's; a literal is checked
/// here, any other at run time. Only an app with strings tables has a
/// language to choose.
pub(crate) fn set_locale_args(
    args: &[Expr],
    scope: &Scope,
    shapes: &Shapes,
    span: Span,
) -> Result<(), TypeError> {
    const USAGE: &str = "`setLocale(tag)` takes the BCP 47 tag of the language the app's strings read, `setLocale(\"de\")`, or `setLocale(\"\")` for the host's locale";
    let [arg] = args else {
        return err("type-set-locale", USAGE, span);
    };
    if !infer(arg, scope, shapes)?.is_string() {
        return err("type-set-locale", USAGE, arg.span());
    }
    if let Expr::Str(tag, at) = arg {
        let fits = tag.is_empty()
            || (tag.len() <= 64
                && tag.split('-').all(|part| {
                    !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric())
                }));
        if !fits {
            return err(
                "type-set-locale",
                format!("\"{tag}\" is not a BCP 47 tag; {USAGE}"),
                *at,
            );
        }
    }
    if shapes.strings.is_none() {
        return err(
            "type-strings-missing",
            "`setLocale` chooses which of the app's strings tables, `strings/<locale>.json` beside `app.contract`, its `t(…)` texts read; there are none",
            span,
        );
    }
    Ok(())
}

/// A literal key the base table has, and a named argument for exactly the
/// placeholders its base text has, each a number, string, or bool.
pub(crate) fn check_call(
    args: &[Expr],
    span: Span,
    scope: &Scope,
    shapes: &Shapes,
) -> Result<Ty, TypeError> {
    let Some(Expr::Str(key, key_span)) = args.first() else {
        return err(
            "type-strings-key",
            "`t` takes its key first, as a string literal the compiler can check: `t(\"greeting\")`",
            args.first().map_or(span, Expr::span),
        );
    };
    let mut given: BTreeMap<&str, Span> = BTreeMap::new();
    for arg in &args[1..] {
        let Expr::NamedArg(name, value, at) = arg else {
            return err(
                "type-strings-argument",
                "a placeholder is filled by name: `t(\"key\", name=value)`",
                arg.span(),
            );
        };
        if given.insert(name, *at).is_some() {
            return err(
                "type-strings-argument",
                format!("`{name}` is given twice"),
                *at,
            );
        }
        let t = infer(value, scope, shapes)?;
        if !t.is_string() && !matches!(t, Ty::Number | Ty::Bool) {
            return err(
                "type-strings-argument",
                format!("`{name}` fills in text, so it is a number, string, or bool, not `{t}`"),
                value.span(),
            );
        }
    }
    let Some(strings) = &shapes.strings else {
        return err(
            "type-strings-missing",
            "`t` reads the app's strings tables, `strings/<locale>.json` or `.ftl` beside `app.contract`; there are none",
            span,
        );
    };
    let base_file = strings.file(&strings.base);
    if !strings.base_table().contains_key(key) {
        let hint =
            contract_syntax::suggestion(key, strings.base_table().keys().map(String::as_str))
                .map(|guess| format!("; did you mean \"{guess}\"?"))
                .unwrap_or_default();
        return err(
            "type-strings-unknown-key",
            format!("{base_file} has no key \"{key}\"{hint}"),
            *key_span,
        );
    }
    // Every variable some table's text reads, with the table that reads it
    // (the base first) and how a selector compares it.
    let mut wanted: Vec<(&str, String, Option<exact_plan::strings::Selector>)> = Vec::new();
    let order =
        std::iter::once(&strings.base).chain(strings.tables.keys().filter(|l| **l != strings.base));
    for locale in order {
        let Some(text) = strings.tables[locale].get(key) else {
            continue;
        };
        let selectors = exact_plan::strings::selectors(text);
        for name in exact_plan::strings::placeholders(text) {
            let kind = selectors.iter().find(|(n, _)| *n == name).map(|(_, k)| *k);
            match wanted.iter_mut().find(|(n, ..)| *n == name) {
                Some((_, _, have)) => *have = have.or(kind),
                None => wanted.push((name, strings.file(locale), kind)),
            }
        }
    }
    if let Some((missing, file, _)) = wanted.iter().find(|(name, ..)| !given.contains_key(*name)) {
        return err(
            "type-strings-placeholder",
            format!("\"{key}\" has `{{{missing}}}` in {file}: give it, `{missing}=…`"),
            span,
        );
    }
    if let Some((unused, at)) = given
        .iter()
        .find(|(name, _)| !wanted.iter().any(|(n, ..)| n == *name))
    {
        return err(
            "type-strings-argument",
            format!("\"{key}\" has no `{{{unused}}}` in any table"),
            *at,
        );
    }
    for arg in &args[1..] {
        let Expr::NamedArg(name, value, _) = arg else {
            continue;
        };
        let Some((_, file, Some(kind))) = wanted.iter().find(|(n, ..)| n == name) else {
            continue;
        };
        let t = infer(value, scope, shapes)?;
        match kind {
            exact_plan::strings::Selector::Number if !matches!(t, Ty::Number) => {
                return err(
                    "type-strings-argument",
                    format!("\"{key}\" selects on `{name}` by its plural category in {file}, so it is a number, not `{t}`"),
                    value.span(),
                );
            }
            exact_plan::strings::Selector::String if matches!(t, Ty::Number) => {
                return err(
                    "type-strings-argument",
                    format!("\"{key}\" selects on `{name}` by its text in {file}, so it is a string or bool, not a number"),
                    value.span(),
                );
            }
            _ => {}
        }
    }
    Ok(Ty::String)
}
