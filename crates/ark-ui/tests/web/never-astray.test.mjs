// An app with only its agents (`ark.newAgent({ assistant: false })`, ADR 0115) never shows a chat
// that belongs to no agent, on the real page with a mocked host. A probe looks at every frame, so a
// chat drawn for a moment on the way somewhere fails too.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { mkdir, readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";
import { watchErrors } from "./page-errors.mjs";

import { webkit } from "./browser.mjs";
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
const shots = process.env.ARK_UI_SHOTS;
let browser;
before(async () => { browser = await webkit.launch({ headless: true }); });
after(async () => { await browser?.close(); });

const now = Date.now();
const row = (project, name, i, more = {}) => ({ project, project_name: project.toUpperCase(), name, title: "", role: "", state: "idle", asking: false, running: [], updated_ms: now - i * 60_000, preview: `Latest with ${name}`, ...more });
const AGENTS = [row("a", "Mia", 0), row("b", "Writer", 1), row("c", "Editor", 2)];
const far = (more) => row("far-p", "Ops", 3, { place: "laptop", online: true, session: "chat-far", location: { runtime: "far", project: "far-p", session: "chat-far" }, ...more });

/// The app: an agents' chat that names who it is with, keeps a draft, and a view of one project.
const APP = `
  window.ark.newAgent({ assistant: false, open({ location }) { window.asked = { ...location }; }, ...(window.withFirst ? { start: async () => true } : {}) });
  window.ark.view({ id: "agent-chat", title: "Chat", agentConversation: true, resourceScoped: true, render(el, params, scoped) {
    let current = params;
    const text = window.ark.h("p.fixture-chat"), box = window.ark.h("textarea.fixture-draft");
    el.append(text, box);
    const draw = () => { text.textContent = "Chat with " + current.name + " " + (current.conversation || "first"); };
    draw();
    return { update(next) { current = next; draw(); }, title: () => current.name, focusInput: () => box.focus(),
      captureUploadOrigin: () => ({ appendDraft(line) { box.value += line; } }),
      identity: () => ({ name: current.name, title: current.name, avatar: (size) => window.ark.h("span", { style: { width: size + "px" } }),
        agent: { name: current.name, project: current.project || scoped.location.project, conversation: current.conversation || null } }) };
  } });
  window.ark.view({ id: "folder-view", title: "Folder", resourceScoped: true, render(el) { el.textContent = "Folder view"; return {}; } });
  window.ark.extensionReady("fixture");
`;

const PROBE = () => {
  window.astray = [];
  window.step = "start";
  const look = () => {
    const thread = document.querySelector(".chat-surface.primary .scroller, .chat-surface.primary .dock");
    if (thread?.getClientRects().length && document.querySelector("#app, .app")?.dataset.past !== "true") {
      if (!window.astray.includes(window.step)) window.astray.push(window.step);
    }
    requestAnimationFrame(look);
  };
  requestAnimationFrame(look);
};

async function fixture(run, { agents = AGENTS, width = 1180, theme = null, last = null, failAgents = false, first = false, conversations = {}, refuse = [], past = [] } = {}) {
  const context = await browser.newContext({ viewport: { width, height: 800 } });
  if (theme) await context.addInitScript((mode) => localStorage.setItem("ark-theme", mode), theme);
  if (last) await context.addInitScript((columns) => { if (!localStorage.getItem("ark-beside:fixture")) localStorage.setItem("ark-beside:fixture", JSON.stringify({ focused: 0, columns })); }, last);
  if (first) await context.addInitScript(() => { window.withFirst = true; });
  await context.addInitScript(PROBE);
  const page = await context.newPage();
  page.setDefaultTimeout(5000);
  const errors = [], calls = [];
  let stream = null, rows = structuredClone(agents);
  const control = { failAgents, refuse: new Set(refuse), slow: 0, slowChats: 0, attention: [] };
  const projects = ["a", "b", "c"].map((id) => ({ id, name: id.toUpperCase(), workspace: `/work/${id}`, current: id === "a" }));
  const summary = { name: "ARK", model: "mock", grants: [], project: projects[0], session: { id: "stand-a", title: "", turns: 0 },
    location: { runtime: "fixture", project: "a", session: "stand-a" }, execution_mode: "auto", execution_mode_revision: 0 };
  const emit = (message) => stream?.write(`data: ${JSON.stringify(message)}\n\n`);
  const land = (project, session = `stand-${project}`, runtime = "fixture", away = false) => {
    summary.project = projects.find((p) => p.id === project) || { id: project, name: project, workspace: "" };
    summary.session = { id: session, title: past.find((p) => p.id === session)?.title || "", turns: 0 };
    summary.location = { runtime, project, session };
    if (runtime === "fixture") delete summary.place; else summary.place = { name: "laptop", state: away ? "gone" : "ok" };
    const said = structuredClone(summary);
    setTimeout(() => emit({ kind: "summary", summary: said }), 20);
  };
  const chatsOf = (project, agent) => conversations[`${project}:${agent}`] || [{ id: `default-${agent}`, title: agent, updated_at: new Date(now).toISOString(), turns: 1, default: true }];
  const rpc = {
    hello: () => ({ summary, ui: {}, commands: [], seq: 0, working: [], approvals: [], runtime: "fixture" }),
    summary: () => summary, projects: () => projects,
    sessions: (params) => (params.general ? past : past.filter((p) => p.project === (params.project || summary.project.id))),
    session_agent: ({ session }) => {
      for (const { project, name } of rows) for (const chat of chatsOf(project, name)) if (chat.id === session) return { project, agent: name, default: !!chat.default };
      return null;
    },
    agents: () => { if (control.failAgents) throw Error("store busy"); return rows; },
    agent_chats: async ({ project, agent }) => {
      if (control.slowChats) await new Promise((done) => setTimeout(done, control.slowChats));
      return chatsOf(project, agent);
    },
    groups: () => [], places: () => ({ here: "This computer", places: [] }),
    attention_all: () => ({ items: control.attention, notes: [], away: [] }),
    attention: () => control.attention,
    attention_open: () => ({ text: "Done", chat: control.attention[0]?.chat }),
    plugins: () => [], computers: () => [],
    transcript: () => (past.some((p) => p.id === summary.session.id) ? [{ index: 0, input: "What about Rome?", answer: "Go in May.", activity: [] }] : []),
    context: () => ({ total: 0, budget: 1 }), dictation_status: () => ({ status: "unavailable" }),
    folder_board: () => ({ boards: [], items: [], tasks: {} }), folder_sections: () => ({ sections: [], offers: [] }), folder_plugins: () => ({ plugins: [] }), folder_documents: () => ({ documents: [], more: 0 }), folder_schedule: () => [],
    calendar_events: () => ({ state: "unavailable", events: [] }),
    open_project: async ({ id }) => {
      if (control.slow) await new Promise((done) => setTimeout(done, control.slow));
      if (control.refuse.has(id)) throw Error("That folder is gone");
      land(id); return null;
    },
    open_session: async ({ id }) => {
      if (id === "chat-far") { if (control.farSilent) { await new Promise((done) => setTimeout(done, 1500)); throw Error("laptop did not answer"); } land("far-p", id, "far"); return null; }
      const old = past.find((p) => p.id === id);
      land(old?.project || summary.project.id, id); return null;
    },
    new_session: () => { land(summary.project.id, `new-${calls.length}`); return null; },
    resource: () => [],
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
    if (url.pathname === "/ext/fixture.js") { res.setHeader("content-type", "text/javascript"); return res.end(APP); }
    const path = resolve(root, `.${decodeURIComponent(url.pathname)}`);
    if (!path.startsWith(root + sep)) { res.writeHead(404); return res.end(); }
    res.setHeader("content-type", path.endsWith(".css") ? "text/css" : path.endsWith(".html") ? "text/html" : "text/javascript");
    try {
      const body = await readFile(path);
      res.end(url.pathname === "/index.html" ? String(body).replace("<!--ark:scripts-->", '<script type="module" src="ext/fixture.js" data-ark-extension="fixture"></script>') : body);
    } catch { res.writeHead(404); res.end(); }
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const step = (name) => page.evaluate((name) => { window.step = name; }, name);
  try {
    watchErrors(page, errors);
    await page.goto(`http://127.0.0.1:${server.address().port}/index.html`);
    await run(page, { calls, control, emit, land, step, setAgents: (next) => { rows = next; },
      // The runtime starts again: on its first project, with another chat to stand on.
      restart: () => { const old = stream; stream = null; land("a", "stand-after-restart"); old.end(); } });
    assert.deepEqual(await page.evaluate(() => window.astray), [], "a chat with no agent was drawn");
    assert.deepEqual(calls.filter((c) => c.method === "new_session"), [], "a chat with no agent was made");
    assert.deepEqual(errors, []);
  } finally {
    await context.close(); stream?.end(); server.closeAllConnections();
    await new Promise((done) => server.close(done));
  }
}

const agent = (page, key) => page.locator(`#agents .agent-btn[data-key="${key}"]`);
const chat = (page, name, which = "first") => page.getByText(`Chat with ${name} ${which}`, { exact: true }).waitFor();
const shot = async (page, name) => { if (shots) { await mkdir(shots, { recursive: true }); await page.waitForTimeout(400); await page.screenshot({ path: `${shots}/${name}.png` }); } };
const WRITER = [{ name: "Writer", project: "b", location: { runtime: "fixture", project: "b", session: "stand-b" } }];

test("start: the agent shown last, not the newest", () => fixture(async (page) => {
  await chat(page, "Writer");
}, { last: WRITER }));

test("start with nothing kept: the newest agent", () => fixture(async (page) => { await chat(page, "Mia"); }));

test("start with the last agent gone: the newest agent", () => fixture(async (page) => { await chat(page, "Mia"); }, { last: [{ ...WRITER[0], name: "Gone" }] }));

test("start with the chat shown last: that chat, or the latest one when it was deleted", async () => {
  const conversations = { "b:Writer": [{ id: "default-Writer", title: "Writer", turns: 1, default: true }, { id: "c2", title: "Two", turns: 1 }] };
  await fixture(async (page) => { await chat(page, "Writer", "c2"); }, { last: [{ ...WRITER[0], conversation: "c2" }], conversations });
  await fixture(async (page) => { await chat(page, "Writer"); }, { last: [{ ...WRITER[0], conversation: "deleted" }], conversations });
});

test("start with no agent: the first screen", () => fixture(async (page) => {
  await page.locator("#no-agents").waitFor({ state: "visible" });
}, { agents: [], first: true }));

test("start while the agents cannot be read: a way to try again, then the agent", () => fixture(async (page, { control }) => {
  const again = page.locator("#nothing-shown").getByRole("button", { name: "Try again" });
  await again.click();
  await again.waitFor();
  control.failAgents = false;
  await again.evaluate((button) => button.click());
  await chat(page, "Writer");
}, { last: WRITER, failAgents: true }));

test("the runtime starts again on another project: the agent's chat stays", () => fixture(async (page, { restart }) => {
  await chat(page, "Writer");
  restart();
  await page.waitForFunction(() => window.ark.summary().session.id === "stand-after-restart", null, { timeout: 15000 });
  await page.waitForTimeout(300);
  await chat(page, "Writer");
}, { last: WRITER }));

test("agents of two projects clicked quickly: the last one shows, and stays", () => fixture(async (page, { control }) => {
  await chat(page, "Mia");
  control.slow = 80;
  for (const key of ["b/Writer", "c/Editor", "a/Mia", "c/Editor", "b/Writer"]) await agent(page, key).click();
  await chat(page, "Writer");
  await page.waitForTimeout(800);
  await chat(page, "Writer");
}));

test("the project of an earlier click lands while the last agent's chats are read: the last one shows", () => fixture(async (page, { control, calls }) => {
  await chat(page, "Mia");
  control.slow = 80;
  await agent(page, "c/Editor").click();
  while (!calls.some((c) => c.method === "open_project")) await page.waitForTimeout(5);
  control.slowChats = 300;
  await agent(page, "b/Writer").click();
  await chat(page, "Writer");
}));

test("a project that cannot open leaves the chat that was there", () => fixture(async (page) => {
  await chat(page, "Mia");
  await page.evaluate(() => window.ark.openAgentChat("Writer", { project: "b" }));
  await page.waitForTimeout(300);
  await chat(page, "Mia");
}, { refuse: ["b"] }));

test("an agent on another computer: on the way there and when it does not answer", async () => {
  await fixture(async (page) => {
    await chat(page, "Mia");
    await agent(page, "far-p/Ops").click();
    await chat(page, "Ops");
    await agent(page, "b/Writer").click();
    await chat(page, "Writer");
  }, { agents: [...AGENTS, far()] });
  await fixture(async (page, { control }) => {
    await chat(page, "Mia");
    control.farSilent = true;
    await agent(page, "far-p/Ops").click();
    await page.waitForTimeout(2200);
    await chat(page, "Mia");
  }, { agents: [...AGENTS, far()] });
});

test("views, Settings, Escape and New chat never end in a chat with no agent", () => fixture(async (page, { step }) => {
  await chat(page, "Mia");
  for (const view of ["now", "plan", "notes", "folder-view"]) {
    await step(`close ${view}`);
    await page.evaluate((id) => window.ark.openView(id), view);
    await page.waitForFunction((id) => window.ark.currentView() === id, view);
    await page.evaluate(() => window.ark.showConversation());
    await chat(page, "Mia");
  }
  await step("another agent from a view of a project");
  await page.evaluate(() => window.ark.openView("folder-view"));
  await page.getByText("Folder view").waitFor();
  await agent(page, "b/Writer").click();
  await chat(page, "Writer");
  await step("another project opened under a view");
  await page.evaluate(() => window.ark.openView("folder-view"));
  await page.evaluate(() => window.ark.openProject("c"));
  await chat(page, "Writer");
  await step("another project opened under a chat");
  await page.evaluate(() => window.ark.openProject("a"));
  await page.waitForTimeout(300);
  await chat(page, "Writer");
  await step("new chat in a project");
  await page.evaluate(() => window.ark.newSession("c"));
  await page.waitForFunction(() => window.asked?.project === "c");
  await step("the Chats button");
  await page.evaluate(() => window.ark.openView("now"));
  await page.evaluate(() => document.querySelector("#rail-chats")?.click());
  await chat(page, "Writer");
}));

test("words another screen asks for go to the agent's own box", () => fixture(async (page) => {
  await chat(page, "Mia");
  await page.evaluate(() => window.ark.openView("notes"));
  await page.evaluate(() => window.ark.compose("Write a document about "));
  await chat(page, "Mia");
  await page.waitForFunction(() => document.querySelector(".fixture-draft")?.value === "Write a document about ");
}));

test("a chat asked for by its id opens as its agent's", () => fixture(async (page) => {
  await chat(page, "Mia");
  await page.evaluate(() => window.ark.openSession("default-Writer"));
  await chat(page, "Writer");
  await page.evaluate(() => window.ark.openSession("c2"));
  await chat(page, "Editor", "c2");
}, { conversations: { "c:Editor": [{ id: "default-Editor", title: "Editor", turns: 1, default: true }, { id: "c2", title: "Two", turns: 1 }] } }));

test("the agent in view is deleted: another agent's chat, then the first screen", () => fixture(async (page, { setAgents }) => {
  await chat(page, "Mia");
  setAgents(AGENTS.slice(1));
  await page.evaluate(() => { window.ark.refreshSidebar(); return window.ark.showConversation(); });
  await chat(page, "Writer");
  setAgents([]);
  await page.evaluate(() => { window.ark.refreshSidebar(); return window.ark.showConversation(); });
  await page.locator("#no-agents").waitFor({ state: "visible" });
}, { first: true }));

test("a finished task reported to a chat with no agent opens its agent's chat", () => fixture(async (page, { control, emit, step }) => {
  await chat(page, "Mia");
  control.attention = [{ id: "finished/t1/1", kind: "finished", project: "b", chat: "old-1", title: "Count", agent: "Writer", line: "Done: Count", at_ms: now, done: { said: "5", files: [], ran_ms: 1, seen: false } }];
  emit({ kind: "attention" });
  await step("Now");
  await page.evaluate(() => window.ark.openView("now"));
  await page.locator(".now-open").first().click();
  await page.getByRole("button", { name: "Open chat" }).first().click();
  await chat(page, "Writer");
}, { past: [{ id: "old-1", title: "Trip to Rome", turns: 2, project: "b", project_name: "B", updated_at: new Date(now - 9e9).toISOString() }] }));

test("an old chat with no agent is found by its title and only read", () => fixture(async (page, { calls, step }) => {
  await chat(page, "Mia");
  await step("the old chat");
  await page.keyboard.press("ControlOrMeta+k");
  await page.keyboard.type("Rome");
  await page.getByRole("option", { name: /Trip to Rome/ }).first().click();
  await page.getByText("Go in May.").waitFor();
  assert.equal(await page.locator("#chat-identity").innerText(), "Trip to Rome");
  assert.equal(await page.locator(".chat-surface.primary .dock").isVisible(), false, "there is no box to write in");
  assert.equal(await page.locator(".resume:visible, .identity-chats-btn:visible").count(), 0);
  await shot(page, "past-1180-light");
  await agent(page, "b/Writer").click();
  await chat(page, "Writer");
  assert.equal(calls.some((c) => c.method === "send"), false);
}, { past: [{ id: "old-1", title: "Trip to Rome", turns: 2, project: "b", project_name: "B", updated_at: new Date(now - 9e9).toISOString() }] }));

for (const [width, theme] of [[1180, null], [1180, "dark"], [390, null], [390, "dark"]]) {
  test(`start after a restart at ${width}${theme ? `, ${theme}` : ""}`, () => fixture(async (page) => {
    await chat(page, "Writer");
    await shot(page, `restart-${width}-${theme || "light"}`);
  }, { last: WRITER, width, theme }));
}
