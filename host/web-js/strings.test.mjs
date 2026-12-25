// strings.js's `t` against runner/tests/it/messages.json, which the runner's fill is held to (messages.rs beside it),
// and the plural data the compiler bakes (contract/lower/cldr/plurals.json) against Bun's Intl.PluralRules.
import { test, expect, mock } from 'bun:test';
import { readFileSync } from 'node:fs';

mock.module('./rt.js', () => ({ commit: () => {}, effect: () => {}, W: () => {}, R: () => {} }));
mock.module('./navigation.js', () => ({ reportPlace: () => 'en\0UTC' }));
mock.module('./resources.js', () => ({ Resources: [] }));
mock.module('./shape.js', () => ({ Refusal: Error }));
const { strings, text } = await import('./strings.js');
const read = (path) => JSON.parse(readFileSync(new URL(path, import.meta.url), 'utf8'));
const { rows } = read('../../runner/tests/it/messages.json');
const plurals = read('../../contract/lower/cldr/plurals.json');
const data = (locale) => plurals.tables[plurals.locales[locale]] ?? '';

test('every message fills as the runner fills it', () => {
  const wrong = [];
  rows.forEach(([locale, message, values, want], i) => {
    strings([[locale, 0, { k: message }, data(locale)]]);
    const got = text(locale, 'k', Object.entries(values).flat()).join('');
    if (got !== want) wrong.push(`${i}: ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
  });
  expect(wrong).toEqual([]);
});

test('a key a table lacks reads the base with the base\'s plural data', () => {
  const message = '.input {$n :number} .match $n one {{one}} * {{other}}';
  strings([['en', 0, { k: message }, data('en')], ['fr', 0, {}, data('fr')]]);
  expect(text('fr', 'k', ['n', '0']).join('')).toBe('other');
});

test('the plural data is Intl\'s for every locale it lists', () => {
  const wrong = [];
  const message = '.input {$n :number} .match $n zero {{zero}} one {{one}} two {{two}} few {{few}} many {{many}} * {{other}}';
  const probes = [...Array(260).keys(), 1000, 1001, 10101, 123456, 1e6, 2e6, 1000001, 1e9, 1.5, 0.5];
  for (const locale of Object.keys(plurals.locales)) {
    strings([[locale, 0, { k: message }, data(locale)]]);
    const rules = new Intl.PluralRules(locale);
    for (const n of probes) {
      const want = Number.isInteger(n) ? rules.select(n) : 'other';
      const got = text(locale, 'k', ['n', String(n)]).join('');
      if (got !== want) wrong.push(`${locale} ${n}: ${got}, Intl ${want}`);
    }
  }
  expect(wrong.slice(0, 10)).toEqual([]);
});
