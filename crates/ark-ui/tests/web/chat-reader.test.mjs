import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";

import { webkit } from "./browser.mjs";
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
let browser;
before(async () => { browser = await webkit.launch({ headless: true }); });
after(async () => { await browser?.close(); });

// The real page over a runtime that records its calls, with an agent's chat mounted the way Desktop
// mounts one (its files at the agent's chat location, ADR 0124).
async function fixture(run) {
  const project = { id: "a", name: "Notes", workspace: "/notes" };
  const chat = { id: "chat-a", title: "First draft", project: "a" };
  const summary = () => ({ name: "Notes", tagline: "", model: "mock", grants: [], project, session: { ...chat, turns: 0 }, location: { runtime: "fixture", project: "a", session: chat.id }, execution_mode: "auto", execution_mode_revision: 0 });
  const errors = [], calls = [], events = new Set();
  let pending = 0;
  const rpc = async (method, params) => {
    calls.push({ method, params });
    if (method === "hello") return { summary: summary(), ui: {}, commands: [], seq: 0, working: [], approvals: [], runtime: "fixture", file_kinds: { png: "image", md: "markdown", docx: "document", pdf: "pdf", xlsx: "sheet" }, kind_nouns: { image: "Image", markdown: "Markdown", document: "Document", pdf: "PDF", sheet: "Spreadsheet" }, agent_chat_files: true };
    if (method === "summary") return summary();
    if (method === "projects") return [{ ...project, current: true }];
    if (method === "sessions") return [{ ...chat, turns: 1, updated_at: Date.now() }];
    if (method === "chat_read") return { summary: summary(), transcript: [], approvals: [], running: null };
    if (["transcript", "plugins", "computers"].includes(method)) return [];
    if (method === "places") return { here: "This computer", places: [] };
    if (method === "folder_schedule") return [];
    if (method === "folder_documents") return { documents: [], more: 0 };
    if (method === "folder_plugins") return { plugins: [] };
    if (method === "folder_sections") return { sections: [], offers: [] };
    if (method === "attention_all") return { items: [], notes: [], away: [] };
    if (method === "dictation_status") return { status: "unavailable" };
    if (method === "plan_usage") return { plans: [] };
    if (method === "context") return { total: 0, budget: 64000 };
    if (method === "resource") {
      const { operation } = params;
      const background = { "project:grants": [], "project:skills": [], "project:board": null, "project:schedules": [], "process:processes": [] };
      const key = `${params.ref.kind}:${operation.kind}`;
      if (Object.hasOwn(background, key)) return background[key];
      const id = params.ref.id;
      if (["file_read", "file_version", "file_probe"].includes(operation.kind)) {
        if (id.startsWith("missing")) throw Error(`${id.split("/").pop()} is not in ec`);
        if (operation.kind === "file_version") return { version: "v1" };
        if (id.endsWith(".md")) return { path: id, kind: "markdown", text: "# Cost routing\n\nHeavy work goes to the Mac.\n", version: "v1" };
        return { path: id, kind: "text", text: "name,stage\n", version: "v1" };
      }
      if (["subscribe", "unsubscribe"].includes(operation.kind)) return {};
      if (operation.kind === "focus") return null;
    }
    throw Error(`Unexpected RPC ${method} ${params?.operation?.kind || ""}`);
  };
  const server = createServer(async (req, res) => {
    pending++;
    try {
      if (req.url === "/manifest.webmanifest") { res.setHeader("content-type", "application/manifest+json"); res.end(JSON.stringify({ name: "Fixture", start_url: "/index.html" })); return; }
      if (req.url === "/events") { res.writeHead(200, { "content-type": "text/event-stream" }); res.write(": ready\n\n"); events.add(res); req.on("close", () => events.delete(res)); return; }
      if (req.url === "/session") { res.setHeader("content-type", "application/json"); res.end(JSON.stringify({ signed_in: true, pairing: false })); return; }
      if (req.url === "/rpc") {
        let body = ""; for await (const chunk of req) body += chunk;
        const { method, params } = JSON.parse(body);
        res.setHeader("content-type", "application/json"); res.end(JSON.stringify({ ok: true, result: await rpc(method, params) })); return;
      }
      const pathname = new URL(req.url, "http://fixture").pathname;
      const path = resolve(root, `.${pathname === "/" ? "/index.html" : pathname}`);
      assert.ok(path.startsWith(root.endsWith(sep) ? root : root + sep));
      res.setHeader("content-type", path.endsWith(".js") ? "text/javascript" : path.endsWith(".css") ? "text/css" : "text/html");
      res.end(await readFile(path));
    } catch (error) { res.writeHead(500, { "content-type": "application/json" }); res.end(JSON.stringify({ ok: false, error: error.message })); }
    finally { pending--; }
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const context = await browser.newContext({ viewport: { width: 1100, height: 760 } });
  const page = await context.newPage(); page.setDefaultTimeout(5000);
  page.on("pageerror", (error) => errors.push(error.message));
  const settle = async () => {
    let previous = -1;
    for (let i = 0; i < 100; i++) {
      await page.waitForTimeout(20);
      if (pending === 0 && previous === calls.length) return;
      previous = calls.length;
    }
    throw Error("Fixture RPCs did not settle");
  };
  try {
    await page.goto(`http://127.0.0.1:${server.address().port}/index.html`);
    await page.locator("#input").waitFor();
    await page.evaluate(() => {
      const mount = document.createElement("div");
      mount.style.cssText = "position:fixed;inset:0;display:flex;z-index:1000";
      document.body.append(mount);
      const own = window.ark.summary().location;
      window.sent = [];
      window.view = window.ark.chatView(mount, {
        submit: async (text) => { window.sent.push(text); },
        location: () => own,
        fileLocation: () => ({ ...own, session: "agent-chat" }),
      });
      window.view.render([]);
      mount.firstElementChild.style.flex = "1";
    });
    await run(page, { calls, settle });
    await settle();
    assert.deepEqual(errors.filter((e) => !/ is not in ec$/.test(e)), []);
  } catch (error) {
    console.error({ errors, calls: calls.slice(-8) });
    throw error;
  } finally {
    await context.close(); for (const stream of events) stream.end(); server.closeAllConnections(); await new Promise((ok) => server.close(ok));
  }
}

const reads = (calls) => calls
  .filter((c) => c.method === "resource" && c.params.ref.kind === "file" && c.params.operation.kind === "file_read")
  .map((c) => `${c.params.ref.location.session}:${c.params.ref.id}`);

const draw = (page, answer, files = ["notes/cost-routing.md", "product/crm.xlsx"]) =>
  page.evaluate((t) => window.view.render([t]), { key: "t1", index: 0, input: "where does work go", answer, activity: [{ kind: "result", files }] });

const ANSWER = "Noted in [Cost routing on the Mac](notes/cost-routing.md), next to [the crm](product/crm.xlsx).";
const reader = ".chat-view .reader";

test("a document link opens the reader over the thread and the composer stays", () => fixture(async (page, { calls, settle }) => {
  await draw(page, ANSWER);
  const link = page.locator(".chat-view a.file-link", { hasText: "Cost routing" });
  assert.equal(await link.locator("svg").count(), 1, "a document link shows the document mark");
  assert.equal(await page.locator(".chat-view a.file-link", { hasText: "the crm" }).locator("svg").count(), 0, "a sheet link is a plain link");
  await link.click();
  await page.locator(`${reader} .md-page h2`, { hasText: "Cost routing" }).waitFor();
  assert.equal(await page.locator(`${reader} .reader-title`).textContent(), "Cost routing on the Mac");
  assert.equal(await page.locator(".pane-tab").count(), 0, "no side pane tab");
  await settle();
  assert.deepEqual([...new Set(reads(calls))], ["agent-chat:notes/cost-routing.md"]);
  const box = await page.evaluate(async () => {
    await Promise.all(document.querySelector(".chat-view .reader").getAnimations().map((a) => a.finished));
    const r = document.querySelector(".chat-view .reader").getBoundingClientRect();
    const f = document.querySelector(".chat-view form.composer").getBoundingClientRect();
    return { readerBottom: r.bottom, composerTop: f.top, composerVisible: f.height > 0 };
  });
  assert.ok(box.composerVisible && box.readerBottom <= box.composerTop + 1, JSON.stringify(box));
}));

test("Esc and the close button bring the thread back and focus the opener", () => fixture(async (page) => {
  await draw(page, ANSWER);
  const link = page.locator(".chat-view a.file-link", { hasText: "Cost routing" });
  await link.click();
  await page.locator(`${reader} .md-page`).waitFor();
  await page.keyboard.press("Escape");
  await page.locator(reader).waitFor({ state: "hidden" });
  assert.equal(await page.evaluate(() => document.activeElement?.textContent), "Cost routing on the Mac");
  await link.click();
  await page.locator(`${reader} .md-page`).waitFor();
  await page.locator(`${reader} .reader-close`).click();
  await page.locator(reader).waitFor({ state: "hidden" });
}));

test("a few files are links: none twice, a name in the answer opens its file, and more than three stay cards", () => fixture(async (page) => {
  await draw(page, "Wrote [the notes](notes/cost-routing.md) and `crm.xlsx`, not `other.md`.");
  assert.equal(await page.locator(".chat-view .file-card").count(), 0, "both are linked in the answer");
  await page.locator(".chat-view a.file-link", { hasText: "crm.xlsx" }).click();
  await page.locator(".pane-tab").first().waitFor();
  assert.equal(await page.locator(".chat-view .prose.answer > p > code").textContent(), "other.md", "a file the turn did not write stays words");
  await draw(page, "Done.");
  const row = page.locator(".chat-view .turn-files.few").last();
  assert.equal(await row.locator(".file-card").count(), 2);
  const looks = await row.locator(".file-card").first().evaluate((el) => [getComputedStyle(el).backgroundColor, getComputedStyle(el.querySelector(".file-card-name")).textDecorationLine, el.getBoundingClientRect().height]);
  assert.deepEqual(looks, ["rgba(0, 0, 0, 0)", "underline", 28]);
}));

test("the turn's document card opens the reader; a sheet card opens the side pane", () => fixture(async (page) => {
  await draw(page, "Done.");
  await page.locator('.chat-view .file-card[aria-label="Open cost-routing.md"]').click();
  await page.locator(`${reader} .md-page`).waitFor();
  assert.equal(await page.locator(`${reader} .reader-title`).textContent(), "cost-routing");
  await page.keyboard.press("Escape");
  await page.locator('.chat-view .file-card[aria-label="Open crm.xlsx"]').click();
  await page.locator(".pane-tab").first().waitFor();
  assert.equal(await page.locator(reader).isVisible(), false);
}));

test("sending a message while reading closes the reader", () => fixture(async (page) => {
  await draw(page, ANSWER);
  await page.locator(".chat-view a.file-link", { hasText: "Cost routing" }).click();
  await page.locator(`${reader} .md-page`).waitFor();
  await page.locator(".chat-view form.composer textarea").fill("thanks");
  await page.locator(".chat-view form.composer textarea").press("Enter");
  await page.locator(reader).waitFor({ state: "hidden" });
  assert.deepEqual(await page.evaluate(() => window.sent), ["thanks"]);
}));

test("a document that is not there says so inside the reader", () => fixture(async (page) => {
  await draw(page, "See [the plan](missing/plan.md).");
  await page.locator(".chat-view a.file-link").click();
  await page.locator(reader, { hasText: "plan.md is not in ec" }).waitFor();
  assert.equal(await page.locator(`${reader} button`, { hasText: "Retry" }).count(), 1);
}));

test("Esc in the reader never reaches the window, where it would stop the turn", () => fixture(async (page) => {
  await draw(page, ANSWER);
  await page.evaluate(() => { window.escapes = 0; document.addEventListener("keydown", (e) => { if (e.key === "Escape") window.escapes++; }); });
  await page.locator(".chat-view a.file-link", { hasText: "Cost routing" }).click();
  await page.locator(`${reader} .md-page`).waitFor();
  await page.locator(`${reader} .md-page p`).click();
  await page.keyboard.press("Escape");
  assert.equal(await page.locator(reader).isVisible(), true, "the first Esc leaves the document's text");
  await page.keyboard.press("Escape");
  await page.locator(reader).waitFor({ state: "hidden" });
  assert.equal(await page.evaluate(() => window.escapes), 0);
}));

test("the thread behind the reader is out of reach, and a question leaves the document's end clear", () => fixture(async (page) => {
  await draw(page, ANSWER);
  await page.locator(".chat-view a.file-link", { hasText: "Cost routing" }).click();
  await page.locator(`${reader} .md-page`).waitFor();
  assert.equal(await page.evaluate(() => document.querySelector(".chat-view .scroller").inert), true);
  await page.evaluate(() => document.documentElement.style.setProperty("--asks-room", "100px"));
  assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector(".chat-view .reader .md-page")).paddingBottom), "148px");
  await page.keyboard.press("Escape");
  assert.equal(await page.evaluate(() => document.querySelector(".chat-view .scroller").inert), false);
}));

test("a chat that is itself the open view shows its reader", () => fixture(async (page) => {
  await page.evaluate(() => {
    document.querySelector(".app").dataset.view = "agent";
    document.querySelector(".stage").hidden = false;
    document.querySelector(".stage").append(document.querySelector(".chat-view").parentElement);
  });
  await draw(page, ANSWER);
  await page.locator(".chat-view a.file-link", { hasText: "Cost routing" }).click();
  await page.locator(`${reader} .md-page`).waitFor();
  assert.equal(await page.locator(reader).isVisible(), true);
  assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector(".stage .chat-surface")).position), "relative");
}));

test("Esc after a click on the title or a margin still closes only the reader", () => fixture(async (page) => {
  await draw(page, ANSWER);
  await page.evaluate(() => { window.escapes = 0; document.addEventListener("keydown", (e) => { if (e.key === "Escape") window.escapes++; }); });
  await page.locator(".chat-view a.file-link", { hasText: "Cost routing" }).click();
  await page.locator(`${reader} .md-page`).waitFor();
  await page.locator(`${reader} .reader-title`).click();
  await page.keyboard.press("Escape");
  await page.locator(reader).waitFor({ state: "hidden" });
  assert.equal(await page.evaluate(() => window.escapes), 0);
}));

test("a link written ./path opens the same file, and a closed chat ends its reader's view", () => fixture(async (page, { calls, settle }) => {
  await draw(page, "See [the routing](./notes/cost-routing.md).");
  await page.locator(".chat-view a.file-link").click();
  await page.locator(`${reader} .md-page`).waitFor();
  await settle();
  assert.deepEqual([...new Set(reads(calls))], ["agent-chat:notes/cost-routing.md"]);
  await page.evaluate(() => window.view.dispose());
  await settle();
  assert.equal(await page.locator(reader).isVisible(), false);
  assert.ok(calls.some((c) => c.method === "resource" && c.params.operation.kind === "unsubscribe" && c.params.ref.id === "notes/cost-routing.md"), "the file view ended");
}));

test("a question that comes while the reader is open leaves the keys in the reader", () => fixture(async (page) => {
  await draw(page, ANSWER);
  await page.locator(".chat-view a.file-link", { hasText: "Cost routing" }).click();
  await page.locator(`${reader} .md-page h2`, { hasText: "Cost routing" }).waitFor();
  await page.waitForFunction(() => document.activeElement?.closest(".chat-view .reader"));
  await page.evaluate(() => window.view.render([{
    key: "t2", index: 1, input: "write it down", streaming: "", working: { label: "Working", since: Date.now() },
    approvals: [{ id: "q1", request: { action: "files.write" }, title: "Write notes/plan.md", choices: ["allow", "deny"] }],
  }]));
  await page.locator(".chat-view .approval[data-id='q1']").waitFor();
  await page.evaluate(() => new Promise((ok) => requestAnimationFrame(() => requestAnimationFrame(ok))));
  assert.ok(await page.evaluate(() => document.activeElement?.closest(".chat-view .reader")), "the reader keeps the keys");
}));
