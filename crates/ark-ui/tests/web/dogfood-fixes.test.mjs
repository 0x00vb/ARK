// Fixes from dogfooding on the owner's runtime: a failed turn says what to do in plain words, and
// the tray of questions and failures never covers the composer of a view's chat.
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

const RAW = "provider: http: error sending request for url (http://localhost:11434/api/chat)";

const SIGNED_OUT = 'provider: anthropic returned 401: {"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}';
const UNREADABLE = "serde: expected value at line 1 column 1";

const page_html = `<!doctype html><link rel="stylesheet" href="/app.css">
<style>html, body { height: 100%; margin: 0; } .app { position: relative; height: 100%; display: flex; } #host { flex: 1; min-width: 0; display: flex; } #host > * { flex: 1; min-width: 0; }</style>
<div class="app" data-view="agents"><div id="host"></div><div class="asks" id="asks"><div class="waiting" style="height:110px">tray</div></div></div>
<script type="module">
import { chatView } from "/js/chat-view.js";
const api = {
  call: async () => ({}), toast() {}, on() { return () => {}; }, openFile() {}, popover() {}, ready() {},
  dictationRoute: () => ({ place: "", session: "s", runtime: "fixture" }),
  summary: () => ({ session: { id: "s" }, location: { runtime: "fixture", project: "p", session: "s" } }),
  pendingPlace: () => null, hereName: () => "This computer",
};
window.opened = 0;
window.view = chatView(document.getElementById("host"), api, { submit: async () => {}, model: { open: () => { window.opened += 1; } } });
window.view.render([
  { key: "a", input: "Set it up", unfinished: ${JSON.stringify(RAW)} },
  { key: "b", input: "Again", unfinished: "The disk is full." },
  { key: "c", input: "Fetch", unfinished: "dns error: the page host is unknown" },
  { key: "d", input: "Sign", unfinished: ${JSON.stringify(SIGNED_OUT)} },
  { key: "e", input: "Parse", unfinished: ${JSON.stringify(UNREADABLE)} },
]);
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

async function open(viewport = { width: 1100, height: 800 }) {
  const context = await browser.newContext({ viewport });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  return { context, page, errors };
}

test("a failed turn that could not reach its model says so in plain words and offers the model menu", async () => {
  const { context, page, errors } = await open();
  const notice = page.locator(".turn").nth(0).locator(".notice.tone-error");
  assert.equal(await notice.innerText(), "That model is not available here. Pick another. Choose model");
  assert.doesNotMatch(await page.locator(".turn").nth(0).innerText(), /provider|http|11434/);
  await notice.getByRole("button", { name: "Choose model" }).click();
  assert.equal(await page.evaluate(() => window.opened), 1, "one click opens the model menu");
  // Words already written for the person stay and has no model button.
  const other = page.locator(".turn").nth(1).locator(".notice.tone-error");
  assert.equal(await other.innerText(), "The disk is full.");
  assert.equal(await other.getByRole("button").count(), 0);
  assert.equal(await page.locator(".turn").nth(2).locator(".notice.tone-error").innerText(), "dns error: the page host is unknown", "only a failure in the runtime's raw shape is reworded");
  // A raw failure never reaches the page: a sign-in and an unreadable reply show only the words.
  const signed = page.locator(".turn").nth(3).locator(".notice.tone-error");
  assert.equal(await signed.innerText(), "This AI needs you to sign in again.");
  assert.equal(await signed.getByRole("button").count(), 0);
  assert.doesNotMatch(await page.locator(".turn").nth(3).innerText(), /provider|401|\{/);
  const unreadable = page.locator(".turn").nth(4).locator(".notice.tone-error");
  assert.equal(await unreadable.innerText(), "This AI sent a reply ARK could not read. Try again.");
  assert.equal(await unreadable.getByRole("button").count(), 0);
  assert.deepEqual(errors, []);
  await context.close();
});

test("the tray of questions and failures sits above the composer of a view's chat", async () => {
  const { context, page, errors } = await open();
  const gap = () => page.evaluate(() => {
    const tray = document.querySelector("#asks").getBoundingClientRect();
    const composer = document.querySelector("form.composer").getBoundingClientRect();
    return { trayBottom: tray.bottom, composerTop: composer.top };
  });
  const { trayBottom, composerTop } = await gap();
  assert.ok(trayBottom <= composerTop, `the tray ends at ${trayBottom}, the composer starts at ${composerTop}`);
  await page.setViewportSize({ width: 1100, height: 600 });
  await page.waitForTimeout(100);
  const again = await gap();
  assert.ok(again.trayBottom <= again.composerTop, "and after the window is resized");
  await page.evaluate(() => window.view.dispose());
  assert.equal(await page.evaluate(() => document.documentElement.style.getPropertyValue("--view-dock")), "0px", "a closed chat view leaves no room reserved");
  assert.deepEqual(errors, []);
  await context.close();
});
