// A file's size is written the person's way, in the unit that fits it.
import assert from "node:assert/strict";
import { test } from "node:test";

/// The module as a person with this language has it.
async function as(locale) {
  const real = Intl.NumberFormat;
  Intl.NumberFormat = function (given, how) { return new real(given || locale, how); };
  try { return await import(`../../web/js/dom.js?${locale}`); } finally { Intl.NumberFormat = real; }
}

test("a size steps through B, KB, MB and GB with the language's decimal mark", async () => {
  const sizes = [0, 1023, 1024, 1536, 1024 ** 2 * 1.5, 1024 ** 3 * 2.25];
  assert.deepEqual(sizes.map((await as("en-US")).bytes), ["0 B", "1,023 B", "1 KB", "1.5 KB", "1.5 MB", "2.3 GB"]);
  assert.deepEqual(sizes.map((await as("es-AR")).bytes), ["0 B", "1.023 B", "1 KB", "1,5 KB", "1,5 MB", "2,3 GB"]);
});
