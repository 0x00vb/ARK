// Agents' chats side by side (ADR 0162) and context attached to a chat, on the real page with a
// mocked host. The app's view here is a small chat drawn with `chatView`, as an app's is.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createRequire } from "node:module";
import { mkdir, readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";

const { webkit } = createRequire(import.meta.url)("playwright-core");
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
const shots = process.env.ARK_UI_SHOTS;
let browser;
before(async () => { browser = await webkit.launch({ headless: true }); });
after(async () => { await browser?.close(); });

const AGENTS = [["a", "Mia"], ["b", "Writer"], ["c", "Editor"], ["a", "Scout"]].map(([project, name], i) => ({
  project, project_name: project.toUpperCase(), name, title: "", role: "", state: "idle", asking: false, running: [], updated_ms: Date.now() - i * 1000, preview: `Latest with ${name}` }));

const FAR = { project: "far-p", project_name: "FAR", name: "Ops", title: "", role: "", state: "idle", asking: false, running: [], updated_ms: Date.now() - 9000, preview: "Latest with Ops",
  place: "laptop", online: true, session: "chat-far", location: { runtime: "far", project: "far-p", session: "chat-far" } };

async function fixture(run, { width = 1440, theme = null, agents = AGENTS } = {}) {
  const context = await browser.newContext({ viewport: { width, height: 800 } });
  if (theme) await context.addInitScript((mode) => localStorage.setItem("ark-theme", mode), theme);
  const page = await context.newPage();
  page.setDefaultTimeout(5000);
  const errors = [], calls = [];
  let stream = null, rows = structuredClone(agents);
  const fail = [];
  const projects = ["a", "b", "c"].map((id) => ({ id, name: id.toUpperCase(), workspace: `/work/${id}`, current: id === "a" }));
  const summary = { name: "ARK", model: "mock", grants: [], project: projects[0], session: { id: "chat-a", title: "First", turns: 1 },
    location: { runtime: "fixture", project: "a", session: "chat-a" }, execution_mode: "auto", execution_mode_revision: 0 };
  const emit = (message) => stream?.write(`data: ${JSON.stringify(message)}\n\n`);
  const open = (project) => {
    summary.project = projects.find((p) => p.id === project);
    summary.session = { id: `chat-${project}`, title: "", turns: 1 };
    summary.location = { runtime: "fixture", project, session: `chat-${project}` };
    setTimeout(() => emit({ kind: "summary", summary: structuredClone(summary) }), 20);
  };
  const resource = ({ ref, operation }) => {
    if (operation.kind === "agent_conversations") return [];
    if (operation.kind === "submit_task") {
      if (fail.length) throw Error(fail.shift());
      return { task: "t" };
    }
    if (operation.kind === "focus") return null;
    return [];
  };
  const rpc = {
    hello: () => ({ summary, ui: {}, commands: [], seq: 0, working: [], approvals: [], runtime: "fixture" }),
    summary: () => summary,
    projects: () => projects,
    sessions: (params) => [{ id: `chat-${params.project || summary.project.id}`, title: "First", turns: 1, project: params.project || summary.project.id }],
    agents: () => rows,
    agent_chats: () => [],
    groups: () => [],
    places: () => ({ here: "This computer", places: [] }),
    attention_all: () => ({ items: [], notes: [], away: [] }),
    plugins: () => [], computers: () => [], transcript: () => [],
    context: () => ({ total: 0, budget: 1 }),
    dictation_status: () => ({ status: "unavailable" }),
    computer_unattended_get: () => ({ grant: null, apps: [], computer: null }),
    open_project: (params) => { open(params.id); return null; },
    // A chat on another computer: the window lands there a moment later.
    open_session: async ({ id }) => {
      await new Promise((done) => setTimeout(done, 600));
      summary.project = { id: "far-p", name: "FAR", workspace: "", current: true };
      summary.session = { id, title: "", turns: 1 };
      summary.location = { runtime: "far", project: "far-p", session: id };
      summary.place = { name: "laptop", state: "ok" };
      emit({ kind: "summary", summary: structuredClone(summary) });
      return null;
    },
    send: () => null,
    resource,
  };
  const server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://fixture");
    if (url.pathname === "/events") { res.writeHead(200, { "content-type": "text/event-stream" }); res.write(": ready\n\n"); stream = res; return; }
    res.setHeader("content-type", "application/json");
    if (url.pathname === "/session") return res.end(JSON.stringify({ signed_in: true }));
    if (url.pathname === "/manifest.webmanifest") return res.end("{}");
    if (url.pathname === "/rpc") {
      let raw = "";
      try { for await (const chunk of req) raw += chunk; } catch { return res.end(); }
      const { method, params } = JSON.parse(raw);
      calls.push({ method, params });
      try {
        if (!rpc[method]) throw Error(`Unknown ${method}`);
        return res.end(JSON.stringify({ ok: true, result: await rpc[method](params || {}) }));
      } catch (error) { return res.end(JSON.stringify({ ok: false, error: error.message })); }
    }
    const path = resolve(root, `.${decodeURIComponent(url.pathname)}`);
    if (!path.startsWith(root + sep)) { res.writeHead(404); return res.end(); }
    res.setHeader("content-type", path.endsWith(".css") ? "text/css" : path.endsWith(".html") ? "text/html" : "text/javascript");
    try { res.end(await readFile(path)); } catch { res.writeHead(404); res.end(); }
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const start = async () => {
    await page.locator("#agents .agent-btn").first().waitFor();
    await page.evaluate(() => {
      const drafts = new Map();
      window.ark.view({ id: "agent-chat", title: "Chat", agentConversation: true, resourceScoped: true, render(el, params, scoped) {
        const location = scoped.location;
        let current;
        const key = () => `${location.project}/${current.name}`;
        const view = scoped.chatView(el, {
          chat: () => (current?.name ? { id: key(), runtime: location.runtime, project: location.project } : null),
          submit: async (text, { context } = {}) => {
            const to = current.name;
            try {
              await scoped.call("submit_task", { agent: to, task: { objective: [text, context?.text].filter(Boolean).join("\n") } });
              context?.sent();
              drafts.delete(`${location.project}/${to}`);
            } catch (error) {
              context?.kept();
              view.set(text);
              scoped.toast(error.message);
            }
          },
        });
        view.input.addEventListener("input", () => drafts.set(key(), view.input.value));
        const update = (next) => {
          current = next;
          view.input.value = drafts.get(key()) || "";
          view.input.dispatchEvent(new Event("input"));
          view.render([{ key: "1", input: "", answer: `Chat with ${current.name}` }]);
          scoped.refreshViewTitle();
        };
        update(params);
        return { update, title: () => current.name, focusInput: () => view.focus(),
          identity: () => ({ name: current.name, title: current.name, avatar: (size) => scoped.h("span", { style: { width: `${size}px` } }), agent: { name: current.name, project: location.project, conversation: null } }),
          conversation: () => ({ surface: el.querySelector(".chat-view"), title: current.name, location }) };
      } });
    });
  };
  try {
    await page.goto(`http://127.0.0.1:${server.address().port}/index.html`);
    page.on("pageerror", (error) => errors.push(error.message));
    // WebKit reports a request cut off by a reload as a page error.
    const reload = page.reload.bind(page);
    page.reload = async () => {
      const before = errors.length;
      await reload();
      errors.push(...errors.splice(before).filter((words) => !/\/rpc due to access control checks/.test(words)));
    };
    await start();
    await run(page, { calls, fail, land: open, drop: (project) => { const old = stream; stream = null; open(project); old.end(); }, reload: async () => { await page.reload(); await start(); }, gone: (name) => { rows = rows.filter((r) => r.name !== name); } });
    assert.deepEqual(errors, []);
  } finally {
    await context.close(); stream?.end(); server.closeAllConnections();
    await new Promise((done) => server.close(done));
  }
}

const until = async (ready) => { for (let i = 0; i < 200 && !ready(); i++) await new Promise((done) => setTimeout(done, 25)); };
const agent = (page, key) => page.locator(`#agents .agent-btn[data-key="${key}"]`);
const column = (page, name) => page.locator(".beside-col", { has: page.getByText(`Chat with ${name}`, { exact: true }) });
const title = (page) => page.locator("#chat-identity .identity-name").textContent();
const names = (page) => page.locator(".beside-col:visible .thread").allTextContents().then((all) => all.map((t) => /Chat with (\w+)/.exec(t)?.[1]));
const shot = async (page, name) => { if (shots) { await mkdir(shots, { recursive: true }); await page.screenshot({ path: `${shots}/${name}.png` }); } };
const beside = async (page, name) => {
  await page.getByRole("button", { name: "Open another chat beside" }).click();
  await page.locator(".popover.open").getByRole("menuitem", { name }).click();
  await column(page, name).waitFor();
};
const sent = (calls) => calls.filter((c) => c.method === "resource" && c.params.operation.kind === "submit_task")
  .map((c) => [c.params.ref.location.project, c.params.operation.input.agent, c.params.operation.input.task.objective]);
const three = async (page) => {
  await agent(page, "a/Mia").click();
  await column(page, "Mia").waitFor();
  await beside(page, "Writer");
  await beside(page, "Editor");
};

test("three chats side by side keep their own drafts and send to their own chat", () => fixture(async (page, { calls }) => {
  await three(page);
  assert.deepEqual(await names(page), ["Mia", "Writer", "Editor"]);
  assert.equal(await page.getByRole("button", { name: "Open another chat beside" }).isHidden(), true, "three is the most");
  for (const name of ["Mia", "Writer", "Editor"]) await column(page, name).locator("textarea").fill(`to ${name}`);
  await shot(page, "three-light-1440");
  for (const name of ["Writer", "Mia"]) await column(page, name).locator("textarea").press("Enter");
  await until(() => sent(calls).length === 2);
  assert.deepEqual(sent(calls), [["b", "Writer", "to Writer"], ["a", "Mia", "to Mia"]]);
  assert.equal(await column(page, "Editor").locator("textarea").inputValue(), "to Editor");
}));

test("the focused column names the title and the sidebar; a close leaves the others", () => fixture(async (page) => {
  await three(page);
  await column(page, "Mia").locator("textarea").click();
  assert.equal(await title(page), "Mia");
  await page.waitForFunction(() => window.ark.summary().project.id === "a");
  await column(page, "Writer").locator(".thread").click();
  assert.equal(await title(page), "Writer");
  await page.waitForFunction(() => window.ark.summary().project.id === "b" && document.querySelector('#agents .agent-btn[data-key="b/Writer"]')?.getAttribute("aria-current") === "true");
  assert.deepEqual(await names(page), ["Mia", "Writer", "Editor"], "moving the window keeps the columns");
  // The sidebar: an agent already shown is focused; another replaces the focused column.
  await agent(page, "c/Editor").click();
  await page.waitForFunction(() => document.querySelector("#chat-identity .identity-name").textContent === "Editor");
  await agent(page, "a/Scout").click();
  await column(page, "Scout").waitFor();
  assert.deepEqual(await names(page), ["Mia", "Writer", "Scout"]);
  await page.getByRole("button", { name: "Close Writer" }).focus();
  await page.keyboard.press("Enter");
  assert.deepEqual(await names(page), ["Mia", "Scout"]);
  assert.equal(await page.evaluate(() => document.activeElement.closest(".beside-col")?.getAttribute("aria-label")), "Scout", "closing another column leaves the keyboard in a chat");
  await page.getByRole("button", { name: "Close Scout" }).click();
  assert.deepEqual(await names(page), ["Mia"]);
  assert.equal(await title(page), "Mia");
  assert.equal(await page.locator(".beside-head:visible").count(), 0, "one chat has no header of its own");
}));

test("the set comes back after a reload, without agents that are gone", () => fixture(async (page, { reload, gone }) => {
  await three(page);
  await reload();
  await agent(page, "a/Mia").click();
  await column(page, "Editor").waitFor();
  assert.deepEqual(await names(page), ["Mia", "Writer", "Editor"]);
  gone("Writer");
  await reload();
  await agent(page, "a/Mia").click();
  await column(page, "Editor").waitFor();
  assert.deepEqual(await names(page), ["Mia", "Editor"]);
}));

test("columns that do not fit are not offered, and a narrow window shows the focused one", () => fixture(async (page) => {
  await agent(page, "a/Mia").click();
  await column(page, "Mia").waitFor();
  await beside(page, "Writer");
  assert.equal(await page.getByRole("button", { name: "Open another chat beside" }).isHidden(), true, "a third would be under 320 px");
  for (const box of await page.locator(".beside-col:visible").evaluateAll((all) => all.map((e) => e.getBoundingClientRect().width))) assert.ok(box >= 320);
  await shot(page, "two-light-1000");
  await page.setViewportSize({ width: 800, height: 800 });
  await page.waitForFunction(() => [...document.querySelectorAll(".beside-col")].filter((e) => e.getClientRects().length).length === 1);
  assert.deepEqual(await names(page), ["Writer"]);
}, { width: 1000 }));

test("side by side with the keyboard only", () => fixture(async (page) => {
  await agent(page, "a/Mia").focus();
  await page.keyboard.press("Enter");
  await column(page, "Mia").waitFor();
  await page.getByRole("button", { name: "Open another chat beside" }).focus();
  await page.keyboard.press("Enter");
  await page.getByRole("menuitem", { name: "Writer" }).waitFor();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await column(page, "Editor").waitFor();
  assert.equal(await title(page), "Editor");
  await column(page, "Mia").locator("textarea").focus();
  assert.equal(await title(page), "Mia");
  await page.getByRole("button", { name: "Close Mia" }).focus();
  await page.keyboard.press("Enter");
  assert.deepEqual(await names(page), ["Editor"]);
  assert.equal(await page.evaluate(() => document.activeElement.tagName), "TEXTAREA");
}));

test("an agent dragged from the sidebar onto the chat opens beside it", () => fixture(async (page) => {
  await agent(page, "a/Mia").click();
  await column(page, "Mia").waitFor();
  await agent(page, "b/Writer").hover();
  await page.dragAndDrop('#agents .agent-btn[data-key="b/Writer"]', ".beside-col .thread");
  await column(page, "Writer").waitFor();
  assert.deepEqual(await names(page), ["Mia", "Writer"]);
  await page.waitForTimeout(300);
  await shot(page, "two-dark-1440");
  await page.evaluate(() => window.ark.setChip(window.ark.currentChat().id, "changes", { label: "2 comments", text: "x" }));
  await page.setViewportSize({ width: 1000, height: 800 });
  await page.waitForTimeout(300);
  await shot(page, "chip-dark-1000");
}, { theme: "dark" }));

test("focus that moves back before the window lands keeps the columns, on the focused one", () => fixture(async (page) => {
  await agent(page, "a/Mia").click();
  await column(page, "Mia").waitFor();
  await beside(page, "Writer");
  await page.waitForFunction(() => window.ark.summary().project.id === "b");
  for (const name of ["Mia", "Writer", "Mia"]) await column(page, name).locator("textarea").focus();
  await page.waitForTimeout(400);
  assert.equal(await page.evaluate(() => window.ark.summary().project.id), "a");
  assert.equal(await title(page), "Mia");
  assert.deepEqual(await names(page), ["Mia", "Writer"]);
}));

test("going to a column of another computer keeps the columns on screen and what is typed meanwhile", () => fixture(async (page) => {
  await agent(page, "a/Mia").click();
  await column(page, "Mia").waitFor();
  await beside(page, "Ops");
  await column(page, "Mia").locator("textarea").click();
  await page.waitForFunction(() => window.ark.summary().project.id === "a");
  await page.evaluate(() => {
    window.hid = 0;
    new MutationObserver(() => { if (document.querySelector("#stage").hidden) window.hid++; }).observe(document.querySelector("#stage"), { attributes: true });
  });
  await column(page, "Ops").locator("textarea").click();
  await page.keyboard.type("restart it", { delay: 80 });
  await page.waitForFunction(() => window.ark.summary().project.id === "far-p");
  await page.keyboard.type(" now", { delay: 20 });
  assert.equal(await column(page, "Ops").locator("textarea").inputValue(), "restart it now");
  assert.equal(await page.evaluate(() => window.hid), 0, "the columns never left the screen");
  assert.equal(await title(page), "Ops");
}, { agents: [...AGENTS, FAR] }));

test("a move that lands after it was given up on keeps the columns", () => fixture(async (page, { land }) => {
  await agent(page, "a/Mia").click();
  await column(page, "Mia").waitFor();
  await beside(page, "Writer");
  await page.waitForFunction(() => window.ark.summary().project.id === "b");
  land("a");
  await page.waitForFunction(() => window.ark.summary().project.id === "a");
  assert.deepEqual(await names(page), ["Mia", "Writer"]);
}));

test("an app hears of a move the window only learned on reconnecting", () => fixture(async (page, { drop }) => {
  await page.evaluate(() => { window.heard = []; window.ark.on("ark:summary", (m) => window.heard.push(m.summary.location.project)); });
  drop("b");
  await page.waitForFunction(() => window.ark.summary().project.id === "b", null, { timeout: 15000 });
  await page.waitForFunction(() => window.heard.includes("b"), null, { timeout: 2000 });
}));

test("attached context goes only with its own chat's next message, and stays when it fails", () => fixture(async (page, { calls, fail }) => {
  await agent(page, "a/Mia").click();
  await column(page, "Mia").waitFor();
  await beside(page, "Writer");
  await column(page, "Mia").locator("textarea").click();
  await page.waitForFunction(() => window.ark.currentChat()?.id === "a/Mia");
  await page.evaluate(() => { window.done = []; window.ark.setChip("a/Mia", "changes", { label: "2 comments", text: "x.js:1  one\nx.js:2  two", sent: () => window.done.push("sent") }); });
  const mine = column(page, "Mia");
  await mine.getByText("2 comments").waitFor({ timeout: 2000 }).catch(async (e) => { console.log("STATE", JSON.stringify(await page.evaluate(() => [document.querySelector("#stage").hidden, window.ark.summary().project.id, window.ark.currentChat(), [...document.querySelectorAll(".beside-col")].map((c) => [c.getClientRects().length, c.textContent, c.dataset.focused])])), calls.filter((c) => c.method === "open_project").map((c) => c.params.id).join()); throw e; });
  assert.equal(await column(page, "Writer").getByText("2 comments").count(), 0);
  await shot(page, "chip-light-1440");
  await column(page, "Writer").locator("textarea").fill("hello");
  await column(page, "Writer").locator("textarea").press("Enter");
  // With the chip and no text, Send is there; a refused message keeps it.
  await until(() => sent(calls).length === 1);
  fail.push("no");
  await mine.getByRole("button", { name: "Send", exact: true }).click();
  await mine.getByText("2 comments").waitFor();
  assert.deepEqual(await page.evaluate(() => window.done), []);
  await mine.locator("textarea").fill("please fix");
  await mine.locator("textarea").press("Enter");
  await page.waitForFunction(() => window.done.length === 1);
  assert.equal(await mine.getByText("2 comments").count(), 0);
  assert.deepEqual(sent(calls), [["b", "Writer", "hello"], ["a", "Mia", "x.js:1  one\nx.js:2  two"], ["a", "Mia", "please fix\nx.js:1  one\nx.js:2  two"]]);
  // The remove button takes it away.
  await page.evaluate(() => window.ark.setChip("a/Mia", "changes", { label: "1 comment", text: "y", removed: () => window.done.push("removed") }));
  await mine.getByRole("button", { name: "Remove 1 comment" }).click();
  assert.deepEqual(await page.evaluate(() => window.done), ["sent", "removed"]);
}));

test("ARK's own chat sends attached context after what was typed", () => fixture(async (page, { calls }) => {
  await page.evaluate(() => window.ark.setChip(window.ark.currentChat().id, "changes", { label: "1 comment", text: "x.js:3  three" }));
  await page.getByText("1 comment").waitFor();
  await page.locator("#input").fill("and this");
  await page.locator("#input").press("Enter");
  await page.waitForFunction(() => !document.querySelector("#composer .composer-chip"));
  assert.equal(calls.find((c) => c.method === "send").params.text, "and this\n\nx.js:3  three");
}));
