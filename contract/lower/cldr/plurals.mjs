// Writes plurals.json: each locale's cardinal plural categories, as the pinned
// Bun's `Intl.PluralRules` (ICU 78.1, CLDR 48) selects them, for the compiler
// to bake into a plan whose strings select on a number (`.input {$n :number}`).
//
//   bun contract/lower/cldr/plurals.mjs
//
// A locale's data is the category letters (plan/src/strings.rs `CATEGORIES`)
// of 0–199, then that of a nonzero multiple of a million; another integer of
// 200 or more takes the letter of 100 plus its last two digits. A locale whose
// categories the probes find otherwise fails by name and is left out, so its
// numbers select `other`. The locales are formats.json's.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const CATEGORY = { zero: "z", one: "o", two: "t", few: "f", many: "m", other: "x" };

if (process.versions.icu !== "78.1") throw new Error(`ICU ${process.versions.icu}: the data is ICU 78.1's (package.json's Bun)`);

const probes = [];
for (let n = 200; n < 20000; n++) probes.push(n);
for (let n = 20000; n < 1e7; n += 1000) probes.push(n);
for (let k = 1; k <= 1000; k++) probes.push(k * 1e6);
for (let n = 20000; n < 1e9; n += 99991) probes.push(n);
probes.push(1e9, 1e12, 1e15, 2 ** 53 - 1);

const locales = Object.keys(JSON.parse(readFileSync(resolve(HERE, "formats.json"), "utf8")).locales);
const tables = [], index = {}, refused = [];
for (const l of locales) {
  const pr = new Intl.PluralRules(l);
  let data = "";
  for (let n = 0; n < 200; n++) data += CATEGORY[pr.select(n)];
  data += CATEGORY[pr.select(1e6)];
  const at = (n) => (n < 200 ? data[n] : n % 1e6 === 0 ? data[200] : data[100 + (n % 100)]);
  const miss = probes.find((n) => CATEGORY[pr.select(n)] !== at(n));
  if (miss !== undefined) {
    refused.push(l);
    console.error(`${l}: ${miss} is ${pr.select(miss)}, which the data does not say`);
    continue;
  }
  if (!tables.includes(data)) tables.push(data);
  index[l] = tables.indexOf(data);
}
const about = "Written by plurals.mjs from Bun 1.4.2's Intl.PluralRules (ICU 78.1, CLDR 48); do not edit. A locale names its index in tables.";
writeFileSync(resolve(HERE, "plurals.json"), JSON.stringify({ _about: about, refused, tables, locales: index }) + "\n");
console.log(`${Object.keys(index).length} locales, ${tables.length} tables, refused: ${refused.join(", ") || "none"}`);
