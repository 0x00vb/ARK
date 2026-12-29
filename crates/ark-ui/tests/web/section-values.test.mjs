// What a person types in a section is what is kept, to the last cent.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { test } from "node:test";

/// The module as a person with this language has it.
async function as(locale) {
  const real = Intl.NumberFormat;
  Intl.NumberFormat = function (given, how) { return new real(given || locale, how); };
  try { return await import(`../../web/js/section-values.js?${locale}`); } finally { Intl.NumberFormat = real; }
}
const en = await as("en-US"), es = await as("es-AR"), ar = await as("ar-EG");
const money = (currency = "USD") => ({ id: "m", label: "Amount", kind: "money", currency });
const number = { id: "n", label: "Count", kind: "number" };
const by = { decimals: { USD: 2, CLP: 0, IQD: 3 } };

test("an amount is read as its language writes it", () => {
  const cases = [
    [en, "1,234.50", 123450], [es, "1.234,50", 123450], [en, "1234.5", 123450], [es, "1234,5", 123450],
    [es, "1.500", 150000], [en, "1,500", 150000], [es, "12.5", 1250], [en, "12,5", 1250],
    [en, "-3", -300], [es, "$ 5", null], [en, "0.10", 10], [en, ".5", 50],
    [en, "1,234,567.89", 123456789], [es, "1.234.567", 123456700], [en, "90071992547409.91", 9007199254740991],
  ];
  for (const [who, typed, units] of cases) {
    const got = who.parse(money(), typed, by);
    assert.deepEqual(got.value?.money ?? null, units, typed);
  }
});

test("numbers are those of the computer's country, in Latin digits, whatever the language of the page", async () => {
  const at = async (region) => {
    globalThis.document = { documentElement: { dataset: { region } } };
    try { const { NUMBERS } = await import(`../../web/js/numbers.js?${region}`); return new Intl.NumberFormat(NUMBERS, { minimumFractionDigits: 2 }).format(1234567.5); } finally { delete globalThis.document; }
  };
  assert.equal(await at("AR"), "1.234.567,50");
  assert.equal(await at("US"), "1,234,567.50");
  assert.equal(await at("IN"), "12,34,567.50");
  assert.match(await at("EG"), /^[\d.,]+$/);
  assert.equal(await at("<!--ark:region-->"), await at(""));
});

test("what is typed and shown in a section follows the computer's country", () => {
  const run = (region) => execFileSync(process.execPath, ["--input-type=module", "-e", `
    globalThis.document = { documentElement: { dataset: { region: ${JSON.stringify(region)} } } };
    const { parse, show } = await import(${JSON.stringify(new URL("../../web/js/section-values.js", import.meta.url).href)});
    const field = { id: "m", label: "Amount", kind: "money", currency: "ARS" }, by = { decimals: { ARS: 2 } };
    console.log(JSON.stringify([parse(field, "4.500", by).value.money, show(field, { money: 450050 }, by)]));`], { encoding: "utf8", env: { ...process.env, LC_ALL: "en_US.UTF-8" } }).trim();
  assert.equal(run("AR"), JSON.stringify([450000, "4.500,50"]));
  assert.equal(run("US"), JSON.stringify([450, "4,500.50"]));
});

test("the sign goes before the currency", () => {
  assert.equal(en.showWhole(money(), { money: -5 }, by), "-$ 0.05");
  assert.equal(en.showWhole(money(), { money: 5 }, by), "$ 0.05");
});

test("two currencies never share a mark", () => {
  for (const who of [en, es]) assert.notEqual(who.mark("USD"), who.mark("ARS"));
});

test("an amount in Arabic digits reads back as it is shown", () => {
  for (const units of [0, 123450, -123450, 150000, 1400000025]) {
    const shown = ar.show(money(), { money: units }, by);
    assert.equal(ar.parse(money(), shown, by).value?.money, units, shown);
  }
  assert.equal(ar.parse(money(), "١٫٥٠", by).value.money, 150);
  assert.equal(ar.parse({ ...money("IQD") }, "١٫٥٠٠", by).value.money, 1500);
});

test("what is not that amount is refused, not guessed", () => {
  for (const typed of ["1.234", "abc", "1,2,3", "12,34,5", "1.2.3", "--4", "90071992547409.92"]) {
    const got = en.parse(money(), typed, by);
    assert.ok(got.wrong, typed);
  }
  assert.equal(en.parse(money("CLP"), "10.5", by).wrong, "No decimals");
  assert.equal(en.parse(money("IQD"), "1.234", by).value.money, 1234);
});

test("what is shown reads back the same", () => {
  for (const who of [en, es]) for (const units of [0, 5, -5, 100, 123456789, -99999999999999]) {
    const text = who.show(money(), { money: units }, by);
    assert.equal(who.parse(money(), text, by).value.money, units, text);
  }
  for (const who of [en, es]) for (const held of ["0", "-1.5", "1234567.0001", "99999999999999.9999"]) {
    assert.equal(who.parse(number, who.show(number, { number: held })).value.number, held);
  }
  assert.equal(es.show(money(), { money: 123450 }, by), "1.234,50");
});

test("an empty field clears its value, and a day is that day everywhere", () => {
  assert.deepEqual(en.parse(money(), "  "), { value: null });
  assert.match(en.show({ kind: "date" }, { date: "2020-03-01" }), /1/);
});

test("an amount with no cents is short where it is asked to be, and a number alone is named", () => {
  const price = { id: "p", label: "Price", kind: "money", currency: "USD" }, stock = { id: "s", label: "Stock", kind: "number" };
  assert.equal(en.show(price, { money: 150000 }, { short: true }), "1,500");
  assert.equal(en.show(price, { money: 150050 }, { short: true }), "1,500.50");
  assert.equal(en.show(price, { money: 150000 }), "1,500.00");
  assert.equal(en.showNamed(stock, { number: "0" }), "Stock 0");
  assert.match(en.showNamed(price, { money: -90000 }), /^[-−]\$ 900$/);
});

test("one file is sent as a text, as an older ARK reads it, and several as a list", async () => {
  const { filesOf, mergedFiles, parse, show } = await import("../../web/js/section-values.js");
  const field = { id: "p", label: "Photos", kind: "file" };
  assert.deepEqual(parse(field, []), { value: null });
  assert.deepEqual(parse(field, ["a.jpg"]), { value: { file: "a.jpg" } });
  assert.deepEqual(parse(field, ["b.jpg", "a.jpg"]), { value: { file: ["b.jpg", "a.jpg"] } });
  assert.deepEqual(filesOf("a.jpg"), ["a.jpg"]);
  assert.equal(show(field, { file: "shop/a.jpg" }), "a.jpg");
  assert.equal(show(field, { file: ["a.jpg", "b.jpg", "c.jpg"] }), "3");
  // Two windows order the same photos: the other order shows, and the new photo stays.
  assert.deepEqual(mergedFiles(["a", "b", "c"], ["b", "a", "c", "new"], ["c", "b", "a"]), ["c", "b", "a", "new"]);
  // One ordered them and the other only added: the order stays.
  assert.deepEqual(mergedFiles(["a", "b", "c"], ["c", "a", "b"], ["a", "b", "c", "d"]), ["c", "a", "b", "d"]);
  // What either took out stays out.
  assert.deepEqual(mergedFiles(["a", "b", "c"], ["b", "c"], ["a", "c", "x"]), ["c", "x"]);
});
