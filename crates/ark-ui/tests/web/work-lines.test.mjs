// A finished turn shows its answer, not its steps. Only a step that went wrong keeps one line,
// named by that step, and the line opens the steps.
import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createRequire } from "node:module";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";

const { webkit } = createRequire(import.meta.url)("playwright-core");
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
const types = { ".js": "text/javascript", ".css": "text/css", ".html": "text/html" };
let browser;
let server;
let base;

const page_html = `<!doctype html><link rel="stylesheet" href="/app.css">
<style>html, body { height: 100%; margin: 0; } #host { height: 100%; display: flex; } #host > * { flex: 1; min-width: 0; }</style>
<div id="host"></div>
<script type="module">
import { chatView } from "/js/chat-view.js";
import { Thread } from "/js/conversation.js";
import { registry } from "/js/ext.js";
const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
const api = {
  call: async (method) => method === "picture" ? { data: PNG, media_type: "image/png" } : ({}), toast() {}, on() { return () => {}; }, openFile() {}, popover() {}, ready() {},
  dictationRoute: () => ({ place: "", session: "s", runtime: "fixture" }),
  summary: () => ({ session: { id: "s" }, location: { runtime: "fixture", project: "p", session: "s" } }),
  pendingPlace: () => null, hereName: () => "This computer",
};
const tool = (call, label) => ({ kind: "tool", label, call, action: label.startsWith("Proposed") ? "design.propose" : "files.write" });
const result = (call, error) => ({ kind: "result", call, label: error ? "No such folder" : "done", tone: error ? "error" : "normal" });
window.view = chatView(document.getElementById("host"), api, { submit: async () => {} });
window.view.render([
  { key: "ok", input: "Write it", answer: "Written.", elapsed_ms: 72000, activity: [tool("a", "Writing videos/demo/package.json"), result("a"), tool("b", "Reading record.mjs"), result("b")] },
  { key: "bad", input: "Move it", answer: "The folder is missing.", activity: [tool("c", "Reading notes.md"), result("c"), tool("d", "Moving out/demo.mp4"), result("d", true)] },
  { key: "offer", input: "Keep my stock", answer: "Your list is ready to save.", activity: [tool("f", "Proposing the section Goods"), { ...result("f"), link: "[Goods & more](ark:section/s-1)" }, tool("g", "Proposing the section Goods"), { ...result("g"), link: "[Goods & more](ark:section/s-1)" }] },
  { key: "said", input: "Keep my stock", answer: "Open [Goods](ark:section/s-1) to save it.", activity: [tool("h", "Proposing the section Goods"), { ...result("h"), link: "[Goods](ark:section/s-1)" }] },
  { key: "live", input: "Again", activity: [tool("e", "Rendering the video")], working: { label: "Rendering the video", since: Date.now() } },
]);
window.review = () => {
  registry.toolRenderers.unshift({ match: (action) => action === "design.propose", render: (host) => { host.textContent = "Keep or discard"; } });
  const box = document.createElement("div");
  box.id = "review-box";
  document.body.append(box);
  const thread = new Thread(box, box, api);
  const turn = thread.storedTurnView({ input: "Update this design", index: 0, activity: [tool("p1", "Proposed design change"), result("p1")] });
  box.append(turn.el);
};
window.live = () => {
  const box = document.createElement("div");
  document.body.append(box);
  const thread = new Thread(box, box, api);
  const turn = thread.begin("Use the app");
  const step = (call, action, label) => thread.event({ kind: "event", event: { type: "tool_call" }, activity: { kind: "tool", label, call, action } });
  const done = (call, action, ok) => thread.event({ kind: "event", event: { type: "tool_result", ok, action, invocation: ok ? "inv-" + call : undefined }, activity: { kind: "result", call, label: ok ? "done" : "Permission denied", tone: ok ? "normal" : "error" } });
  step("s1", "computer.see", "Looking at TextEdit");
  done("s1", "computer.see", true);
  step("s2", "files.write", "Writing notes.md");
  done("s2", "files.write", false);
  step("s3", "files.read", "Reading plan.md");
  window.liveTurn = turn;
  return box;
};
window.ready = true;
</script>`;

before(async () => {
  browser = await webkit.launch({ headless: true });
  server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://x");
    if (url.pathname === "/t.html") { res.setHeader("content-type", "text/html"); res.end(page_html); return; }
    const file = resolve(root, "." + url.pathname);
    if (!file.startsWith(root + sep)) { res.writeHead(403).end(); return; }
    try {
      res.setHeader("content-type", types[file.slice(file.lastIndexOf("."))] || "application/octet-stream");
      res.end(await readFile(file));
    } catch { res.writeHead(404).end(); }
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  base = `http://127.0.0.1:${server.address().port}`;
});
after(async () => { await browser?.close(); server?.close(); });

test("a finished turn shows no step line; a failed step keeps one that opens the steps; a running turn names its step", async () => {
  const context = await browser.newContext({ viewport: { width: 900, height: 900 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  const turn = (key) => page.locator(".turn").nth(["ok", "bad", "offer", "said", "live"].indexOf(key));

  assert.equal(await turn("ok").locator(".work").isVisible(), false, "work that went right has no line");
  assert.equal(await page.getByText(/more step/).count(), 0);
  assert.equal(await turn("ok").locator(".prose.answer").innerText(), "Written.");

  const head = turn("bad").locator(".work-head");
  assert.equal(await head.isVisible(), true, "a failed step keeps its line");
  assert.equal(await head.innerText(), "Moving out/demo.mp4");
  await head.click();
  await turn("bad").locator('.work[data-open="true"] .act[data-status="failed"]').waitFor();
  assert.equal(await turn("bad").locator(".act").count(), 2, "the line opens every step of the block");

  assert.equal(await turn("live").locator(".working-line .shimmer").innerText(), "Rendering the video");
  assert.equal(await turn("live").locator(".act").first().isVisible(), false, "a running turn shows one line, not a stack of rows");
  assert.deepEqual(errors, []);
  await context.close();
});

test("while a turn runs, a failed step shows its line at once and a picture the agent took shows outside the folded steps", async () => {
  const context = await browser.newContext({ viewport: { width: 900, height: 900 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  await page.evaluate(() => { window.live().id = "live-box"; });
  const box = page.locator("#live-box");
  const head = box.locator(".work-head");
  await head.waitFor();
  assert.equal(await head.innerText(), "Writing notes.md", "the failed step, before the turn ends");
  assert.equal(await box.locator(".working-line .shimmer").innerText(), "Reading plan.md");
  const shot = box.locator(".act-shot");
  await shot.waitFor();
  assert.equal(await shot.evaluate((el) => !!el.closest(".work")), false, "the picture is not inside the hidden steps");
  assert.equal(await shot.isVisible(), true);
  await page.evaluate(() => window.liveTurn.closeBlocks());
  assert.equal(await shot.isVisible(), true, "and stays after the turn");
  assert.equal(await head.innerText(), "Writing notes.md");
  assert.deepEqual(errors, []);
  await context.close();
});

test("a step an app shows for review stays in sight after the turn, with its line", async () => {
  const context = await browser.newContext({ viewport: { width: 900, height: 900 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  await page.evaluate(() => window.review());
  const box = page.locator("#review-box");
  assert.equal(await box.locator(".work-head").innerText(), "Proposed design change");
  assert.equal(await box.locator(".act-line").isVisible(), true, "the row to open the review is visible");
  assert.deepEqual(errors, []);
  await context.close();
});

test("a finished turn that took steps says how long it worked, and that line opens and closes its steps", async () => {
  const context = await browser.newContext({ viewport: { width: 900, height: 900 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  const ok = page.locator(".turn").nth(0);
  const line = ok.locator(".worked");
  assert.equal(await line.innerText(), "Worked for 1m 12s");
  assert.equal(await ok.locator(".act").first().isVisible(), false, "the steps stay folded");
  await line.click();
  await ok.locator('.work[data-open="true"] .act').first().waitFor({ state: "visible" });
  assert.equal(await line.getAttribute("aria-expanded"), "true");
  await line.click();
  await page.waitForFunction(() => document.querySelectorAll(".turn")[0].querySelectorAll('.work[data-open="true"]').length === 0);
  assert.equal(await page.locator(".turn").nth(4).locator(".worked").count(), 0, "a running turn has no such line");
  // Live: the turn's own time when it ends; a turn with no step says nothing.
  await page.evaluate(() => { window.live(); window.liveTurn.done({ ok: true, answer: "Done.", elapsed_ms: 4200 }); });
  assert.equal(await page.evaluate(() => window.liveTurn.agent.querySelector(".worked")?.textContent), "Worked for 4s");
  assert.equal(await page.evaluate(async () => {
    const { Thread } = await import("/js/conversation.js");
    const box = document.createElement("div");
    document.body.append(box);
    const turn = new Thread(box, box, window.view.api || {}).storedTurnView({ input: "Hi", index: 3, answer: "Hello.", elapsed_ms: 3000 });
    return turn.el.querySelectorAll(".worked").length;
  }), 0, "a turn with no step says nothing");
  assert.equal(await page.evaluate(async () => (await import("/js/conversation.js")).workedFor(3725000)), "1h 2m");
  await page.evaluate(() => window.review());
  assert.equal(await page.locator("#review-box .worked").count(), 0, "a step to review stays open by itself: no line that opens nothing");
  assert.deepEqual(errors, []);
  await context.close();
});

test("a section an agent offered opens from its turn, once, also when the answer forgot it", async () => {
  const page = await browser.newPage();
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  const links = (n) => page.locator(".turn").nth(n).locator("a.app-link");
  assert.deepEqual(await links(2).allInnerTexts(), ["Goods & more"], "offered twice, one way to it");
  assert.equal(await links(2).getAttribute("data-place"), "section/s-1");
  assert.deepEqual(await links(3).allInnerTexts(), ["Goods"], "the answer's own link is enough");
  assert.equal(await page.locator(".turn").nth(3).locator(".turn-links").count(), 0);
  await page.close();
});
