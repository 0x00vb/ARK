// Live-use findings (product audit 2026-11-29). L7: a question offers Allow and Not now, with
// "Always allow this" small under them, and the tray never covers the agent's last lines. L6: a
// message another agent wrote is drawn on the agents' side with its face, not as the person's.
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

// The choices as ark-interact gives them (`approval_choices`).
const CHOICES = [
  { label: "Allow", decision: "allow_once" },
  { label: "Not now", decision: "deny" },
  { label: "Always allow this", decision: "allow_always" },
];
const ANSWER = Array.from({ length: 40 }, (_, n) => `Line ${n + 1} of the answer.`).join("\n\n") + "\n\nThe last line.";

const page_html = `<!doctype html><link rel="stylesheet" href="/app.css">
<style>html, body { height: 100%; margin: 0; } .app { position: relative; height: 100%; display: flex; } #host { flex: 1; min-width: 0; display: flex; } #host > * { flex: 1; min-width: 0; }</style>
<div class="app" data-view="agents"><div id="host"></div><div class="asks" id="asks"></div></div>
<script type="module">
import { chatView } from "/js/chat-view.js";
import { approvalCard } from "/js/conversation.js";
import { watchAsks } from "/js/chat-surface.js";
const api = {
  call: async () => ({}), toast() {}, on() { return () => {}; }, openFile() {}, popover() {}, ready() {},
  dictationRoute: () => ({ place: "", session: "s", runtime: "fixture" }),
  summary: () => ({ session: { id: "s" }, location: { runtime: "fixture", project: "p", session: "s" } }),
  pendingPlace: () => null, hereName: () => "This computer",
};
watchAsks(document.getElementById("asks"));
window.view = chatView(document.getElementById("host"), api, { submit: async () => {} });
window.view.render([{ key: "a", input: "Write it", answer: ${JSON.stringify(ANSWER)} }]);
window.decided = [];
window.fromAgent = () => window.view.render([{ key: "b", input: "Translate the email to Spanish.", answer: "Done.", from: { name: "Ana", avatar: () => Object.assign(document.createElement("span"), { className: "face-fixture" }) } }]);
window.ask = () => document.getElementById("asks").append(approvalCard(
  { id: "q1", request: { action: "files.write", agent: "Lucia" }, title: "Lucia wants to:", line: "Save spanish.docx", choices: ${JSON.stringify(CHOICES)} },
  (id, d) => window.decided.push(d), api));
window.ready = true;
</script>`;

const surface_html = `<!doctype html><link rel="stylesheet" href="/app.css">
<style>html, body { height: 100%; margin: 0; } .app { position: relative; height: 100%; display: flex; flex-direction: column; } .chat-workspace { flex: 1; }</style>
<div class="app"><div class="chat-workspace"><div class="chat-layout-leaf" id="leaf"></div></div></div>
<script type="module">
import { createChatSurface } from "/js/chat-surface.js";
import { approvalCard } from "/js/conversation.js";
const api = { call: async () => ({}), toast() {}, on() { return () => {}; }, openFile() {}, popover() {} };
const s = createChatSurface({ kind: "primary", session: "s" });
document.getElementById("leaf").append(s.surface);
s.threadEl.innerHTML = ${JSON.stringify(Array.from({ length: 40 }, (_, n) => `<p>Line ${n + 1} of the answer.</p>`).join(""))};
s.scroller.scrollTop = s.scroller.scrollHeight;
window.s = s;
window.ask = () => s.asks.append(approvalCard(
  { id: "q1", request: { action: "files.write", agent: "Lucia" }, title: "Lucia wants to:", line: "Save spanish.docx", choices: ${JSON.stringify(CHOICES)} },
  () => {}, api));
window.ready = true;
</script>`;

before(async () => {
  browser = await webkit.launch({ headless: true });
  server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://x");
    if (url.pathname === "/t.html") { res.setHeader("content-type", "text/html"); res.end(page_html); return; }
    if (url.pathname === "/s.html") { res.setHeader("content-type", "text/html"); res.end(surface_html); return; }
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

async function open(viewport = { width: 900, height: 700 }, path = "/t.html") {
  const context = await browser.newContext({ viewport });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}${path}`);
  await page.waitForFunction(() => window.ready);
  return { context, page, errors };
}

test("a question offers Allow and Not now, and Always allow this is a small choice under them", async () => {
  const { context, page, errors } = await open();
  await page.evaluate(() => window.ask());
  const card = page.locator("#asks .approval");
  const buttons = (await card.locator(".approval-actions button").allInnerTexts()).map((t) => t.split("\n")[0].trim());
  assert.deepEqual(buttons, ["Allow", "Not now"]);
  const always = card.locator(".approval-always");
  assert.equal(await always.innerText(), "Always allow this");
  assert.doesNotMatch(await card.innerText(), /session/i);
  const [allow, small] = await Promise.all([card.locator(".approval-actions button").first().boundingBox(), always.boundingBox()]);
  assert.ok(small.y >= allow.y + allow.height, "Always sits under Allow");
  await always.click();
  assert.deepEqual(await page.evaluate(() => window.decided), ["allow_always"]);
  assert.deepEqual(errors, []);
  await context.close();
});

test("the tray of questions never covers the agent's last lines", async () => {
  const { context, page, errors } = await open();
  await page.evaluate(() => { const s = document.querySelector(".scroller"); s.scrollTop = s.scrollHeight; });
  await page.evaluate(() => window.ask());
  await page.waitForTimeout(150);
  const { last, tray } = await page.evaluate(() => {
    const prose = [...document.querySelectorAll(".prose.answer p")];
    return { last: prose.at(-1).getBoundingClientRect().bottom, tray: document.querySelector("#asks").getBoundingClientRect().top };
  });
  assert.ok(last <= tray, `the last line ends at ${last}, the tray starts at ${tray}`);
  assert.deepEqual(errors, []);
  await context.close();
});

test("a message from another agent is drawn on the agents' side with its name and face (L6)", async () => {
  const { context, page, errors } = await open();
  await page.evaluate(() => window.fromAgent());
  const turn = page.locator(".turn").first();
  assert.equal(await turn.locator(".user").count(), 0, "not the person's bubble");
  const peer = turn.locator(".peer");
  assert.equal(await peer.locator(".turn-author").innerText(), "Ana");
  assert.equal(await peer.locator(".face-fixture").count(), 1);
  assert.equal(await peer.locator(".bubble").innerText(), "Translate the email to Spanish.");
  const [bubble, thread] = await Promise.all([peer.locator(".bubble").boundingBox(), page.locator(".thread").boundingBox()]);
  assert.ok(bubble.x < thread.x + thread.width / 2, "on the left");
  assert.deepEqual(errors, []);
  await context.close();
});

test("a question docks on the composer, whatever its height, and never covers the last lines (L7)", async () => {
  const { context, page, errors } = await open({ width: 900, height: 700 }, "/s.html");
  await page.evaluate(() => window.ask());
  const boxes = () => page.evaluate(() => {
    const rect = (el) => el.getBoundingClientRect();
    const lines = [...document.querySelectorAll(".thread p")];
    return { last: rect(lines.at(-1)), tray: rect(document.querySelector("#asks")), composer: rect(document.querySelector("form.composer")) };
  });
  for (const rows of [1, 6]) {
    await page.evaluate((rows) => { window.s.input.rows = rows; window.s.input.value = Array(rows).fill("a line").join("\n"); }, rows);
    await page.waitForTimeout(200);
    await page.evaluate(() => { window.s.scroller.scrollTop = window.s.scroller.scrollHeight; });
    const { last, tray, composer } = await boxes();
    assert.ok(tray.bottom <= composer.top, `${rows} rows: the card ends at ${tray.bottom}, the composer starts at ${composer.top}`);
    assert.ok(composer.top - tray.bottom < 40, `${rows} rows: the card sits on the composer, not ${composer.top - tray.bottom}px above it`);
    assert.ok(last.bottom <= tray.top, `${rows} rows: the last line ends at ${last.bottom}, the card starts at ${tray.top}`);
  }
  assert.deepEqual(errors, []);
  await context.close();
});
