import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createRequire } from "node:module";
import { createServer } from "node:http";
import { mkdir, readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";

const { webkit } = createRequire(import.meta.url)("playwright-core");
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
let browser;
before(async () => { browser = await webkit.launch({ headless: true }); });
after(async () => { await browser?.close(); });

// The first screen of a window with only agents and none yet, on the real page: the question, the
// chat's message box and three examples. The app's `ark.newAgent({ start })` is a stand-in here.
async function fixture(run, { viewport = { width: 1100, height: 760 }, scheme = "light" } = {}) {
  const project = { id: "a", name: "Notes", workspace: "/notes" };
  const chats = [{ id: "chat-a", title: "First draft", project: "a" }, { id: "chat-b", title: "Second draft", project: "a" }];
  let current = chats[0];
  const summary = (chat = current) => ({ name: "Notes", tagline: "", model: "mock", grants: [], project, session: { ...chat, turns: 0 }, location: { runtime: "fixture", project: "a", session: chat.id }, execution_mode: "auto", execution_mode_revision: 0 });
  const agents = [];
  const boards = [];
  const errors = [], calls = [], uploads = new Map(), events = new Set();
  let pending = 0;
  const rpc = async (method, params) => {
    calls.push({ method, params });
    if (method === "hello") return { summary: summary(), ui: {}, commands: [], seq: 0, working: [], approvals: [], runtime: "fixture", images: true };
    if (method === "summary") return summary();
    if (method === "execution_mode" || method === "chat_execution_mode") return { ...summary(), execution_mode: params.mode, execution_mode_revision: 1 };
    if (method === "projects") return [{ ...project, current: true }];
    if (method === "folder_sections") return { sections: [], offers: [] };
    if (method === "folder_plugins") return { plugins: [] };
    if (method === "agents") return structuredClone(agents);
    if (method === "groups") return [];
    if (method === "folder_board") {
      if (params.op === "list") return { boards, items: [], tasks: {} };
      const made = { id: `b-${boards.length + 1}`, goal: params.input.goal, created_ms: 1, body: "" };
      boards.push(made);
      return made;
    }
    if (method === "folder_schedule") return [];
    if (method === "agent_chats") return [];
    if (method === "sessions") return chats.map((c) => ({ ...c, turns: 1, updated_at: Date.now() }));
    if (method === "chat_read") return { summary: summary(chats.find((c) => c.id === params.session)), transcript: [], approvals: [], running: null };
    if (method === "open_session") {
      current = chats.find((c) => c.id === params.id);
      for (const stream of events) stream.write(`data: ${JSON.stringify({ kind: "summary", summary: summary() })}\n\n`);
      return null;
    }
    if (["transcript", "plugins", "computers"].includes(method)) return [];
    if (method === "places") return { here: "This computer", places: [] };
    if (method === "attention_all") return { items: [], notes: [], away: [] };
    if (method === "dictation_status") return { status: "unavailable" };
    if (method === "context") return { total: 0, budget: 64000 };
    if (method === "send" || method === "chat_send" || method === "steer") return { started: true, queued: true };
    if (method === "resource") {
      const { operation } = params;
      const { upload, parts } = operation.input;
      const background = { "project:grants": [], "project:skills": [], "project:board": null, "project:schedules": [], "process:processes": [], "project:focus": null };
      const key = `${params.ref.kind}:${operation.kind}`;
      if (Object.hasOwn(background, key)) return background[key];
      if (operation.kind === "agent_conversations") return [];
      if (operation.kind === "upload_parts") {
        const names = uploads.get(upload) || new Set();
        for (const part of parts) names.add(part.path.split("/")[0]);
        uploads.set(upload, names);
        return null;
      }
      if (operation.kind === "upload_add") {
        const names = [...uploads.get(upload)].sort();
        return { added: names, as: Object.fromEntries(names.map((n) => [n, n])) };
      }
      if (operation.kind === "upload_cancel") return null;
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
    } catch (error) { errors.push(error.message); res.writeHead(500, { "content-type": "application/json" }); res.end(JSON.stringify({ ok: false, error: error.message })); }
    finally { pending--; }
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const context = await browser.newContext({ viewport, reducedMotion: "no-preference", colorScheme: scheme });
  const page = await context.newPage(); page.setDefaultTimeout(5000);
  if (scheme === "dark") await context.addInitScript(() => localStorage.setItem("ark-theme", "dark"));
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
    await page.locator("#app.ready").waitFor();
    await page.evaluate(() => {
      window.started = [];
      window.answers = [];
      window.ark.view({ id: "agent-chat", agentConversation: true, title: "Agent", render() { return {}; } });
      window.ark.newAgent({ assistant: false, open() {}, start(message) {
        window.started.push(message);
        return new Promise((ok, no) => window.answers.push({ ok, no }));
      } });
      window.ark.refreshSidebar();
    });
    await run(page, { calls, settle, agents });
    await settle();
    assert.deepEqual(errors, []);
  } catch (error) {
    console.error({ errors, calls: calls.slice(-8) });
    throw error;
  } finally {
    await context.close(); for (const stream of events) stream.end(); server.closeAllConnections(); await new Promise((ok) => server.close(ok));
  }
}

const shot = async (page, name) => {
  if (!process.env.ARK_UI_SHOTS) return;
  await mkdir(process.env.ARK_UI_SHOTS, { recursive: true });
  await page.screenshot({ path: resolve(process.env.ARK_UI_SHOTS, `${name}.png`), animations: "disabled" });
};
const first = (page) => page.locator("#no-agents");
const box = (page) => first(page).locator("textarea");
const send = (page) => first(page).getByRole("button", { name: "Send" });
const examples = (page) => first(page).locator(".first-example");
const started = (page) => page.evaluate(() => window.started.map(({ text, images }) => ({ text, images: images.map((i) => i.path) })));
const answer = (page, value) => page.evaluate((value) => { const a = window.answers.at(-1); value === "fail" ? a.no(new Error("Load failed")) : a.ok(value); }, value);

const dropFile = (page) => page.evaluate(async () => {
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 16;
  const data = new DataTransfer();
  data.items.add(new File([await new Promise((ok) => canvas.toBlob(ok, "image/png"))], "shelf.png", { type: "image/png" }));
  const main = document.querySelector(".main");
  for (const kind of ["dragenter", "dragover", "drop"]) main.dispatchEvent(new DragEvent(kind, { dataTransfer: data, bubbles: true, cancelable: true }));
});

test("with no agent: one question, the message box focused, three examples and nothing else", () => fixture(async (page) => {
  await first(page).waitFor();
  assert.equal(await first(page).locator(".empty-line").innerText(), "What do you need?");
  await page.waitForFunction(() => document.activeElement?.matches("#no-agents textarea"));
  assert.equal(await examples(page).count(), 3);
  assert.equal(await first(page).locator(".empty-action").count(), 0, "no New agent button");
  assert.equal(await page.locator("#composer").isVisible(), false, "the hidden assistant's box is not there");
  assert.equal(await send(page).isDisabled(), true);
}));

test("an example fills the box and does not send, and never replaces the person's own words", () => fixture(async (page) => {
  const words = await examples(page).first().innerText();
  await examples(page).first().click();
  assert.equal(await box(page).inputValue(), words);
  assert.deepEqual(await started(page), []);
  await examples(page).nth(1).click();
  assert.equal(await box(page).inputValue(), await examples(page).nth(1).innerText(), "one example gives way to another");
  await box(page).fill("Count the flour sacks");
  assert.equal(await examples(page).first().isVisible(), false);
}));

test("Send pressed twice while it is slow starts once; the words stay until it is taken", () => fixture(async (page) => {
  await box(page).fill("Price list");
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await send(page).click({ force: true });
  assert.deepEqual(await started(page), [{ text: "Price list", images: [] }]);
  assert.equal(await box(page).inputValue(), "Price list");
  assert.equal(await send(page).isDisabled(), true);
  assert.equal(await first(page).locator(".first").getAttribute("aria-busy"), "true");
  await answer(page, true);
  await page.waitForFunction(() => !document.querySelector("#no-agents textarea").value);
}));

test("a failed start (offline too) keeps the words, says one line, and Send tries again", () => fixture(async (page, { agents }) => {
  await box(page).fill("Price list");
  await page.keyboard.press("Enter");
  await answer(page, "fail");
  await first(page).getByRole("alert").waitFor();
  assert.equal(await first(page).getByRole("alert").innerText(), "Could not start. Try again.");
  assert.equal(await box(page).inputValue(), "Price list");
  // The agent was made but the message was not: the screen stays with the words.
  agents.push({ project: "a", project_name: "Notes", name: "helper", title: "Helper", role: "", state: "idle", asking: false, running: [], updated_ms: Date.now(), preview: "" });
  await page.evaluate(() => window.ark.refreshSidebar());
  await page.locator('#agents .agent-btn[data-name="helper"]').first().waitFor({ state: "attached" });
  assert.equal(await box(page).isVisible(), true);
  await send(page).click();
  assert.equal(await first(page).getByRole("alert").count(), 0);
  assert.equal((await started(page)).length, 2);
}));

test("turning back (the sheet closed) keeps the words and says nothing", () => fixture(async (page) => {
  await box(page).fill("Price list");
  await page.keyboard.press("Enter");
  await answer(page, false);
  await page.waitForFunction(() => !document.querySelector("#no-agents [aria-busy=true]"));
  assert.equal(await box(page).inputValue(), "Price list");
  assert.equal(await first(page).getByRole("alert").count(), 0);
  assert.equal(await send(page).isDisabled(), false);
}));

test("a picture added before sending goes along, once", () => fixture(async (page) => {
  await first(page).waitFor();
  await page.waitForFunction(() => window.ark.at(window.ark.summary().location).taskImages());
  await dropFile(page);
  await first(page).locator(".thumb-chip").waitFor();
  await box(page).fill("What is on this shelf?");
  await page.keyboard.press("Enter");
  assert.deepEqual(await started(page), [{ text: "What is on this shelf?", images: ["shelf.png"] }]);
  assert.equal(await first(page).locator(".thumb-chip").count(), 1, "kept while it is on its way");
  await answer(page, true);
  await first(page).locator(".thumb-chip").waitFor({ state: "detached" });
}));

test("keyboard only: an example is reached with Tab, filled with Enter, sent with Enter", () => fixture(async (page) => {
  await page.waitForFunction(() => document.activeElement?.matches("#no-agents textarea"));
  for (let i = 0; i < 6 && !(await page.evaluate(() => document.activeElement.matches(".first-example"))); i++) await page.keyboard.press("Alt+Tab");
  await page.keyboard.press("Enter");
  assert.equal(await page.evaluate(() => document.activeElement.matches("#no-agents textarea")), true);
  await page.keyboard.press("Enter");
  assert.equal((await started(page)).length, 1);
}));

test("leaving for Settings and coming back shows the first screen again, with the words", () => fixture(async (page) => {
  await box(page).fill("Price list");
  await page.evaluate(() => { window.ark.view({ id: "other", title: "Other", render(el) { el.textContent = "Other"; return {}; } }); window.ark.openView("other"); });
  await first(page).waitFor({ state: "hidden" });
  await page.evaluate(() => window.ark.showConversation());
  await first(page).waitFor({ state: "visible" });
  assert.equal(await box(page).inputValue(), "Price list");
}));

test("390px: it fits, the box is at the bottom under the examples", () => fixture(async (page) => {
  await first(page).waitFor();
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  const composer = await first(page).locator(".composer").boundingBox();
  const last = await examples(page).last().boundingBox();
  assert.ok(last.y + last.height <= composer.y, "examples above the box");
  assert.ok(composer.y + composer.height > 844 - 60, "box at the bottom");
  await shot(page, "first-new-390");
}, { viewport: { width: 390, height: 844 } }));

test("Now, Plan and Notes, empty: one line and one action that works with no agent and no AI", () => fixture(async (page, { calls }) => {
  await first(page).waitFor();
  const open = async (view, line) => {
    await page.evaluate((view) => window.ark.openView(view), view);
    await page.locator("#stage .empty-line:visible", { hasText: line }).waitFor();
    assert.equal(await page.locator("#stage .empty-action:visible").count(), 1, view);
    await page.locator("#stage .empty-action:visible").click();
  };
  await open("plan", "Nothing planned");
  await page.getByRole("button", { name: "Cancel" }).click();
  await open("notes", "Write a goal");
  await page.waitForFunction(() => document.querySelector("#stage input, #stage textarea"));
  assert.ok(calls.some((c) => c.method === "folder_board" && c.params.op === "board_add"));
  await open("now", "Nothing needs you");
  await first(page).waitFor({ state: "visible" });
  await page.waitForFunction(() => document.activeElement?.matches("#no-agents textarea"));
}));

test("the examples end at the box's edges, and no project menu shows until there is an agent", () => fixture(async (page, { agents }) => {
  await first(page).waitFor();
  const composer = await first(page).locator(".composer").boundingBox();
  const boxes = await examples(page).evaluateAll((els) => els.map((el) => el.getBoundingClientRect().toJSON()));
  assert.ok(Math.abs(Math.min(...boxes.map((b) => b.left)) - composer.x) <= 1, "left edge");
  assert.ok(Math.abs(Math.max(...boxes.map((b) => b.right)) - (composer.x + composer.width)) <= 1, "right edge");
  assert.equal(await page.locator("#agents-scope").isVisible(), false);
  agents.push({ project: "a", project_name: "Notes", name: "helper", title: "Helper", role: "", state: "idle", asking: false, running: [], updated_ms: Date.now(), preview: "" });
  await page.evaluate(() => window.ark.refreshSidebar());
  await page.locator("#agents-scope").waitFor({ state: "visible" });
}, { viewport: { width: 1280, height: 820 } }));
