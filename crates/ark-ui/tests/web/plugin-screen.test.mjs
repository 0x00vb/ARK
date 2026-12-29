// What a plugin describes, drawn: as a person at a counter uses it, and as hostile code sends it.

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import http from "node:http";
import { createRequire } from "node:module";
import { after, before, beforeEach, test } from "node:test";

// `ARK_UI_BROWSER=chromium` uses the engine behind WebView2 on Windows.
const engine = createRequire(import.meta.url)("playwright-core")[process.env.ARK_UI_BROWSER || "webkit"];
const web = new URL("../../web/", import.meta.url);
let browser, server, page, here;

before(async () => {
  server = http.createServer(async (request, answer) => {
    const path = request.url.slice(1);
    const type = path.endsWith(".css") ? "text/css" : path.endsWith(".js") ? "text/javascript" : "text/html";
    answer.writeHead(200, { "content-type": type });
    answer.end(path ? await readFile(new URL(path, web)).catch(() => "") : `<!doctype html><link rel="stylesheet" href="/app.css"><body><button id="out">out</button><div class="pl-screen"></div>`);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  here = `http://127.0.0.1:${server.address().port}/`;
  browser = await engine.launch({ headless: true });
});
after(async () => { await browser?.close(); server.close(); });
beforeEach(async () => {
  await page?.close();
  page = await browser.newPage({ locale: "en-US" });
  await page.goto(here);
  await page.evaluate(async () => {
    const { pluginScreen } = await import("/js/plugin-screen.js");
    window.events = [];
    // The files of the rows, as the runtime would answer them.
    const png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    window.kept = { held: {}, asked: [], puts: [], rev: 1 };
    const api = { openFile: (path) => events.push({ file: path }), call: async (method, input) => (method === "file_media" ? { media_type: "image/png", data: png } : { entries: [], path: input?.path }) };
    const files = {
      ark: {
        toast: (words, { action } = {}) => { kept.said = words; kept.undo = action?.run; },
        popover: (anchor, children) => { const el = document.createElement("div"); el.className = "popover open"; el.append(...children); el.close = () => el.remove(); el.style.cssText = "top:8px;left:8px"; document.body.append(el); return el; },
      },
      held: async (row) => { kept.asked.push(row); if (window.heldFails) { window.heldFails--; throw new Error("away"); } window.api_?.(api); window.api_ = null; return { files: [...(kept.held[row] || [])], rev: kept.rev, edit: true, api: window.noApi && window.noApi-- ? null : api }; },
      put: async (row, rev, field, list) => {
        if (window.putFails) { window.putFails--; throw new Error("away"); }
        if (rev !== kept.rev) throw Object.assign(new Error("stale"), { refused: { code: "stale" } });
        kept.puts.push([row, field, list]); kept.held[row] = list; kept.rev++;
      },
    };
    window.screen_ = pluginScreen(document.querySelector(".pl-screen"), { files, decimals: { USD: 2 }, event: (e) => { events.push(e); window.answer?.(e); }, open: (role) => events.push({ open: role }) });
    window.draw = (body) => { try { screen_.draw({ body }); return "drawn"; } catch (e) { return e.constructor.name; } };
  });
});

/// A desk that lends things: a code, the lines, and what it adds up to.
const desk = (lines = [], code = {}) => [{ is: "row", key: "all", of: [
  { is: "column", key: "left", of: [
    { is: "field", key: "code", label: "Scan or type", inside: true, kind: "text", value: { text: "" }, focus: true, empties: true, ...code },
    { is: "list", key: "lines", label: "Lines", remove: true, empty: "Scan something", columns: [
      { key: "name", label: "Name", kind: "text" }, { key: "many", label: "Many", kind: "number", edit: true }, { key: "fee", label: "Fee", kind: "money", currency: "USD" }],
      rows: lines.map(([id, many, wrong]) => ({ id, wrong, values: { name: { text: id }, many: { number: String(many) }, fee: { money: many * 150 } } })) }] },
  { is: "column", key: "right", side: true, of: [
    { is: "total", key: "sum", label: "Total", kind: "money", currency: "USD", value: { money: lines.reduce((sum, [, many]) => sum + many * 150, 0) } },
    { is: "choice", key: "how", label: "How", options: [{ id: "a", label: "Now", tone: "good" }, { id: "b", label: "Later" }], value: "a" },
    { is: "button", key: "go", text: "Lend", main: true, off: !lines.length }] }] }];
const draw = (body) => page.evaluate((body) => draw(body), body);
const events = () => page.evaluate(() => events.splice(0));
const focused = () => page.evaluate(() => { const at = document.activeElement; return at.closest(".sect-row")?.dataset.row || at.getAttribute("aria-label") || at.id || at.tagName; });

test("two hundred scans in a row: none lost, none twice, and the focus stays", async () => {
  await page.evaluate((empty) => {
    const got = [];
    window.got = got;
    draw(empty);
    // The code answers late and in order, as one that asks the runtime does.
    window.answer = (e) => { if (e.on === "enter") setTimeout(() => { got.push(e.value.text); draw(empty); }, 15); };
  }, desk());
  assert.equal(await page.evaluate(() => document.activeElement.tagName), "TEXTAREA");
  for (let i = 0; i < 200; i++) { await page.keyboard.type(`c${i}`); await page.keyboard.press("Enter"); }
  await page.waitForFunction(() => got.length === 200);
  assert.deepEqual(await page.evaluate(() => got), Array.from({ length: 200 }, (_, i) => `c${i}`));
  assert.equal(await page.evaluate(() => document.activeElement.tagName), "TEXTAREA");
});

test("a code that is not there stays selected, so the next scan replaces it", async () => {
  await draw(desk());
  await page.keyboard.type("nope");
  await page.keyboard.press("Enter");
  await draw(desk([], { value: { text: "nope" }, wrong: "Not found" }));
  assert.equal(await page.getByRole("alert").first().textContent(), "Not found");
  await page.keyboard.type("yes");
  await page.keyboard.press("Enter");
  assert.deepEqual((await events()).map((e) => e.value.text), ["nope", "yes"]);
});

test("a quantity is told once, when it is done, and the focus goes back to the code", async () => {
  await draw(desk([["Lamp", 1], ["Rope", 2]]));
  const many = page.locator('[data-row="Lamp"] input');
  await many.fill("12");
  assert.deepEqual(await events(), [], "not a key at a time");
  await draw(desk([["Lamp", 1], ["Rope", 3]]));
  assert.equal(await many.inputValue(), "12", "what is being typed stays");
  await many.press("Enter");
  assert.deepEqual(await events(), [{ on: "change", key: "lines", row: "Lamp", column: "many", value: { number: "12" } }]);
  await draw(desk([["Lamp", 12], ["Rope", 3]]));
  assert.equal(await page.evaluate(() => document.activeElement.tagName), "TEXTAREA");
  assert.equal(await page.locator(".pl-value").textContent(), "$ 22.50");

  await many.fill("7");
  await many.press("Escape");
  assert.equal(await many.inputValue(), "12");
  await many.press("ArrowDown");
  assert.equal(await focused(), "Rope");
  await page.keyboard.type("5");
  await page.locator("#out").focus();
  assert.deepEqual((await events()).map((e) => e.value), [{ number: "5" }], "leaving it is being done");
  await draw(desk([["Lamp", 12], ["Rope", 5]]));
  assert.equal(await focused(), "out", "who went elsewhere stays there");
});

test("a button waits for the code, a line is taken out, a choice is told", async () => {
  await draw(desk([["Lamp", 1, "Only 0 left"]]));
  const go = page.getByRole("button", { name: "Lend" });
  await go.click();
  assert.ok(await go.isDisabled());
  await draw(desk([["Lamp", 1]]));
  assert.ok(await go.isEnabled());
  await page.getByRole("button", { name: "Later" }).click();
  await page.getByRole("button", { name: "Remove Lamp" }).click();
  assert.deepEqual(await events(), [{ on: "press", key: "go" }, { on: "change", key: "how", value: { choice: "b" } }, { on: "remove", key: "lines", row: "Lamp" }]);
  await draw(desk());
  assert.equal(await page.locator(".pl-empty").textContent(), "Scan something");
});

test("a choice takes an id, or what its event gave", async () => {
  const choice = (value) => [{ is: "choice", key: "how", label: "How", options: [{ id: "a", label: "Now" }, { id: "b", label: "Later" }], value }];
  const pressed = () => page.locator('.pl-screen [aria-pressed="true"]').allTextContents();
  assert.equal(await draw(choice("a")), "drawn");
  assert.deepEqual(await pressed(), ["Now"]);
  await page.getByRole("button", { name: "Later" }).click();
  const [{ value }] = await events();
  assert.equal(await draw(choice(value)), "drawn");
  assert.deepEqual(await pressed(), ["Later"]);
  assert.equal(await draw(choice(null)), "drawn");
  assert.deepEqual(await pressed(), []);
  for (const wrong of [{ text: "a" }, { choice: 1 }, ["a"], 1]) assert.equal(await draw(choice(wrong)), "Unreadable");
});

test("what is not a component is refused whole, and the screen stays", async () => {
  await draw(desk([["Lamp", 1]]));
  const before = await page.locator(".pl-screen").innerHTML();
  const one = (node) => [{ key: "x", ...node }];
  let deep = { is: "column", key: "d", of: [] };
  for (let i = 0; i < 9; i++) deep = { is: "column", key: `d${i}`, of: [deep] };
  for (const body of [
    null, "text", [null], one({ is: "html", text: "<b>" }), one({ is: "constructor" }), one({ is: "__proto__" }), one({ is: "text", text: { toString: "x" } }),
    one({ is: "text", text: "a", as: "script" }), one({ is: "text", text: "a".repeat(5000) }), [deep],
    one({ is: "field", label: "a", kind: "file" }), one({ is: "field", label: "a", kind: "password" }), one({ is: "field", label: "a", kind: "money" }), one({ is: "field", label: "a", kind: "money", currency: "USD", value: { money: 1.5 } }),
    one({ is: "total", label: "a", kind: "number", value: { number: "1e999" } }), one({ is: "field", label: "a", kind: "date", value: { date: "2026-99-99" } }),
    Array.from({ length: 5 }, (_, l) => ({ is: "list", key: `${l}`, columns: [], rows: Array.from({ length: 450 }, (_, i) => ({ id: `${i}` })) })),
    [{ is: "text", key: "k", text: "a" }, { is: "text", key: "k", text: "b" }], Array.from({ length: 2001 }, (_, i) => ({ is: "text", key: `${i}`, text: "" })),
  ]) assert.equal(await draw(body), "Unreadable", JSON.stringify(body)?.slice(0, 80));
  assert.equal(await page.locator(".pl-screen").innerHTML(), before);
});

test("text is text, and nothing it says becomes an attribute, a style or an address", async () => {
  const bad = `"><img src=x onerror=alert(1)><a href="http://x">`;
  assert.equal(await draw([
    { is: "text", key: "a", text: bad, style: "position:fixed", class: "sidebar", onclick: "x", html: bad },
    { is: "button", key: "b", text: bad }, { is: "field", key: bad.slice(0, 40), label: bad, kind: "text", value: { text: bad } },
    { is: "list", key: "l", remove: true, columns: [{ key: "c", label: bad, kind: "text" }], rows: [{ id: bad, values: { c: { text: bad } } }] }]), "drawn");
  assert.equal(await page.locator(".pl-screen :is(img, a, script, iframe, [style*=fixed], [onclick], [href], [src])").count(), 0);
  assert.equal(await page.locator(".pl-screen .sidebar").count(), 0);
});

for (const [name, size, scheme] of [["light", { width: 900, height: 560 }, "light"], ["dark", { width: 900, height: 560 }, "dark"], ["narrow", { width: 390, height: 700 }, "light"]]) test(`it fits: ${name}`, async () => {
  await page.setViewportSize(size);
  await page.evaluate((scheme) => { document.documentElement.dataset.theme = scheme; document.body.style.cssText = "display:flex;flex-direction:column;height:100vh;margin:0"; document.querySelector("#out").remove(); }, scheme);
  await draw(desk([["A lamp with a very long name that does not fit in one line", 1], ["Rope", 20, "Only 4 left"], ["Tent", 3]]));
  assert.ok(await page.evaluate(() => document.querySelector(".pl-screen").scrollWidth <= innerWidth));
  const go = await page.getByRole("button", { name: "Lend" }).boundingBox();
  assert.ok(go.y + go.height <= size.height, "the main button is in sight");
  if (name === "narrow") assert.ok(go.y + go.height > size.height - 40, "and at the bottom, where the thumb is");
  assert.equal(await page.getByRole("textbox", { name: "Scan or type" }).getAttribute("placeholder"), "Scan or type");
  assert.equal(await page.locator(".pl-screen .sect-dot").count(), 1, "a mark only where the code gives it a meaning");
  if (process.env.ARK_UI_SHOTS) await page.screenshot({ path: `${process.env.ARK_UI_SHOTS}/plugin-screen-${name}.png` });
});

test("a list keeps to its place at every width, with few columns or many", async () => {
  for (const columns of [4, 5, 8]) {
    const kinds = ["text", "number", "money", "money", "date", "number", "money", "text"].slice(0, columns);
    const of = { text: { text: "Cable, by the metre" }, number: { number: "12" }, money: { money: 1250000 }, date: { date: "2026-12-28" } };
    const body = desk([]);
    Object.assign(body[0].of[0].of[1], { columns: kinds.map((kind, i) => ({ key: `c${i}`, label: `C${i}`, kind, edit: i === 1, ...(kind === "money" ? { currency: "USD" } : {}) })), rows: [{ id: "a", values: Object.fromEntries(kinds.map((kind, i) => [`c${i}`, of[kind]])) }] });
    await page.setViewportSize({ width: 1300, height: 700 });
    assert.equal(await draw(body), "drawn");
    for (let width = 320; width <= 1300; width += 20) {
      await page.setViewportSize({ width, height: 700 });
      const wrong = await page.evaluate(() => {
        const box = (e) => e.getBoundingClientRect(), list = box(document.querySelector(".pl-list")), row = document.querySelector(".pl-list .sect-row");
        const cells = [...row.children].filter((c) => box(c).width), first = box(row.firstElementChild), x = box(row.querySelector(".pl-remove"));
        return { out: cells.filter((c) => box(c).right > list.right + 1 || box(c).left < list.left - 1).length, cut: cells.filter((c) => c.matches(".sect-cell:first-child, .sect-cell:not([data-kind=text])") && c.scrollWidth > c.clientWidth + 1).length, away: x.top > first.bottom || x.bottom < first.top };
      });
      assert.deepEqual(wrong, { out: 0, cut: 0, away: false }, `${columns} columns at ${width}`);
    }
  }
});

test("the tabs of a plugin and its menu stay on one line", async () => {
  await page.evaluate(() => {
    document.body.innerHTML = `<div class="pl-page"><div class="sect-head pl-head"><div class="pl-tabs">${["Sell", "Products", "Sales", "Clients", "Shop"].map((name) => `<button class="pl-tab-btn">${name}</button>`).join("")}</div><button class="icon-btn" id="menu">x</button></div></div>`;
  });
  for (const width of [320, 390, 640, 1180]) {
    await page.setViewportSize({ width, height: 700 });
    const at = await page.evaluate(() => { const box = (s) => document.querySelector(s).getBoundingClientRect(); return { apart: Math.abs(box("#menu").top + box("#menu").height / 2 - box(".pl-tabs").top - box(".pl-tabs").height / 2), out: box("#menu").right > innerWidth, over: box(".pl-tabs").right > box("#menu").left }; });
    assert.deepEqual(at, { apart: 0, out: false, over: false }, String(width));
  }
});

test("a list with no room for its columns names each value, and lines up with the rest where it has room", async () => {
  const kinds = [["name", "Product"], ["code", "Code"], ["price", "Price", "money"], ["left", "Stock", "number"], ["many", "Quantity", "number"]];
  const body = [
    { is: "list", key: "all", columns: kinds.map(([key, label, kind = "text"]) => ({ key, label, kind, edit: key === "many", ...(kind === "money" ? { currency: "USD" } : {}) })),
      rows: ["Wall light", "Floor lamp"].map((name, i) => ({ id: `r${i}`, values: { name: { text: name }, code: { text: `004${i}` }, price: { money: 2230050 }, left: { number: "4" }, many: { number: "0" } } })) },
    { is: "total", key: "sum", label: "Total", kind: "money", currency: "USD", value: { money: 0 } }];
  await page.setViewportSize({ width: 900, height: 600 });
  await draw(body);
  const named = () => page.locator(".sect-row").first().locator("[data-name]:not(:first-child)").evaluateAll((all) => all.filter((c) => getComputedStyle(c, "::before").display !== "none").map((c) => c.dataset.name));
  assert.deepEqual(await named(), [], "the headings say it");
  const ends = await page.evaluate(() => [".sect-heads .sect-cell:first-child", ".pl-total .pl-label"].map((s) => Math.round(document.querySelector(s).getBoundingClientRect().left)).concat([".sect-heads .sect-cell:last-child", ".pl-value"].map((s) => Math.round(document.querySelector(s).getBoundingClientRect().right))));
  assert.equal(ends[0], ends[1]);
  assert.equal(ends[2], ends[3]);
  await page.setViewportSize({ width: 390, height: 600 });
  assert.deepEqual(await named(), ["Code", "Price", "Stock", "Quantity"]);
  if (process.env.ARK_UI_SHOTS) await page.screenshot({ path: `${process.env.ARK_UI_SHOTS}/plugin-list-390.png` });
});

test("only a press prints: the paper alone, black on white in the dark, on a roll and on a page", async () => {
  const lines = Array.from({ length: 3 }, (_, i) => ({ id: `l${i}`, values: { name: { text: `A lamp with a long name ${i}` }, many: { number: "2" }, fee: { money: 123450 } } }));
  const paper = { name: "Loan 128", body: [
    { is: "text", key: "who", as: "title", text: "The corner" }, { is: "text", key: "where", as: "quiet", text: "12 Main Street" },
    { is: "list", key: "lines", label: "Lines", columns: [{ key: "name", label: "Name" }, { key: "many", label: "Many", kind: "number" }, { key: "fee", label: "Fee", kind: "money", currency: "USD" }], rows: lines },
    { is: "total", key: "sum", label: "Total", kind: "money", currency: "USD", value: { money: 370350 } }] };
  const screen = (print) => [{ is: "text", key: "who", text: "On the screen" }, { is: "button", key: "print", text: "Print", print }];
  await page.evaluate(() => {
    document.documentElement.dataset.theme = "dark"; document.title = "ARK";
    window.printed = []; window.print = () => { printed.push(document.title); };
  });
  assert.equal(await draw(screen(paper)), "drawn");
  assert.deepEqual(await page.evaluate(() => printed), [], "drawing prints nothing");
  await page.getByRole("button", { name: "Print" }).click();
  await page.getByRole("button", { name: "Print" }).click();
  assert.deepEqual(await page.evaluate(() => [printed, document.title, document.querySelectorAll(".pl-paper").length]), [["Loan 128", "Loan 128"], "ARK", 1]);
  assert.deepEqual(await events(), [], "the code does not hear it");
  assert.equal(await page.locator(".pl-paper").isVisible(), false);
  await page.emulateMedia({ media: "print" });
  assert.equal(await page.locator(".pl-screen").isVisible(), false);
  for (const width of [272, 720]) {
    await page.setViewportSize({ width, height: 600 });
    const seen = await page.evaluate(() => ({ wide: document.documentElement.scrollWidth, cut: [...document.querySelectorAll(".pl-paper .sect-row > .sect-cell")].filter((c) => c.scrollWidth > c.clientWidth + 1).length, ink: getComputedStyle(document.querySelector(".pl-paper .pl-value")).color, ground: [document.documentElement, document.querySelector(".pl-paper .sect-heads")].map((e) => getComputedStyle(e).backgroundColor) }));
    assert.deepEqual(seen, { wide: width, cut: 0, ink: "rgb(0, 0, 0)", ground: ["rgb(255, 255, 255)", "rgba(0, 0, 0, 0)"] }, "white, and nothing of its own under the headings");
    if (process.env.ARK_UI_SHOTS) await page.screenshot({ path: `${process.env.ARK_UI_SHOTS}/paper-${width}.png` });
  }
  for (const wrong of [{ name: "A", body: [{ is: "field", key: "a", label: "A" }] }, { name: "A", body: [{ is: "button", key: "a", text: "A" }] }, { name: 3, body: [] }, { name: "A" }]) assert.equal(await draw(screen(wrong)), "Unreadable");
});

test("a field is heard while it is typed, and once when it is left; a button opens a list", async () => {
  const paid = () => [{ is: "field", key: "paid", label: "Paid", kind: "money", currency: "USD", value: null }, { is: "button", key: "go", text: "Items", open: "items" }];
  await draw(paid());
  const field = page.getByRole("textbox", { name: "Paid" });
  await field.pressSequentially("200");
  await page.waitForFunction(() => events.length);
  assert.deepEqual(await events(), [{ on: "typing", key: "paid", value: { money: 20000 } }]);
  await draw(paid());
  assert.equal(await field.inputValue(), "200", "what is typed stays");
  await field.pressSequentially("0");
  await field.press("Escape");
  assert.deepEqual((await events()).at(-1), { on: "typing", key: "paid", value: null }, "and what is taken back is said");
  await field.fill("5");
  await field.press("Tab");
  await page.waitForTimeout(200);
  assert.deepEqual(await events(), [{ on: "change", key: "paid", value: { money: 500 } }], "leaving it says it once");
  await page.getByRole("button", { name: "Items" }).click();
  assert.deepEqual(await events(), [{ open: "items" }]);
});

test("the main button is ready as soon as the last field has its words", async () => {
  await page.evaluate(() => {
    let who = null;
    const show = () => draw([{ is: "field", key: "who", label: "Who", value: who }, { is: "button", key: "lend", text: "Lend", main: true, off: !who }]);
    window.answer = (e) => { if (e.key === "who") { who = e.value; show(); } };
    show();
  });
  await page.getByRole("textbox", { name: "Who" }).pressSequentially("Ada");
  await page.locator("button.primary:enabled").waitFor({ timeout: 2000 });
  await page.getByRole("button", { name: "Lend" }).click();
  assert.deepEqual((await events()).at(-1), { on: "press", key: "lend" }, "one press is enough");
});

test("a value may come without its kind, and a refusal names the part", async () => {
  const bare = [
    { is: "field", key: "a", label: "Name", value: "Ana" }, { is: "field", key: "b", label: "Empty", value: "" },
    { is: "field", key: "c", label: "Day", kind: "date", value: "2027-01-31" },
    { is: "total", key: "d", label: "Today", kind: "number", value: 0.1 + 0.2 },
    { is: "list", key: "e", columns: [{ key: "n", label: "N" }], rows: [{ id: "1", values: { n: "Saw" } }] }];
  assert.equal(await draw(bare), "drawn");
  assert.equal(await page.getByRole("textbox", { name: "Name" }).inputValue(), "Ana");
  assert.equal(await page.locator(".pl-value").textContent(), "0.3");
  assert.match(await page.locator(".pl-screen").innerText(), /Saw/);
  const why = await page.evaluate(() => { try { screen_.draw({ body: [{ is: "row", key: "r", of: [{ is: "field", key: "pay", label: "Pay", kind: "money", currency: "USD", value: 12.5 }] }] }); } catch (e) { return e.message; } });
  assert.equal(why, 'an amount in the field with the key "pay"');
});

test("a chart of what the code gives: named, pressed, drawn again in place, and refused when it does not fit", async () => {
  const chart = (more = {}) => [{ is: "chart", key: "c", label: "Lent", kind: "money", currency: "USD", press: true,
    points: [{ id: "mon", label: "Mon" }, { id: "tue", label: "<b>Tue</b>" }], series: [{ label: "Desk", values: [{ money: 123450 }, null] }, { label: "Van", values: [{ money: -500 }, { money: 0 }] }], ...more }];
  const says = () => page.locator(".chart-band").evaluateAll((all) => all.map((b) => b.getAttribute("aria-label")));
  assert.equal(await draw(chart()), "drawn");
  await page.locator(".chart-band").nth(1).waitFor();
  assert.deepEqual(await says(), ["Mon: Desk $ 1,234.50, Van -$ 5", "<b>Tue</b>: Van $ 0"]);
  assert.deepEqual(await page.locator(".sh-chart-legend li").allInnerTexts(), ["Desk", "Van"]);
  assert.equal(await page.locator(".pl-screen b").count(), 0);
  await page.locator(".chart-band").nth(0).focus();
  await page.keyboard.press("ArrowRight");
  // The screen comes again with other amounts: the person stays on the same mark.
  await draw(chart({ series: [{ label: "Desk", values: [{ money: 100 }, { money: 200 }] }] }));
  assert.equal(await page.evaluate(() => document.activeElement.getAttribute("aria-label")), "<b>Tue</b>: $ 2");
  assert.equal(await page.locator(".sh-chart-legend").isVisible(), false);
  await page.keyboard.press("Enter");
  assert.deepEqual(await events(), [{ on: "press", key: "c", row: "tue" }]);
  assert.equal(await draw(chart({ points: [], series: [{ values: [] }] })), "drawn");
  assert.equal(await page.locator(".chart").isVisible(), false);
  const many = (n) => ({ points: Array.from({ length: n }, (_, i) => ({ id: `p${i}`, label: `Point ${i}` })), series: [{ values: Array.from({ length: n }, (_, i) => ({ money: i })) }] });
  assert.equal(await draw(chart({ as: "line", ...many(400) })), "drawn");
  for (const wrong of [many(61), { as: "line", ...many(401) }, { as: "pie" }, { kind: "text" }, { series: [] }, { series: [{ values: [{ money: 1 }] }] }, { series: [{ values: [{ money: 1.5 }, null] }] },
    { points: [{ id: "a", label: "A" }, { id: "a", label: "B" }] }, { series: Array(5).fill({ values: [null, null] }) }]) assert.equal(await draw(chart(wrong)), "Unreadable", JSON.stringify(wrong).slice(0, 80));
  const line = (key) => ({ ...chart({ as: "line", ...many(400) })[0], key });
  assert.equal(await draw(Array.from({ length: 5 }, (_, i) => line(`c${i}`))), "drawn");
  assert.equal(await draw(Array.from({ length: 6 }, (_, i) => line(`c${i}`))), "Unreadable", "all the charts of a screen together");
  assert.equal(await draw(chart({ press: false })), "drawn");
  assert.match(await page.getByRole("table", { name: "Lent data" }).innerText(), /Mon\s+\$ 1,234.50\s+-\$ 5/, "with nothing to press, a table says it");
  await page.setViewportSize({ width: 390, height: 700 });
  for (const as of ["columns", "bars", "line"]) {
    await draw(chart({ as }));
    await page.waitForTimeout(80);
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), as);
  }
});

test("rows as large buttons are picked by one press, and a number steps without typing", async () => {
  await draw([
    { is: "list", key: "shop", label: "Products", as: "tiles", press: true, columns: [{ key: "name", label: "" }, { key: "price", label: "", kind: "money", currency: "USD" }],
      rows: [{ id: "lamp", values: { name: { text: "Lamp" }, price: { money: 1250 } } }, { id: "rope", wrong: "None left", values: { name: { text: "Rope" }, price: { money: 300 } } }] },
    { is: "list", key: "cart", label: "Cart", columns: [{ key: "name", label: "Name" }, { key: "many", label: "Many", kind: "number", edit: true, step: true }],
      rows: [{ id: "lamp", values: { name: { text: "Lamp" }, many: { number: "2" } } }] }]);
  await page.getByRole("button", { name: /Lamp.*12\.50/ }).click();
  await page.getByRole("button", { name: "One more Lamp" }).click();
  await page.getByRole("button", { name: "One less Lamp" }).click();
  assert.deepEqual((await events()).map((e) => [e.on, e.key, e.row, e.value?.number]), [["press", "shop", "lamp", undefined], ["change", "cart", "lamp", "3"], ["change", "cart", "lamp", "1"]]);
  assert.match(await page.getByRole("button", { name: /Rope/ }).innerText(), /None left/);
});

test("a button asks for a new row, a few choices are large, and a column alone is narrow", async () => {
  await page.setViewportSize({ width: 1200, height: 700 });
  await page.evaluate(() => { window.opened = []; window.screen_ = null; });
  await page.evaluate(async () => { const { pluginScreen } = await import("/js/plugin-screen.js"); window.screen_ = pluginScreen(document.querySelector(".pl-screen"), { decimals: {}, event: () => {}, open: (role, fresh) => opened.push([role, fresh]) }); });
  await draw([{ is: "column", key: "one", side: true, of: [
    { is: "button", key: "add", text: "Add a product", open: "products", new: true },
    { is: "choice", key: "how", label: "Paid with", as: "tiles", value: "a", options: [{ id: "a", label: "Cash" }, { id: "b", label: "Card" }] }] }]);
  await page.getByRole("button", { name: "Add a product" }).click();
  assert.deepEqual(await page.evaluate(() => opened), [["products", true]]);
  const [width, high] = await page.evaluate(() => [document.querySelector(".pl-screen > .pl-column").getBoundingClientRect().width, document.querySelector('[data-as="tiles"] .sect-chip').getBoundingClientRect().height]);
  assert.ok(width <= 420, `${width}`);
  assert.ok(high >= 56, `${high}`);
  assert.equal(await draw([{ is: "choice", key: "c", label: "C", as: "huge", options: [] }]), "Unreadable");
});

test("a line being made centres its number and ends its cross and its amount on one edge", async () => {
  await draw([{ is: "column", key: "one", side: true, of: [{ is: "list", key: "cart", label: "Cart", remove: true,
    columns: [{ key: "name", label: "Name" }, { key: "many", label: "Many", kind: "number", edit: true, step: true }, { key: "amount", label: "Amount", kind: "money", currency: "USD" }],
    rows: [{ id: "lamp", values: { name: { text: "Lamp" }, many: { number: "2" }, amount: { money: 2500 } } }] }] }]);
  const [align, cross, amount] = await page.evaluate(() => {
    const cell = document.querySelector('.sect-row > [data-kind="money"]'), range = document.createRange();
    range.selectNodeContents(cell);
    return [getComputedStyle(document.querySelector(".pl-edit input")).textAlign, document.querySelector(".pl-remove path").getBoundingClientRect().right, range.getBoundingClientRect().right];
  });
  assert.equal(align, "center");
  assert.ok(Math.abs(cross - amount) <= 2, `${cross} ${amount}`);
});

test("large buttons of a list that cannot be chosen say nothing", async () => {
  await draw([{ is: "list", key: "shop", label: "Products", as: "tiles", columns: [{ key: "name", label: "" }], rows: [{ id: "lamp", values: { name: { text: "Lamp" } } }] }]);
  assert.equal(await page.getByRole("button").filter({ hasText: "Lamp" }).count(), 0);
  await page.locator(".pl-tile").click();
  assert.deepEqual(await events(), []);
});

const photos = [{ is: "files", key: "photos", label: "Photos", row: "r1", field: "photos", edit: true }];
const names = () => page.locator(".sect-square[data-path]").evaluateAll((all) => all.map((s) => s.dataset.path));

test("an order is saved once, after the last move, and over what changed meanwhile", async () => {
  await page.evaluate(() => { kept.held.r1 = ["a.png", "b.png", "c.png"]; });
  await draw(photos);
  await page.locator(".sect-square[data-path]").nth(2).focus();
  await page.keyboard.press("Alt+ArrowLeft");
  await page.keyboard.press("Alt+ArrowLeft");
  // Someone else adds one before it is saved.
  await page.evaluate(() => { kept.held.r1 = ["a.png", "b.png", "c.png", "d.png"]; kept.rev++; });
  await page.waitForFunction(() => kept.puts.length);
  await page.waitForTimeout(800);
  assert.deepEqual(await page.evaluate(() => kept.puts), [["r1", "photos", ["c.png", "a.png", "b.png", "d.png"]]]);
  assert.deepEqual(await names(), ["c.png", "a.png", "b.png", "d.png"]);
  assert.deepEqual(await events(), [], "the code hears nothing of it");
});

test("tiles read only the files of rows in sight", async () => {
  await page.setViewportSize({ width: 900, height: 600 });
  await page.evaluate(() => {
    for (let i = 0; i < 200; i++) kept.held[`r${i}`] = [`p${i}.png`];
    draw([{ is: "list", key: "all", label: "All", as: "tiles", columns: [{ key: "name" }, { key: "photo", kind: "file" }], rows: Array.from({ length: 200 }, (_, i) => ({ id: `r${i}`, values: { name: { text: `Post ${i}` }, photo: { file: { row: `r${i}`, field: "photos" } } } })) }]);
  });
  await page.waitForFunction(() => document.querySelector(".pl-tile-picture img"));
  await page.waitForTimeout(300);
  const seen = await page.evaluate(() => ({ asked: new Set(kept.asked).size, images: document.querySelectorAll(".pl-tile-picture img").length }));
  assert.ok(seen.asked < 80 && seen.images < 80, JSON.stringify(seen));
  await page.locator(".pl-tile").last().scrollIntoViewIfNeeded();
  await page.waitForFunction(() => document.querySelector(".pl-tile:last-child .pl-tile-picture img"));
  await page.waitForFunction(() => !document.querySelector(".pl-tile:first-child .pl-tile-picture img"));
});

test("a file is not a value to type, to add up or to fill in", async () => {
  for (const node of [{ is: "field", key: "f", label: "F", kind: "file" }, { is: "total", key: "t", label: "T", kind: "file" }, { is: "list", key: "l", columns: [{ key: "p", kind: "file" }], rows: [{ id: "r", values: { p: { file: "keys/id_rsa" } } }] }]) {
    assert.equal(await draw([node]), "Unreadable", node.is);
  }
});

const monthOf = (dates, more = {}) => [{ is: "calendar", key: "cal", label: "Posts", press: true, move: true, ...more,
  items: dates.map((date, i) => ({ id: `p${i}`, date, title: `Post ${i}`, tone: "waiting" })) }];
const dayOf = (day) => page.evaluate((day) => { const d = new Date(); return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(day).padStart(2, "0")}`; }, day);
const item = (i) => page.locator(`.cal-event[data-item="p${i}"]`);

test("a month asks for the days it shows, the last one included", async () => {
  await draw(monthOf([await dayOf(10)]));
  const [range] = await events();
  assert.equal(range.on, "range");
  assert.equal((Date.parse(range.to) - Date.parse(range.from)) / 86400000, 41, JSON.stringify(range));
  await draw(monthOf([await dayOf(10)]));
  assert.deepEqual(await events(), [], "once for each month shown");
});

test("an item moves by keyboard and by mouse, and comes back with Undo", async () => {
  const [ten, twelve, twenty] = [await dayOf(10), await dayOf(12), await dayOf(20)];
  await draw(monthOf([ten]));
  await events();
  await item(0).focus();
  await page.keyboard.press("Shift+F10");
  await page.getByRole("menuitem", { name: "Move to a day" }).click();
  const sheet = page.locator("dialog.cal-to");
  assert.ok(await sheet.getByRole("button", { name: "Move" }).isDisabled());
  await sheet.getByLabel("Day").fill(twelve);
  await page.keyboard.press("Enter");
  assert.deepEqual(await events(), [{ on: "move", key: "cal", row: "p0", value: { date: twelve } }]);
  assert.equal(await page.evaluate(() => kept.said), undefined, "not moved until the code shows it there");
  await draw(monthOf([twelve]));
  assert.match(await page.evaluate(() => kept.said), /^Moved to /);
  assert.equal(await page.evaluate(() => document.activeElement.dataset.item), "p0");
  await page.evaluate(() => kept.undo());
  assert.deepEqual(await events(), [{ on: "move", key: "cal", row: "p0", value: { date: ten } }]);
  await draw(monthOf([ten]));
  const from = await item(0).boundingBox(), to = await page.locator(`.cal-date-group[data-date="${twenty}"]`).boundingBox();
  await page.mouse.move(from.x + 5, from.y + 5);
  await page.mouse.down();
  await page.mouse.move(to.x + 30, to.y + 60, { steps: 5 });
  await page.mouse.up();
  assert.deepEqual(await events(), [{ on: "move", key: "cal", row: "p0", value: { date: twenty } }]);
});

test("a day with many lists all of them over it, and what went leaves the focus on the next", async () => {
  const ten = await dayOf(10);
  await draw(monthOf(Array(6).fill(ten)));
  await events();
  await page.getByRole("button", { name: /3 more items/ }).click();
  assert.equal(await page.locator(".cal-day-list .cal-event").count(), 6);
  assert.deepEqual(await events(), [], "the month stays");
  await page.locator(".cal-day-list .cal-event").nth(4).click();
  assert.deepEqual(await events(), [{ on: "press", key: "cal", row: "p4" }]);
  await item(1).focus();
  await draw(monthOf(Array(6).fill(ten)).map((n) => ({ ...n, items: n.items.filter((i) => i.id !== "p1") })));
  assert.equal(await page.evaluate(() => document.activeElement.dataset.item), "p2");
});

test("without move nothing is dragged and the menu says only Open", async () => {
  await draw(monthOf([await dayOf(10)], { move: false }));
  await item(0).click({ button: "right" });
  assert.deepEqual(await page.getByRole("menuitem").allInnerTexts(), ["Open"]);
});

/// Code that reads only the days it is asked for, and writes the day of a move.
const monthCode = (dates) => page.evaluate((dates) => {
  window.rows = dates.map((date, i) => ({ id: `p${i}`, date, title: `Post ${i}`, tone: "waiting" }));
  window.shown = null;
  window.redraw = () => draw([{ is: "calendar", key: "cal", label: "Posts", press: true, move: true, items: rows.filter((r) => !shown || r.date >= shown.from && r.date <= shown.to) }]);
  window.answer = (e) => {
    if (e.on === "range") shown = { from: e.from, to: e.to };
    else if (e.on === "move") rows.find((r) => r.id === e.row).date = e.value.date;
    else return;
    setTimeout(redraw, 10);
  };
  redraw();
}, dates);
const title = () => page.locator(".cal-nav h2").innerText();
const toMonth = (months) => page.evaluate((months) => { const d = new Date(); d.setDate(15); d.setMonth(d.getMonth() + months); return { day: `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-15`, name: d.toLocaleDateString("en-US", { month: "long", year: "numeric" }) }; }, months);
const moveBySheet = async (day) => {
  await item(0).focus();
  await page.keyboard.press("Shift+F10");
  await page.getByRole("menuitem", { name: "Move to a day" }).click();
  await page.locator("dialog.cal-to").getByLabel("Day").fill(day);
  await page.keyboard.press("Enter");
};
const soon = () => page.waitForTimeout(80);
const moves = async () => (await events()).filter((e) => e.on === "move").map((e) => e.value.date);
const said = () => page.evaluate(() => { const words = kept.said; kept.said = undefined; return words; });

test("a move to another month shows that month, and Undo brings it back", async () => {
  const [ten, later] = [await dayOf(10), await toMonth(2)];
  await monthCode([ten]);
  await moveBySheet(later.day);
  await soon();
  assert.equal(await title(), later.name);
  assert.match((await said()) || "", /^Moved to /);
  await page.evaluate(() => kept.undo());
  await soon();
  assert.deepEqual(await moves(), [later.day, ten]);
  assert.equal(await title(), (await toMonth(0)).name);
  assert.equal(await item(0).count(), 1);
});

test("Undo after the month was changed goes back to the item before it moves it", async () => {
  const [ten, twelve] = [await dayOf(10), await dayOf(12)];
  await monthCode([ten]);
  await moveBySheet(twelve);
  await soon();
  await page.getByRole("button", { name: "Next period" }).click();
  await page.getByRole("button", { name: "Next period" }).click();
  await soon();
  await page.evaluate(() => kept.undo());
  await soon();
  assert.deepEqual(await moves(), [twelve, ten]);
});

test("Undo leaves alone an item that moved again, and a refused move is forgotten", async () => {
  const [ten, twelve, twenty] = [await dayOf(10), await dayOf(12), await dayOf(20)];
  await monthCode([ten]);
  await moveBySheet(twelve);
  await soon();
  await said();
  await page.evaluate((day) => { rows[0].date = day; redraw(); }, twenty);
  await events();
  await page.evaluate(() => kept.undo());
  await soon();
  assert.deepEqual(await moves(), []);
  assert.match((await said()) || "", /moved again/);
  // Refused: the code leaves it where it is. A day later it gets there another way.
  await page.evaluate(() => { window.answer = null; });
  await moveBySheet(ten);
  await page.evaluate((day) => { const now = Date.now; Date.now = () => now() + 60000; rows[0].date = day; redraw(); }, ten);
  await soon();
  assert.equal(await said(), undefined);
});

test("an item is not read as all day, and its colour is said", async () => {
  await monthCode([await dayOf(10)]);
  assert.equal(await item(0).getAttribute("aria-label"), "Post 0, Waiting");
});

test("the month shown is kept when the code shows something else and comes back", async () => {
  await monthCode([await dayOf(10)]);
  await soon();
  await page.getByRole("button", { name: "Next period" }).click();
  await soon();
  await draw([{ is: "button", key: "back", text: "Back" }]);
  await page.evaluate(() => redraw());
  await soon();
  assert.equal(await title(), (await toMonth(1)).name);
});

const row = (id) => [{ is: "files", key: "ph", label: "Photos", row: id, field: "photos", edit: true }];
const squares = () => page.locator(".sect-square[data-path]").evaluateAll((all) => all.map((s) => s.dataset.path));

test("the files of a row are read once for each time they may have changed", async () => {
  await page.evaluate(() => { kept.held.r1 = ["a.png"]; });
  for (let i = 0; i < 3; i++) await draw(row("r1"));
  await soon();
  await page.evaluate(() => { kept.asked.length = 0; screen_.refresh(); });
  await soon();
  assert.deepEqual(await page.evaluate(() => kept.asked), ["r1"]);
});

test("a file that cannot be shown says so and is not read again", async () => {
  await page.evaluate(() => {
    kept.held.r1 = ["broken.png", "unread.png"];
    window.reads = [];
    window.api_ = (api) => {
      api.call = async (method, input) => {
        if (method !== "file_media") return { entries: [{ name: "broken.png", size: 10 }, { name: "unread.png", size: 10 }] };
        reads.push(input.path);
        if (input.path === "unread.png") throw new Error("not a picture");
        return { media_type: "image/png", data: "AAAA" };
      };
    };
  });
  await draw(row("r1"));
  await page.waitForTimeout(3600);
  assert.equal(await page.locator(".sect-square .sect-mark-file").count(), 2);
  assert.deepEqual(await page.evaluate(() => reads.sort()), ["broken.png", "unread.png"]);
});

test("a save the computer did not answer keeps what the person did, and is sent again", async () => {
  await page.evaluate(() => { kept.held.r1 = ["a.png", "b.png"]; window.putFails = 1; });
  await draw(row("r1"));
  await page.locator('[data-path="a.png"]').focus();
  await page.keyboard.press("Alt+ArrowRight");
  await page.waitForTimeout(900);
  assert.deepEqual(await squares(), ["b.png", "a.png"]);
  await page.waitForFunction(() => kept.puts.length === 1, null, { timeout: 6000 });
  assert.deepEqual(await page.evaluate(() => kept.held.r1), ["b.png", "a.png"]);
  assert.equal(await page.locator(".pl-field .sched-why").first().textContent(), "");
});

test("a first read that fails, or comes before the computer can be read, is asked again", async () => {
  await page.evaluate(() => { kept.held.r1 = ["a.png"]; window.heldFails = 1; window.noApi = 1; });
  await draw(row("r1"));
  await page.locator(".sect-square img").waitFor({ timeout: 9000 });
});

test("two windows that together pass ten are told what was left out", async () => {
  await page.evaluate(() => {
    kept.held.r1 = Array.from({ length: 9 }, (_, i) => `${i}.png`);
    window.api_ = (api) => { const call = api.call; api.call = async (method, input) => (method === "upload_add" ? { added: ["mine.png"], as: { "mine.png": "mine.png" } } : method.startsWith("upload_") ? {} : call(method, input)); };
  });
  await draw(row("r1"));
  await page.locator('[data-path="0.png"]').waitFor();
  await page.evaluate(() => { kept.held.r1 = [...kept.held.r1, "theirs.png"]; kept.rev++; });
  await page.locator('.sect-files input[type="file"]').setInputFiles({ name: "mine.png", mimeType: "image/png", buffer: Buffer.from("x") });
  await page.waitForFunction(() => kept.puts.length === 1, null, { timeout: 6000 });
  assert.equal(await page.evaluate(() => kept.held.r1.length), 10);
  assert.equal(await page.locator(".pl-field > .sched-why").textContent(), "10 at most. 1 was not added");
});

test("a row with ten files has no plus, and more are refused in words", async () => {
  await page.evaluate(() => { kept.held.r1 = Array.from({ length: 10 }, (_, i) => `${i}.png`); });
  await draw(row("r1"));
  await page.locator('[data-path="9.png"]').waitFor();
  assert.equal(await page.locator(".sect-add").count(), 0);
  await page.locator('.sect-files input[type="file"]').setInputFiles({ name: "more.png", mimeType: "image/png", buffer: Buffer.from("x") });
  assert.equal(await page.locator(".sect-files-box > .sched-why").textContent(), "10 at most. 1 was not added");
});

test("a tile that was out of sight when its row changed shows the new cover", async () => {
  await page.evaluate(() => {
    for (let i = 0; i < 60; i++) kept.held[`r${i}`] = [`old${i}.png`];
    window.reads = [];
    window.api_ = (api) => { const call = api.call; api.call = (method, input) => { if (method === "file_media") reads.push(input.path); return call(method, input); }; };
    const rows = Array.from({ length: 60 }, (_, i) => ({ id: `r${i}`, values: { name: { text: `Post ${i}` }, photo: { file: { row: `r${i}`, field: "photos" } } } }));
    draw([{ is: "list", key: "all", label: "Posts", as: "tiles", columns: [{ key: "name", kind: "text" }, { key: "photo", kind: "file" }], rows }]);
  });
  const see = (i) => page.locator(`.pl-tile[data-row="r${i}"]`).evaluate((t) => t.scrollIntoView());
  await page.waitForFunction(() => reads.includes("old0.png"));
  await see(59);
  await page.waitForFunction(() => reads.includes("old59.png"));
  await page.evaluate(() => { kept.held.r0 = ["new.png"]; screen_.refresh(); });
  await soon();
  await see(0);
  await page.waitForFunction(() => reads.includes("new.png"), null, { timeout: 5000 });
});

test("a draft the version before kept, with one file as text, stays one file", async () => {
  await page.evaluate(async () => {
    const { rowForm } = await import("/js/section-form.js");
    const section = { id: "s", title: "Posts", fields: [{ id: "n", label: "Name", kind: "text" }, { id: "p", label: "Photos", kind: "file" }] };
    const store = { draft: () => ({ words: { n: "A", p: "shop/one.png" } }), setDraft: () => {}, find: () => null };
    const form = rowForm({ store, ark: {}, at: { section, decimals: {} }, saved: () => {}, leave: () => {}, open: () => {}, remove: () => {} });
    document.body.append(form.element || form);
  });
  assert.deepEqual(await squares(), ["shop/one.png"]);
});

test("a month the person changes is not pulled back to a move the code has not shown", async () => {
  const [ten, later] = [await dayOf(10), await toMonth(3)];
  await monthCode([ten]);
  // The write is slow, or refused: the item stays.
  await page.evaluate(() => { const answer = window.answer; window.answer = (e) => (e.on === "move" ? null : answer(e)); });
  await moveBySheet(later.day);
  await soon();
  await page.getByRole("button", { name: "Next period" }).click();
  await soon();
  assert.equal(await title(), (await toMonth(1)).name);
});

test("a save that failed is sent again after the person leaves the screen", async () => {
  await page.evaluate(() => { kept.held.r1 = ["a.png", "b.png"]; window.putFails = 1; });
  await draw(row("r1"));
  await page.locator('[data-path="a.png"]').focus();
  await page.keyboard.press("Alt+ArrowRight");
  await page.waitForTimeout(900);
  await draw([{ is: "button", key: "back", text: "Back" }]);
  await page.waitForFunction(() => kept.puts.length === 1, null, { timeout: 6000 });
  assert.deepEqual(await page.evaluate(() => kept.held.r1), ["b.png", "a.png"]);
});

test("a tile whose first read fails is read again", async () => {
  await page.evaluate(() => { kept.held.r1 = ["a.png"]; window.heldFails = 1; });
  await draw([{ is: "list", key: "all", label: "Posts", as: "tiles", columns: [{ key: "name", kind: "text" }, { key: "photo", kind: "file" }], rows: [{ id: "r1", values: { name: { text: "Post" }, photo: { file: { row: "r1", field: "photos" } } } }] }]);
  await page.locator(".pl-first img").waitFor({ timeout: 6000 });
});

/// A till: what to pick, and beside it what was picked with the thing to do at its foot.
const till = (count) => [{ is: "row", key: "all", of: [
  { is: "column", key: "left", of: [
    { is: "field", key: "code", label: "Search", inside: true, kind: "text", value: { text: "" } },
    { is: "list", key: "products", label: "Products", as: "tiles", press: true, columns: [{ key: "name", label: "" }, { key: "price", label: "", kind: "money", currency: "USD" }],
      rows: Array.from({ length: 40 }, (_, i) => ({ id: `p${i}`, values: { name: { text: `Product ${i}` }, price: { money: 1200 + i } } })) }] },
  { is: "column", key: "right", side: true, brief: count ? `${count} products` : "", of: [
    ...(count ? [{ is: "list", key: "lines", label: "Sale", remove: true, columns: [{ key: "name", label: "Name" }, { key: "many", label: "Many", kind: "number", edit: true, step: true }, { key: "sum", label: "Sum", kind: "money", currency: "USD" }],
      rows: Array.from({ length: count }, (_, i) => ({ id: `l${i}`, values: { name: { text: `Product ${i}` }, many: { number: "1" }, sum: { money: 1200 } } })) },
    { is: "column", key: "foot", foot: true, of: [{ is: "button", key: "pay", text: "Charge", main: true, amount: { money: 1200 * count, currency: "USD" } }] }] : [{ is: "text", key: "start", text: "Tap a product to sell it", as: "quiet" }])] }] }];
const inView = (selector) => page.locator(selector).evaluate((el) => { const box = el.getBoundingClientRect(), at = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2); return box.top >= 0 && box.bottom <= innerHeight && !!at && el.contains(at); });
const stage = async (width, height) => { await page.setViewportSize({ width, height }); await page.addStyleTag({ content: "#out { display: none } body { margin: 0; height: 100dvh; display: flex; flex-direction: column }" }); };

test("what a press comes to is on the button, and only money is", async () => {
  assert.equal(await draw(till(2)), "drawn");
  const pay = page.getByRole("button", { name: /^Charge/ });
  assert.equal(await pay.innerText().then((words) => words.replace(/\s+/g, " ")), "Charge $ 24.00");
  await draw(till(3));
  assert.match(await pay.innerText(), /36/);
  const one = (button) => [{ is: "button", key: "b", text: "Go", ...button }];
  assert.equal(await draw(one({ amount: { money: "24", currency: "USD" } })), "Unreadable");
  assert.equal(await draw(one({ amount: { money: 1, currency: "<b>" } })), "Unreadable");
  assert.equal(await draw(one({ as: "huge" })), "Unreadable");
  assert.equal(await draw(one({ as: "back", text: "Back to the sale" })), "drawn");
  assert.equal(await page.getByRole("button", { name: "Back to the sale", exact: true }).innerText(), "");
});

test("with room, both sides scroll on their own and the main button never leaves", async () => {
  await stage(1100, 640);
  await draw(till(30));
  assert.equal(await inView('[data-foot] .btn.primary'), true);
  await page.locator(".pl-tile").last().scrollIntoViewIfNeeded();
  assert.deepEqual([await inView('[data-foot] .btn.primary'), await inView('[data-inside] textarea')], [true, true]);
});

test("on a phone what was picked is a bar at the bottom that opens, and Esc closes it", async () => {
  await stage(390, 700);
  await draw(till(0));
  assert.equal(await page.locator(".pl-brief").isVisible(), false, "nothing picked, no bar");
  await draw(till(12));
  const bar = page.getByRole("button", { name: "12 products" });
  assert.deepEqual([await bar.isVisible(), await inView('[data-foot] .btn.primary'), await page.locator('[data-side] .sect-row').first().isVisible()], [true, true, false]);
  await page.locator(".pl-tile").last().scrollIntoViewIfNeeded();
  assert.equal(await inView('[data-foot] .btn.primary'), true);
  await bar.click();
  assert.deepEqual([await bar.getAttribute("aria-expanded"), await page.locator('[data-side] .sect-row').first().isVisible(), await inView('.pl-brief')], ["true", true, true]);
  await page.keyboard.press("Escape");
  assert.deepEqual([await bar.getAttribute("aria-expanded"), await bar.evaluate((el) => el === document.activeElement)], ["false", true]);
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
});
