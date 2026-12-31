// A chat an app draws from its records again and again: what says the same stays the node it was,
// a turn that goes on is added to, and a long message shows its start and one control.
import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";

import { webkit } from "./browser.mjs";
import { faultsOf, watch } from "./steady.mjs";

const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
const types = { ".js": "text/javascript", ".css": "text/css" };
const HTML = `<!doctype html><meta name="viewport" content="width=device-width"><script src="/js/theme.js"></script><link rel="stylesheet" href="/app.css">
<style>html,body{height:100%;margin:0}#host{height:100%;display:flex}#host>*{flex:1;min-width:0}</style><div id="host"></div>
<script type="module">
import { chatView } from "/js/chat-view.js";
const api = { call: async () => ({}), toast() {}, on() { return () => {}; }, openFile() {}, popover() {}, ready() {},
  dictationRoute: () => ({ place: "", session: "s", runtime: "f" }), summary: () => ({ session: { id: "s" }, location: { runtime: "f", project: "p", session: "s" } }), pendingPlace: () => null, hereName: () => "This computer" };
window.view = chatView(document.getElementById("host"), api, { submit: async () => {}, call: async () => ({ call: { action: "files.read", status: "ok", input: {} } }) });
window.tool = (call, label) => ({ kind: "tool", label, call, action: "files.read", at: 1 });
window.done = (call) => ({ kind: "result", call, label: "12 lines" });
window.said = (label) => ({ kind: "narration", label });
window.frame = () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
window.ready = true;
</script>`;

let browser, server, base;
before(async () => {
  server = createServer(async (req, res) => {
    const { pathname } = new URL(req.url, "http://x");
    if (pathname === "/") { res.setHeader("content-type", "text/html"); return res.end(HTML); }
    const file = resolve(root, "." + pathname);
    if (!file.startsWith(root + sep)) return res.writeHead(403).end();
    try {
      res.setHeader("content-type", types[file.slice(file.lastIndexOf("."))] || "application/octet-stream");
      res.end(await readFile(file));
    } catch { res.writeHead(404).end(); }
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  base = `http://127.0.0.1:${server.address().port}`;
  browser = await webkit.launch();
});
after(async () => { await browser?.close(); server?.close(); });

async function open(run, options = {}) {
  const context = await browser.newContext({ viewport: { width: 900, height: 700 }, ...options });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(base);
  await page.waitForFunction(() => window.ready);
  await watch(page);
  try {
    await run(page);
    assert.deepEqual(errors, []);
  } finally { await context.close(); }
}

test("a turn read again with steps it did not have keeps its words, its opened step and its question", () => open(async (page) => {
  await page.evaluate(async () => {
    const working = { label: "Working", since: Date.now() };
    const ask = { id: "q1", line: "Run the check", request: { action: "process.start", agent: "w", input: {} } };
    const turn = (activity, rest) => [{ key: "a", input: "Fix the key", activity, ...rest }];
    view.render(turn([said("I look at the notes first."), tool("c2", "Reading two"), done("c2")], { working, approvals: [ask], streaming: "" }));
    await frame();
    document.querySelector('.act[data-call="c2"] .act-line').click();
    document.querySelector(".approval .btn").focus();
    view.render(turn([tool("c1", "Reading one"), done("c1"), said("I look at the notes first."), tool("c2", "Reading two"), done("c2")], { working: { ...working }, approvals: [ask] }));
    await frame();
  });
  assert.deepEqual((await faultsOf(page)).faults, []);
  assert.equal(await page.locator('.act[data-call="c2"]').getAttribute("data-expanded"), "true");
  assert.equal(await page.locator('.act[data-call="c1"]').count(), 1);
  assert.equal(await page.evaluate(() => document.activeElement.closest(".approval")?.dataset.id), "q1");
  await page.evaluate(async () => {
    view.render([{ key: "a", input: "Fix the key", activity: [], answer: "Done, one key." }]);
    await frame();
  });
  assert.equal(await page.locator(".approval, .working-line").count(), 0);
  assert.equal(await page.locator(".prose.answer").innerText(), "Done, one key.");
}));

test("text taken back goes, and what is written in its place is drawn once", () => open(async (page) => {
  await page.evaluate(async () => {
    const turn = (streaming) => [{ key: "a", input: "Go", activity: [], working: { label: "Working", since: 1 }, streaming }];
    view.render(turn("I sent the message."));
    await frame();
    view.render(turn(""));
    await frame();
    window.left = document.querySelectorAll(".prose").length;
    view.render(turn("I could not send it."));
    await frame();
  });
  assert.equal(await page.evaluate(() => window.left), 0);
  assert.deepEqual(await page.locator(".prose").allInnerTexts(), ["I could not send it."]);
}));

const BRIEF = Array.from({ length: 40 }, (_, i) => `${i + 1}. Read the chapter and keep the key in one place.`).join("\n");
for (const [name, options] of [["wide", {}], ["phone, dark", { viewport: { width: 390, height: 780 }, colorScheme: "dark" }]]) {
  test(`a long message shows its first lines and one control that opens it (${name})`, () => open(async (page) => {
    await page.evaluate(async (brief) => {
      view.render([{ key: "a", input: brief, activity: [], answer: "Done." }, { key: "b", input: "And the door?", activity: [], answer: "It opens." },
        { key: "c", input: brief, from: { name: "Writer" }, activity: [{ kind: "steered", label: brief }], answer: "Done." }]);
      await frame();
    }, BRIEF);
    assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), options.colorScheme || "light");
    const long = page.locator(".bubble").first();
    const height = () => long.evaluate((el) => el.getBoundingClientRect().height);
    const lines = async () => Math.round((await height()) / 22.5);
    assert.ok((await lines()) <= 9, `folded: ${await lines()} lines`);
    assert.equal(await page.locator(".bubble-fold:visible").count(), 3, "the person's, an agent's and one added to the work");
    const control = long.getByRole("button", { name: "Whole message" });
    const top = () => long.evaluate((el) => el.getBoundingClientRect().top);
    await control.scrollIntoViewIfNeeded();
    await page.waitForTimeout(50);
    const was = await top();
    await control.click();
    await page.waitForTimeout(80);
    assert.ok((await lines()) >= 40);
    assert.equal(await top(), was, "it opens downward, where the person reads");
    assert.equal(await control.getAttribute("aria-expanded"), "true");
    await control.press("Enter");
    assert.ok((await lines()) <= 9);
    assert.equal(await long.evaluate((el) => el.textContent), BRIEF, "nothing of it is cut");
  }, options));
}
