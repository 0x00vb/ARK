// A plugin from its code to its screen and back, with the real worker and a stand-in runtime.

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import http from "node:http";
import { createRequire } from "node:module";
import { after, before, beforeEach, test } from "node:test";

// `ARK_UI_BROWSER=chromium` uses the engine behind WebView2 on Windows.
const engine = createRequire(import.meta.url)("playwright-core")[process.env.ARK_UI_BROWSER || "webkit"];
const web = new URL("../../web/", import.meta.url);
let browser, server, page;

before(async () => {
  server = http.createServer(async (request, answer) => {
    const path = request.url.slice(1);
    const type = path.endsWith(".css") ? "text/css" : path.endsWith(".js") ? "text/javascript" : "text/html";
    answer.writeHead(200, { "content-type": type });
    answer.end(path ? await readFile(new URL(path, web)).catch(() => "") : `<!doctype html><link rel="stylesheet" href="/app.css"><body>`);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  browser = await engine.launch({ headless: true });
});
after(async () => { await browser?.close(); server.close(); });
beforeEach(async () => { await page?.close(); page = await browser.newPage({ locale: "en-US" }); await page.goto(`http://127.0.0.1:${server.address().port}/`); });

/// A desk: type a name and Enter, it is written and the list is read again. "hang" and "bad" break it.
const CODE = `
let kept = { opened: 0 }, n = 0; const waits = new Map();
const ask = (op, input) => new Promise((done) => { waits.set(++n, done); ark.send({ ask: n, op, input }); });
const draw = async (wrong) => {
  const got = await ask("rows", { role: "loans" });
  ark.send({ screen: { body: [
    { is: "text", key: "n", text: "Opened " + kept.opened },
    { is: "field", key: "who", label: "Who", inside: true, focus: true, empties: !wrong, wrong },
    { is: "list", key: "all", columns: [{ key: "who", label: "Who" }], rows: (got.value?.rows || []).map((r) => ({ id: r.id, values: r.values })), empty: got.refused ? got.refused.code : "None" }] } });
};
ark.on(async (m) => {
  if (m.start) { kept = { opened: (m.start.kept?.opened || 0) + 1 }; ark.send({ keep: kept }); return draw(); }
  if (m.answer) { waits.get(m.answer)(m); return waits.delete(m.answer); }
  const who = m.event.value?.text;
  if (who === "hang") for (;;);
  if (who === "bad") return ark.send({ screen: { body: [{ is: "html", key: "x" }] } });
  if (who === "odd") return ark.send({ ask: 1, op: "remove" });
  const done = await ask("write", { key: "k" + n, ops: [{ op: "add", role: "loans", values: { who: { is: { text: who } } } }] });
  draw(done.refused ? "Not saved" : "");
});`;

const open = (more = "", fixes = false) => page.evaluate(async ({ code, more, fixes }) => {
  const { livePlugin } = await import("/js/plugin-live.js");
  window.host = { rows: [], opens: 0, ended: false, refuse: null, code: code + more, kept: null, calls: [], said: null, fixes };
  window.live = livePlugin({
    open: async () => { if (host.lost) throw new Error("away"); return host.refuse ? { refused: host.refuse } : { handle: `h${++host.opens}`, code: host.code, shapes: [], decimals: {} }; },
    call: async (handle, op, input) => {
      host.calls.push([handle, op]);
      if (host.ended && handle === "h1") return { refused: { code: "ended" } };
      if (host.down) throw new Error("away");
      if (op === "write" && host.no) return { refused: host.no };
      if (op === "write") { host.rows.push({ id: `r${host.rows.length}`, values: { who: input.ops[0].values.who.is } }); return { added: {} }; }
      return { rows: host.rows };
    },
    kept: { read: () => host.kept, write: (value) => { host.kept = value; } },
    refused: (why) => { host.said = why; },
    fix: host.fixes ? (said) => { host.fixed = said; } : null,
  });
  document.body.replaceChildren(live.element);
}, { code: CODE, more, fixes });
const type = async (words) => { await page.getByRole("textbox", { name: "Who" }).fill(words); await page.keyboard.press("Enter"); };
const rows = () => page.locator(".sect-row").allTextContents();
const row = (text) => page.locator(".sect-row", { hasText: text }).waitFor();

test("what the person types is written, read again and drawn", async () => {
  await open();
  await page.locator(".pl-empty", { hasText: "None" }).waitFor();
  await type("Ada"); await row("Ada");
  await type("Bo"); await row("Bo");
  assert.deepEqual(await rows(), ["Ada", "Bo"]);
});

test("a value put in a value again is written as one, and a whole one as it is", async () => {
  await page.evaluate(async () => {
    const { livePlugin } = await import("/js/plugin-live.js");
    window.inputs = [];
    const code = `ark.on((m) => { if (!m.start) return;
      ark.send({ ask: 1, op: "write", input: { key: "k", ops: [
        { op: "add", role: "loans", values: { who: { is: { text: { text: "Ana" } } }, thing: { is: { link: { choice: "r1" } } }, paid: { is: { money: 1250 } }, number: "next", back: null } },
        { op: "set", row: "r1", rev: 2, values: { paid: { is: { money: { money: 1250 } } }, state: { is: { choice: { choice: "out" } } }, since: { is: { date: { date: "2027-01-31" } } } } },
        { op: "increase", row: "r1", field: "stock", by: "-1" }] } });
      ark.send({ ask: 2, op: "rows", input: { role: "loans", equals: { who: { text: { text: "Ana" } } } } }); });`;
    window.live = livePlugin({ open: async () => ({ handle: "h", code, shapes: [], decimals: {} }), call: async (_, op, input) => { inputs.push(input); return {}; }, kept: { read: () => null, write() {} }, refused() {}, list() {} });
    document.body.append(live.element);
  });
  await page.waitForFunction(() => inputs.length === 2);
  assert.deepEqual(await page.evaluate(() => inputs), [
    { key: "k", ops: [
      { op: "add", role: "loans", values: { who: { is: { text: "Ana" } }, thing: { is: { link: "r1" } }, paid: { is: { money: 1250 } }, number: "next", back: null } },
      { op: "set", row: "r1", rev: 2, values: { paid: { is: { money: 1250 } }, state: { is: { choice: "out" } }, since: { is: { date: "2027-01-31" } } } },
      { op: "increase", row: "r1", field: "stock", by: "-1" }] },
    { role: "loans", equals: { who: { text: "Ana" } } },
  ]);
});

test("a value sent with no kind takes the one of its field; an amount and an unknown field stay as sent", async () => {
  await page.evaluate(async () => {
    const { livePlugin } = await import("/js/plugin-live.js");
    window.inputs = [];
    const shapes = [{ id: "loans", fields: [["who", "text"], ["since", "date"], ["state", "choice"], ["thing", "link"], ["paid", "money"], ["many", "number"]].map(([id, kind]) => ({ id, kind })) }, { id: "sales", fields: [{ id: "who", kind: "link" }] }];
    const code = `ark.on((m) => { if (!m.start) return;
      ark.send({ ask: 1, op: "write", input: { key: "k", ops: [
        { op: "add", role: "loans", values: { who: { is: "Ana" }, since: { is: "2026-12-28" }, state: { is: "out" }, thing: { is: "r1" }, paid: { is: "45" }, many: { is: "2" }, other: { is: "x" } } },
        { op: "add", role: "sales", values: { who: { is: "c1" } } },
        { op: "set", row: "r1", rev: 2, values: { since: { is: "2026-12-29" } } }] } });
      ark.send({ ask: 2, op: "rows", input: { role: "loans", equals: { who: "Ana" } } }); });`;
    window.live = livePlugin({ open: async () => ({ handle: "h", code, shapes, decimals: {} }), call: async (_, op, input) => { inputs.push(input); return {}; }, kept: { read: () => null, write() {} }, refused() {}, list() {} });
    document.body.append(live.element);
  });
  await page.waitForFunction(() => inputs.length === 2);
  assert.deepEqual(await page.evaluate(() => inputs), [
    { key: "k", ops: [
      { op: "add", role: "loans", values: { who: { is: { text: "Ana" } }, since: { is: { date: "2026-12-28" } }, state: { is: { choice: "out" } }, thing: { is: { link: "r1" } }, paid: { is: "45" }, many: { is: "2" }, other: { is: "x" } } },
      { op: "add", role: "sales", values: { who: { is: { link: "c1" } } } },
      { op: "set", row: "r1", rev: 2, values: { since: { is: { date: "2026-12-29" } } } }] },
    { role: "loans", equals: { who: { text: "Ana" } } },
  ]);
});

test("an hour later it goes on; another version starts again with what was kept", async () => {
  await open();
  await page.locator(".pl-empty").waitFor();
  await page.evaluate(() => { host.ended = true; });
  await type("Ada"); await row("Ada");
  assert.equal(await page.locator(".pl-text").textContent(), "Opened 1", "the same code goes on");
  assert.equal(await page.evaluate(() => host.opens), 2);
  await page.evaluate(() => { host.code += "\n// another version"; live.restart(); });
  await page.locator(".pl-text", { hasText: "Opened 2" }).waitFor();
});

test("code that hangs or draws what is not a component leaves its screen, dimmed, with a way back", async () => {
  await page.clock.install();
  await open();
  for (const [words, said] of [["bad", "This stopped working."], ["odd", "This stopped working."], ["hang", "Not responding"]]) {
    await page.getByRole("textbox", { name: "Who" }).waitFor();
    await type(words);
    if (words === "hang") await page.clock.fastForward(5100);
    await page.locator(".pl-over", { hasText: said }).waitFor();
    assert.ok(await page.locator(".pl-screen").evaluate((el) => el.inert && el.children.length === 3));
    assert.equal(await page.locator("iframe").count(), 0);
    await page.getByRole("button", { name: "Reopen" }).click();
    await page.locator(".pl-screen:not([inert]) .pl-empty").waitFor();
    assert.ok(await page.locator(".pl-over").isHidden());
  }
});

test("a runtime that is away is told to the code, and one that says no does not open", async () => {
  await open();
  await page.locator(".pl-empty").waitFor();
  await page.evaluate(() => { host.down = true; });
  await type("Ada");
  await page.locator(".pl-empty", { hasText: "away" }).waitFor();
  assert.equal(await page.locator(".pl-field .sched-why").textContent(), "Not saved");
  await page.evaluate(() => { host.refuse = { code: "not_linked", about: "loans" }; live.restart(); });
  await page.waitForFunction(() => host.said?.code === "not_linked");
  assert.equal(await page.locator("iframe").count(), 0);
});

test("a screen that is closed ends its code", async () => {
  await open();
  await page.locator(".pl-empty").waitFor();
  await page.evaluate(() => live.stop());
  assert.equal(await page.locator("iframe").count(), 0);
  assert.ok(await page.locator(".pl-over").isHidden());
});

test("a handle that ended while the runtime is away is told as away, and works later", async () => {
  await open();
  await page.locator(".pl-empty").waitFor();
  await page.evaluate(() => { host.ended = true; host.refuse = null; host.lost = true; });
  await type("Ada");
  await page.locator(".pl-empty", { hasText: "away" }).waitFor();
  await page.evaluate(() => { host.lost = false; });
  await type("Bo"); await row("Bo");
});

test("started again twice, only the last one draws", async () => {
  await open();
  await page.locator(".pl-empty").waitFor();
  await page.evaluate(() => { live.restart(); live.restart(); });
  await page.locator(".pl-screen:not([inert]) .pl-empty").waitFor();
  await page.waitForTimeout(100);
  assert.equal(await page.locator("iframe").count(), 1);
});

test("in a trial, a write only the code can mend says so and goes on; one of the person's does not", async () => {
  await open("", true);
  const line = page.locator(".pl-over"), refuse = (no) => page.evaluate((no) => { host.no = no; }, no);
  await page.locator(".pl-empty", { hasText: "None" }).waitFor();
  await refuse({ code: "stale" });
  await type("Ada");
  await page.getByText("Not saved").waitFor();
  assert.ok(await line.isHidden(), "it may work the next time");
  await refuse({ code: "name_field" });
  await type("Ada");
  await line.getByText("It could not save this.").waitFor();
  assert.ok(await line.getByRole("button", { name: "Reopen" }).isHidden(), "opening it again does not mend it");
  assert.ok(await page.getByRole("textbox", { name: "Who" }).isEnabled());
  await line.getByRole("button", { name: "Ask to fix it" }).click();
  assert.equal(await page.evaluate(() => host.fixed), "ARK refused its write: name_field. It sent: add loans { who }");
  await refuse({ code: "unknown_option", about: "Ada" });
  await type("Ada");
  await page.waitForFunction(() => host.calls.filter(([, op]) => op === "write").length === 3);
  await line.getByRole("button", { name: "Ask to fix it" }).click();
  assert.equal(await page.evaluate(() => host.fixed), "ARK refused its write: unknown_option. It sent: add loans { who }", "never what was typed");
  await refuse(null);
  await type("Ada"); await row("Ada");
  assert.ok(await line.isHidden(), "one that works takes it away");
  // In use there is nobody to ask: the plugin says it its own way.
  await open();
  await page.locator(".pl-empty", { hasText: "None" }).waitFor();
  await refuse({ code: "name_field" });
  await type("Ada");
  await page.getByText("Not saved").waitFor();
  assert.ok(await line.isHidden());
});
