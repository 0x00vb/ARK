import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer } from "node:http";
import { mkdir, readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";

import { webkit } from "./browser.mjs";
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
// Set to a folder to keep pictures of what the person sees.
const pictures = process.env.ARK_UI_PICTURES;
let browser;
before(async () => { browser = await webkit.launch({ headless: true }); });
after(async () => { await browser?.close(); });

const LINE = "Waiting for Claude, until 03:20";
const waitingTurn = { index: 0, input: "Sort this week's orders by town", answer: "", activity: [], unfinished: LINE, interrupted: true, waiting: true };

// The real page over a runtime that records its calls and whose chat is at a usage limit.
async function fixture({ transcript = [], colorScheme = "light" }, run) {
  const project = { id: "a", name: "Orders", workspace: "/orders" };
  const chat = { id: "chat-a", title: "This week's orders", project: "a" };
  const summary = { name: "Orders", tagline: "", model: "mock", grants: [], project, session: { ...chat, turns: transcript.length }, location: { runtime: "fixture", project: "a", session: chat.id }, execution_mode: "auto", execution_mode_revision: 0 };
  const errors = [], calls = [], events = new Set();
  const rpc = (method, params) => {
    calls.push({ method, params });
    if (method === "hello") return { summary, ui: {}, commands: [], seq: 0, working: [], approvals: [], runtime: "fixture", file_kinds: {}, kind_nouns: {} };
    if (method === "summary") return summary;
    if (method === "projects") return [{ ...project, current: true }];
    if (method === "sessions") return [{ ...chat, turns: 1, updated_at: Date.now() }];
    if (method === "transcript") return transcript;
    if (method === "send") return { queued: true, waiting: LINE };
    if (method === "cancel") return {};
    if (["plugins", "computers", "agents"].includes(method)) return [];
    if (method === "places") return { here: "This computer", places: [] };
    if (method === "folder_schedule") return [];
    if (method === "folder_documents") return { documents: [], more: 0 };
    if (method === "folder_plugins") return { plugins: [] };
    if (method === "folder_sections") return { sections: [], offers: [] };
    if (method === "attention_all") return { items: [], notes: [], away: [] };
    if (method === "dictation_status") return { status: "unavailable" };
    if (method === "context") return { total: 0, budget: 64000 };
    return null;
  };
  const server = createServer(async (req, res) => {
    try {
      if (req.url === "/manifest.webmanifest") { res.setHeader("content-type", "application/manifest+json"); res.end(JSON.stringify({ name: "Fixture", start_url: "/index.html" })); return; }
      if (req.url === "/events") { res.writeHead(200, { "content-type": "text/event-stream" }); res.write(": ready\n\n"); events.add(res); req.on("close", () => events.delete(res)); return; }
      if (req.url === "/session") { res.setHeader("content-type", "application/json"); res.end(JSON.stringify({ signed_in: true, pairing: false })); return; }
      if (req.url === "/rpc") {
        let body = ""; for await (const chunk of req) body += chunk;
        const { method, params } = JSON.parse(body);
        res.setHeader("content-type", "application/json"); res.end(JSON.stringify({ ok: true, result: rpc(method, params) })); return;
      }
      const pathname = new URL(req.url, "http://fixture").pathname;
      const path = resolve(root, `.${pathname === "/" ? "/index.html" : pathname}`);
      assert.ok(path.startsWith(root.endsWith(sep) ? root : root + sep));
      res.setHeader("content-type", path.endsWith(".js") ? "text/javascript" : path.endsWith(".css") ? "text/css" : "text/html");
      res.end(await readFile(path));
    } catch (error) { res.writeHead(500, { "content-type": "application/json" }); res.end(JSON.stringify({ ok: false, error: error.message })); }
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const context = await browser.newContext({ viewport: { width: 1100, height: 760 }, colorScheme });
  const page = await context.newPage(); page.setDefaultTimeout(5000);
  page.on("pageerror", (error) => errors.push(error.message));
  const emit = (message) => { for (const stream of events) stream.write(`data: ${JSON.stringify({ session: chat.id, ...message })}\n\n`); };
  try {
    await page.goto(`http://127.0.0.1:${server.address().port}/index.html`);
    await page.locator("#input").waitFor();
    await run(page, { calls, emit });
    assert.deepEqual(errors, []);
  } catch (error) {
    console.error({ errors, calls: calls.slice(-8) });
    throw error;
  } finally {
    await context.close(); for (const stream of events) stream.end(); server.closeAllConnections(); await new Promise((ok) => server.close(ok));
  }
}

const send = async (page, text) => { await page.locator("#input").fill(text); await page.locator("#input").press("Enter"); };
const said = (page, text) => page.getByText(text, { exact: true });

test("a turn that ends at a limit says it waits, with Stop, and no error or Continue", () => fixture({}, async (page, { calls, emit }) => {
  emit({ kind: "turn_started", input: "Sort the orders" });
  emit({ kind: "turn_finished", ok: false, waiting: LINE, error: null, resume: false });
  const note = page.locator(".notice.limit-wait");
  await note.waitFor();
  assert.equal(await note.textContent(), `${LINE} Use another model Stop`);
  await note.getByRole("button", { name: "Use another model" }).click();
  await page.locator(".models-pop.open").waitFor();
  await page.keyboard.press("Escape");
  assert.equal(await page.locator(".notice.tone-error, .resume").count(), 0);
  await note.getByRole("button", { name: "Stop" }).click();
  await said(page, "Stopped.").waitFor();
  assert.ok(calls.some((c) => c.method === "cancel"));
}));

test("a message written during the wait waits too, and shows once when it runs", () => fixture({ transcript: [waitingTurn] }, async (page, { emit }) => {
  await page.locator(".notice.limit-wait").waitFor();
  await send(page, "and only the paid ones");
  await page.locator("[data-held] .notice.limit-wait").waitFor();
  assert.equal(await page.locator(".notice.limit-wait").count(), 1, "one line says it");
  assert.equal(await page.locator(".working-line").count(), 0, "nothing looks at work");
  emit({ kind: "turn_started", input: "Continue" });
  await page.locator(".notice.limit-wait").waitFor({ state: "detached" });
  emit({ kind: "turn_finished", ok: true, answer: "Done." });
  emit({ kind: "turn_started", input: "and only the paid ones" });
  await page.locator("[data-held]").waitFor({ state: "detached" });
  assert.equal(await said(page, "and only the paid ones").count(), 1);
}));

for (const colorScheme of ["light", "dark"]) {
  test(`a reopened chat shows its wait, ${colorScheme}`, () => fixture({ transcript: [waitingTurn], colorScheme }, async (page) => {
    await page.locator(".notice.limit-wait", { hasText: LINE }).waitFor();
    assert.equal(await page.locator(".resume").count(), 0);
    if (!pictures) return;
    await mkdir(pictures, { recursive: true });
    await page.screenshot({ path: resolve(pictures, `chat-${colorScheme}.png`), animations: "disabled" });
  }));
}
