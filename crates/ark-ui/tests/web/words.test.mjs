// ARK's Spanish table never goes stale: what it holds is written in the page, and what the page
// asks `t` for is in it.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { WORDS } from "../../web/js/words.js";

const js = new URL("../../web/js/", import.meta.url);
const code = readdirSync(js).filter((f) => f.endsWith(".js") && f !== "words.js").map((f) => readFileSync(new URL(f, js), "utf8")).join("\n");

test("every Spanish word is one the page says", () => {
  assert.deepEqual(Object.keys(WORDS.es).filter((key) => ![`"${key}"`, `'${key}'`].some((said) => code.includes(said))), []);
});

test("every word the page says through t has its Spanish", () => {
  const said = [...code.matchAll(/\bt\("((?:[^"\\]|\\.)*)"/g)].map((m) => m[1]);
  assert.ok(said.length > 100, "the calls are found");
  assert.deepEqual(said.filter((key) => !Object.hasOwn(WORDS.es, key)), []);
});
