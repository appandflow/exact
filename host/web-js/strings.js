// Localized strings (LLP 1060).
import { reportPlace } from './navigation.js';
import { Refusal } from './shape.js';
import { commit, effect, W, R } from './rt.js';
import { Resources } from './resources.js';
// The plan's tables, base first: [name, rtl, {key: text}, plurals?]. The locale slot
// holds the table the viewer's launch locale reads before state initializes;
// `t` reads that table, else the base.
let Texts = [];
// The language the app chose with `setLocale` (chosen.js), null while it follows the page's.
export const Chosen = { tag: null };
export function strings(tables) {
  Texts = tables;
}
/** RFC 4647 lookup of `tag`, by default the app's chosen language, else the page's locale (an agent's `?locale`): the
 * longest subtag prefix a table is named for, without case, else the base. A render has no launch locale: the base
 * (LLP 1060 D4). */
export function locale(tag = Chosen.tag) {
  if (tag == null) {
    tag = Texts[0]?.[0] ?? '';
    if (!globalThis.__exactRender)
      try {
        tag = reportPlace().split('\0')[0];
      } catch {}
  }
  for (;;) {
    const t = Texts.find(r => r[0].toLowerCase() === tag.toLowerCase());
    if (t) return t[0];
    const i = tag.lastIndexOf('-');
    if (i < 0) return Texts[0]?.[0] ?? '';
    tag = tag.slice(0, i);
  }
}
const table = name => Texts.find(r => r[0] === name);
/** `t(key, name=value…)`: MF2 messages (plan/src/strings.rs): `{name}` or `{$name}`, an unfilled name keeping its
 * spelling, `\{ \} \\ \|` escapes, and `.input {$n :number}` / `{$s :string}` with `.match`, whose best variant fills.
 * budget.js's `x_t` bounds it. */
export function text(name, key, pairs, emit) {
  const row = table(name);
  const found = row?.[2][key] != null ? row : Texts[0];
  const text = found[2][key];
  if (text == null) throw new Refusal(`t: no text ${key}`);
  const out = [],
    put = emit ?? (piece => out.push(piece)),
    at = n => {
      for (let i = 0; i < pairs.length; i += 2) if (pairs[i] === n) return pairs[i + 1];
    };
  for (const piece of chosen(parsed(text), at, found[3] ?? '')) put(typeof piece === 'string' ? piece : at(piece.name) ?? piece.raw);
  return out;
}
const Parsed = new Map();
function parsed(text) {
  let m = Parsed.get(text);
  if (!m) Parsed.set(text, (m = parse(text)));
  return m;
}
const NAME = /^[A-Za-z_][A-Za-z0-9_-]*/;
/** A validated message (the compiler and the plan's decoder refuse the rest): `{selectors: [[name, number?]],
 * variants: [[keys (null for `*`), pieces]]}`, a piece a string or `{name, raw}`. */
function parse(text) {
  let i = 0;
  const ws = () => {
    while (i < text.length && /\s/.test(text[i])) i++;
  };
  const pattern = quoted => {
    const pieces = [];
    for (;;) {
      if (i >= text.length) return pieces;
      const c = text[i];
      if (c === '\\') {
        pieces.push(text[i + 1]);
        i += 2;
      } else if (quoted && text.startsWith('}}', i)) {
        i += 2;
        return pieces;
      } else if (c === '{') {
        const end = text.indexOf('}', i);
        const name = text.slice(i + 1, end).trim().replace(/^\$/, '');
        pieces.push({ name, raw: text.slice(i, end + 1) });
        i = end + 1;
      } else {
        let j = i;
        while (j < text.length && !'{}\\'.includes(text[j])) j++;
        pieces.push(text.slice(i, j));
        i = j;
      }
    }
  };
  const lead = text.trimStart();
  if (!lead.startsWith('.') && !lead.startsWith('{{')) return { selectors: [], variants: [[[], pattern(false)]] };
  const inputs = new Map();
  for (;;) {
    ws();
    if (!text.startsWith('.input', i)) break;
    const end = text.indexOf('}', i);
    const [variable, fn] = text.slice(text.indexOf('{', i) + 1, end).trim().split(/\s+/);
    inputs.set(variable.slice(1), fn === ':number');
    i = end + 1;
  }
  if (text.startsWith('{{', i)) {
    i += 2;
    return { selectors: [], variants: [[[], pattern(true)]] };
  }
  i += '.match'.length;
  const selectors = [];
  for (;;) {
    ws();
    if (text[i] !== '$') break;
    const name = NAME.exec(text.slice(i + 1))[0];
    selectors.push([name, inputs.get(name)]);
    i += 1 + name.length;
  }
  const variants = [];
  for (;;) {
    ws();
    if (i >= text.length) break;
    const keys = [];
    while (!text.startsWith('{{', i)) {
      if (text[i] === '*') {
        keys.push(null);
        i++;
      } else if (text[i] === '|') {
        let key = '';
        for (i++; text[i] !== '|'; i++) key += text[i] === '\\' ? text[++i] : text[i];
        keys.push(key);
        i++;
      } else {
        const key = /^[A-Za-z0-9_.+-]+/.exec(text.slice(i))[0];
        keys.push(key);
        i += key.length;
      }
      ws();
    }
    i += 2;
    variants.push([keys, pattern(true)]);
  }
  return { selectors, variants };
}
const CATEGORY = { z: 'zero', o: 'one', t: 'two', f: 'few', m: 'many', x: 'other' };
const NUMBER = /^-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][-+]?[0-9]+)?$/;
/** A placeholder's value as a number, as Rust's `str::parse::<f64>` reads the `toString` of one; NaN otherwise. */
const numeric = value => (value === '' || value.trim() !== value ? NaN : Number(value));
/** plan/src/strings.rs `plural_category`: by the table's plural data, an integer's letter (0–199, else a nonzero
 * multiple of a million, else 100 plus its last two digits); `other` otherwise. */
function category(value, plurals) {
  const n = Math.abs(numeric(value));
  if (plurals.length !== 201 || !Number.isInteger(n) || n >= 2 ** 53) return 'other';
  return CATEGORY[plurals[n < 200 ? n : n % 1e6 === 0 ? 200 : 100 + (n % 100)]] ?? 'other';
}
/** Whether rank `a` is better than `b`: the first selector that differs decides. */
const better = (a, b) => {
  for (let k = 0; k < a.length; k++) if (a[k] !== b[k]) return a[k] < b[k];
  return false;
};
/** MF2's best variant: each selector's exact key (0), its plural category (1), `*` (2), the first selector first. */
function chosen(message, at, plurals) {
  const values = message.selectors.map(([name, number]) => [at(name), number]);
  let best = null,
    bestRank = null;
  for (const [keys, pieces] of message.variants) {
    const rank = [];
    for (let k = 0; k < keys.length; k++) {
      const key = keys[k],
        [value, number] = values[k];
      if (key === null) rank.push(2);
      else if (value == null) break;
      else if (!number) {
        if (key === String(value)) rank.push(0);
        else break;
      } else if (NUMBER.test(key) && Number(key) === numeric(String(value))) rank.push(0);
      else if (key === category(String(value), plurals)) rank.push(1);
      else break;
    }
    if (rank.length < keys.length) continue;
    if (!bestRank || better(rank, bestRank)) {
      best = pieces;
      bestRank = rank;
    }
  }
  return best ?? message.variants[0][1];
}
/** The resolved table sets the document's `lang` and `dir` (LLP 1060, ruled). */
let LocaleSlot = null;
/** `exactTime.resolvedLocale`: the table the strings read, "" with none (runner/src/runner/time.rs). */
export const resolvedLocale = () => resolvedLanguage()?.[0] ?? '';
/** The resolved table's `[lang, dir]`, which a rendered page carries (render.mjs), or null with no table. */
export const resolvedLanguage = () => {
  const t = LocaleSlot && (table(LocaleSlot()) ?? Texts[0]);
  return t ? [t[0], t[1] ? 'rtl' : 'ltr'] : null;
};
export function language(slot) {
  LocaleSlot = slot;
  // Set the locale slot and refresh exactTime in one commit, as the host's first set_place does
  commit(() => {
    W(slot, locale());
    for (const r of Resources) if (r.source === 'exactTime') R(r);
  }, 'place');
  if (typeof document !== 'object' || !document.documentElement) return;
  effect(() => {
    [document.documentElement.lang, document.documentElement.dir] = resolvedLanguage();
  });
}
