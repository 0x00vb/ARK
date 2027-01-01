// The agent-first sidebar, the title's recent chats and /history (ADR 0110), on the real page
// with a mocked host that answers with the shapes of the shared contract.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { readFile, mkdir } from "node:fs/promises";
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

const HOUR = 3600_000;
const now = Date.now();
const iso = (ago) => new Date(now - ago).toISOString();

export function agentRows(count, { projects = ["a", "b", "c", "d", "e", "f"], twin = true, asking = [], working = [], program = [] } = {}) {
  const names = ["Mia", "Writer", "Editor", "Scout", "Planner", "Archivist", "Builder", "Critic", "Lead", "Reader", "Tester", "Ops", "Finance", "Legal", "Design", "Support",
    "Research", "Data", "Sales", "Ads", "Docs", "Translate", "Review", "Release", "Triage", "Notes", "Budget", "Hiring", "Travel", "Garden"];
  const rows = Array.from({ length: count }, (_, i) => {
    const project = projects[i % projects.length];
    const name = names[i];
    return { project, project_name: `Folder ${project.toUpperCase()}`, name, title: "", role: "", state: working.includes(name) ? "running" : "idle", asking: asking.includes(name),
      running: working.includes(name) ? [`task-${name}`] : [], updated_ms: now - i * HOUR, preview: `Latest with ${name}`, program: program.includes(name) };
  });
  if (twin && count > 3) rows.push({ ...rows[0], project: projects[1], project_name: `Folder ${projects[1].toUpperCase()}`, updated_ms: now - 30 * HOUR, preview: "Other Mia" });
  return rows;
}

async function fixture(run, { agentView = true, agents = agentRows(4), general = null, conversations = {}, pins = null, hidden = null, failAgents = false, holdAgents = false, width = 1180, coarse = false, theme = null, board = null, reducedMotion = "no-preference", held = {}, scheds = null, scope = null, desktop = false, settle = true, failHello = false, signedOut = false, failPlaced = null, attention = null } = {}) {
  const context = await browser.newContext({ viewport: { width, height: 800 }, hasTouch: coarse, reducedMotion });
  if (scope) await context.addInitScript((scope) => localStorage.setItem("ark-project:fixture", JSON.stringify(scope)), scope);
  if (pins || hidden) await context.addInitScript(([pins, hidden]) => {
    if (pins) localStorage.setItem("ark-pins:fixture", JSON.stringify(pins));
    if (hidden) localStorage.setItem("ark-hidden-projects", JSON.stringify(hidden));
  }, [pins, hidden]);
  if (theme) await context.addInitScript(mode => localStorage.setItem("ark-theme", mode), theme);
  // The Desktop window's shell (its keys), over the same browser transport.
  if (desktop) await context.addInitScript(() => { window.__TAURI__ = {}; });
  const page = await context.newPage();
  page.setDefaultTimeout(5000);
  const errors = [], calls = [], unexpected = [];
  let stream = null;
  const emit = async (message) => { stream.write(`data: ${JSON.stringify(message)}\n\n`); };
  const projects = [["a", "Notes"], ["b", "Writing"], ["c", "Garden"], ["d", "Studio"], ["e", "Travel"], ["f", "Home"]].map(([id, name], i) => ({ id, name, workspace: `/work/${name.toLowerCase()}`, current: i === 0 }));
  const summary = {
    name: "ARK", tagline: "", model: "mock", grants: [],
    project: { id: "a", name: "Notes", workspace: "/work/notes" },
    session: { id: "chat-a", title: "First draft", turns: 2 },
    location: { runtime: "fixture", project: "a", session: "chat-a" },
    execution_mode: "auto", execution_mode_revision: 0,
  };
  const generalChats = general || [
    // Older than the hours a chat stays under its agent.
    { id: "chat-a", title: "First draft", turns: 2, updated_at: iso(5 * HOUR), project: "a", project_name: "Notes" },
    { id: "chat-b", title: "Garden plan", turns: 3, updated_at: iso(4 * HOUR), project: "b", project_name: "Writing" },
  ];
  let releaseAgents = null;
  const control = { attention, holdConversations: null, failConversations: false, agentsCalls: 0, scheduleCalls: [], made: 0, holdSave: null, refuseSave: null, failPlaced, failAgents, holdAgents: holdAgents ? new Promise((done) => { releaseAgents = done; }) : null };
  control.release = () => { control.holdAgents = null; releaseAgents?.(); };
  const switchTo = (project, session) => {
    const p = projects.find((entry) => entry.id === project);
    projects.forEach((entry) => { entry.current = entry.id === project; });
    summary.project = { id: p.id, name: p.name, workspace: p.workspace };
    summary.session = { id: session, title: generalChats.find((chat) => chat.id === session)?.title || "", turns: 1 };
    summary.location = { runtime: "fixture", project, session };
    setTimeout(() => void emit({ kind: "summary", summary: structuredClone(summary) }), 30);
  };
  const resource = async ({ ref, operation }) => {
    const key = `${ref.kind}:${operation.kind}`;
    const input = operation.input || {};
    if (key === "project:agent_conversations") {
      // A call at a chat on another computer goes there, which knows no folder of this one.
      if (ref.location.runtime !== "fixture") throw Error("That computer is not answering");
      // An agent placed on another computer has no record here: the real host refuses it.
      if (agents.some((row) => row.place && row.name === input.agent && row.project === (input.project || ref.location.project))) throw Error(`unknown agent \`${input.agent}\``);
      if (control.holdConversations) await control.holdConversations;
      if (control.failConversations) throw Error("store busy");
      return structuredClone(conversations[`${input.project || ref.location.project}:${input.agent}`] || [{ id: `default-${input.agent}`, title: input.agent, updated_at: iso(HOUR), turns: 0, running: null, asking: false, default: true }]);
    }
    if (key === "project:agent_conversation_start") return { conversation: `new-${input.agent}` };
    // The chat's own board: the computer the chat is on keeps it.
    const place = ref.location.runtime === "fixture" ? undefined : ref.location.runtime;
    if (key === "project:board") return place ? rpc.folder_board({ project: ref.location.project, place, op: "list" }) : (await control.holdBoard, board);
    if (key === "project:board_change" || key === "project:board_remove") return rpc.folder_board({ project: ref.location.project, place, op: operation.kind.slice(6), input });
    // The real host refuses a chat resource with no chat: the Schedules view never takes this path.
    if (scheds && (key.startsWith("project:schedule") || key === "project:unschedule") && !ref.location.session) throw Error("missing field `session`");
    if (scheds && key.startsWith("project:schedule") || scheds && key === "project:unschedule") {
      const folder = ref.location.project;
      if (ref.location.missing) throw Error(`there is no project \`${folder}\` here`);
      if (control.silent === folder) throw Error("That computer is not answering");
      const mine = scheds[folder] ||= [];
      control.scheduleCalls.push({ folder, kind: operation.kind, input });
      if (control.holdSave && operation.kind === "schedule_set") await control.holdSave;
      if (operation.kind === "schedules") return structuredClone(mine);
      const found = mine.find((row) => row.id === input.schedule);
      if (operation.kind === "schedule_set") {
        if (control.refuseSave) throw Error(control.refuseSave);
        if (control.loseSave && !found) {
          mine.push({ id: `s-${++control.made}`, agent: input.agent, objective: input.objective, says: "every day at 09:00", when: input.when, next_ms: now + HOUR, next: "Mon 09:00", paused: false, state: "scheduled", status: "next Mon 09:00", chat: `default-${input.agent}` });
          throw Error("Load failed");
        }
        if (found) { if (input.objective) found.objective = input.objective; if (input.when) found.when = input.when; if (input.budget) found.max_minutes = input.budget.max_minutes; return structuredClone(found); }
        const made = { id: `s-${++control.made}`, agent: input.agent, objective: input.objective, says: "every weekday at 09:00", when: input.when, max_minutes: input.budget?.max_minutes ?? null, next_ms: now + HOUR, next: "Mon 09:00", paused: false, state: "scheduled", status: "next Mon 09:00", chat: `default-${input.agent}` };
        mine.push(made);
        return structuredClone(made);
      }
      if (!found) throw Error(`no schedule \`${input.schedule}\``);
      if (operation.kind === "schedule_pause") { found.paused = true; found.state = "paused"; found.status = "paused"; }
      if (operation.kind === "schedule_resume") { found.paused = false; found.state = "scheduled"; found.status = "next Mon 09:00"; }
      if (operation.kind === "schedule_run") { found.state = "running"; found.status = "running now"; return { task: "t-1" }; }
      if (operation.kind === "unschedule") mine.splice(mine.indexOf(found), 1);
      return structuredClone(found);
    }
    const results = { "project:grants": [], "project:skills": [], "project:schedules": [], "process:processes": [], "project:focus": null };
    if (Object.hasOwn(results, key)) return results[key];
    throw Error(`Unknown fixture resource ${key}`);
  };
  const rpc = {
    links_wake: () => ({ woken: true }),
    hello: () => { if (failHello) throw Error("The runtime is not answering"); return { summary: structuredClone(summary), ui: {}, commands: [], seq: 0, working: [], approvals: [], runtime: "fixture" }; },
    summary: () => structuredClone(summary),
    projects: () => structuredClone(projects),
    add_project: (params) => {
      const made = { id: "n", name: params.path.split("/").pop(), workspace: params.path, current: true };
      for (const project of projects) project.current = false;
      projects.push(made);
      control.added = params;
      return null;
    },
    sessions: async (params) => (params.general && await control.holdGeneral, 0) || params.general ? structuredClone(generalChats) : structuredClone(generalChats.filter((chat) => chat.project === (params.project || summary.project.id))),
    agents: async (params) => {
      assert.deepEqual(params, { all: true });
      control.agentsCalls++;
      if (control.holdAgents) await control.holdAgents;
      if (control.failAgents) throw Error("store busy");
      return structuredClone(agents);
    },
    transcript: () => [],
    groups: () => [{ id: "g1", name: "Launch team", members: [{ project: "a", agent: "Mia" }, { project: "b", agent: "Writer" }], updated_ms: now - 3 * HOUR }],
    places: () => ({ here: "This computer", places: [] }),
    attention_all: () => control.attention || ({ items: [], notes: [], away: [] }),
    plugins: () => [], computers: () => [],
    context: () => ({ total: 0, budget: 64000 }),
    dictation_status: () => ({ status: "unavailable" }),
    resource,
    // An agent's chats in a folder of this computer, asked as a window call (no chat needed).
    agent_chats: ({ project, agent }) => {
      control.agentChatsCalls = (control.agentChatsCalls || 0) + 1;
      // An agent placed on another computer: this computer asks that computer, whichever chat is shown.
      if (agents.some((row) => row.place && row.name === agent && row.project === project)) {
        control.placedChatsCalls = (control.placedChatsCalls || 0) + 1;
        if (control.failPlaced) throw Error(control.failPlaced);
        return structuredClone(conversations[`far:${agent}`] || [{ id: `default-${agent}`, title: agent, updated_at: iso(HOUR), turns: 0, running: null, asking: false, default: true }]);
      }
      return resource({ ref: { kind: "project", location: { runtime: "fixture", project, session: "window-call" } }, operation: { kind: "agent_conversations", input: { agent, project } } });
    },
    // The Schedules view's window call: the same stand-in as a folder's schedule operations.
    folder_sections: (params) => control.sections?.(params) ?? { sections: [], offers: [] },
    folder_plugins: (params) => control.plugins?.(params) ?? { plugins: [] },
    folder_documents: () => ({ documents: [], more: 0 }),
    folder_schedule: ({ project, op, input, place }) => {
      // An agent on another computer: its schedules are that computer's.
      if (place) {
        control.placedScheduleCalls = [...(control.placedScheduleCalls || []), { project, place, op }];
        if (control.failPlaced) throw Error(control.failPlaced);
        project = `${place}/${project}`;
      }
      if (op === "calendar") {
        control.calendarCalls = [...(control.calendarCalls || []), { project, ...input }];
        if (control.silent === project) throw Error("That computer is not answering");
        if (control.crowded && input.to_ms - input.from_ms > control.crowded) throw Error("Calendar has more than 1000 occurrences; choose a shorter period");
        const answer = { events: structuredClone((control.calendars?.[project] || []).filter((e) => Date.parse(e.start) < input.to_ms && Date.parse(e.end) > input.from_ms)) };
        return control.holdCalendar ? control.holdCalendar.then(() => answer) : answer;
      }
      return resource({
      ref: { kind: "project", location: { runtime: "fixture", project, session: "folder-call", missing: !scheds?.[project] && !agents.some((a) => a.project === project) } },
      operation: { kind: { list: "schedules", set: "schedule_set", pause: "schedule_pause", resume: "schedule_resume", run: "schedule_run", delete: "unschedule" }[op], input },
    }); },
    // The boards of each project (Tasks, Notes, Now and Search read them).
    folder_board: ({ project, op, input, place }) => {
      if (place) project = `${place}/${project}`;
      const part = (control.boards ||= {})[project] ||= { boards: [], items: [], tasks: {} };
      if (op === "list") return structuredClone(part);
      (control.boardCalls ||= []).push({ project, op, input: structuredClone(input) });
      if (control.refuseBoard) throw Error(control.refuseBoard);
      const item = part.items.find((w) => w.id === input.item), kept = part.boards.find((b) => b.id === input.board);
      if (op === "board_add") { const b = { id: `b-${++control.made}`, goal: input.goal, created_ms: now + control.made, body: "" }; part.boards.push(b); return structuredClone(b); }
      if (op === "add") { const w = { id: `w-${++control.made}`, state: "todo", tasks: [], ...input }; part.items.push(w); return structuredClone(w); }
      if (op === "change") { Object.assign(item, input.change); if (item.due === "") delete item.due; return structuredClone(item); }
      if (op === "give") { item.owner = input.agent; item.state = "doing"; delete item.blocked; return {}; }
      if (op === "remove") { part.items.splice(part.items.indexOf(item), 1); return {}; }
      if (op === "board_change") {
        if (control.refuseNotes) throw Error("fetch failed");
        if (input.change.was !== undefined && input.change.was !== kept.body) throw Error("the page changed since you read it");
        const { was, ...change } = input.change; Object.assign(kept, change); return structuredClone(kept);
      }
      if (op === "board_remove") { part.boards.splice(part.boards.indexOf(kept), 1); return {}; }
      throw Error(`Unknown board op ${op}`);
    },
    approve: (params) => { control.approved = params; return null; },
    attention_answer: (params) => { control.answered = params; return { ok: true }; },
    calendar_events: () => { if (control.failConnected) throw Error("offline"); return structuredClone(control.connected || { state: "unavailable", events: [] }); },
    capability_connect: ({ id }) => { control.connecting = id; return { url: "https://accounts.example/sign-in" }; },
    open_project: (params) => { switchTo(params.id, generalChats.find((chat) => chat.project === params.id)?.id || `empty-${params.id}`); return null; },
    open_session: async (params) => {
      // A chat held for another computer (ADR 0114, 0139): its summary names that runtime. One
      // that does not answer is shown at once and the call waits on it (`slow` ms).
      if (held[params.id]) {
        const chat = held[params.id];
        summary.session = { id: params.id, title: "", turns: 1 };
        summary.location = { runtime: chat.runtime, project: chat.project, session: params.id };
        const shown = structuredClone(summary);
        if (chat.away) shown.place = { name: chat.runtime, state: "gone" };
        setTimeout(() => void emit({ kind: "summary", summary: shown }), 30);
        if (chat.slow) await new Promise((done) => setTimeout(done, chat.slow));
        return null;
      }
      switchTo(generalChats.find((chat) => chat.id === params.id)?.project || summary.project.id, params.id); return null;
    },
    // A project Terminal: the test reads what was asked; the shell itself is the host's test.
    project_terminal_open: (params) => { control.terminals = [...(control.terminals || []), params]; throw Error("no shell in this fixture"); },
    new_session: (params) => { switchTo(params?.project || summary.project.id, `new-${calls.filter((c) => c.method === "new_session").length}`); return null; },
    rename_session: () => null,
    plan_usage: () => ({ plans: [] }),
    agent_move: (params) => { control.moved = params; for (const row of agents) if (row.name === params.agent) { delete row.move; delete row.also_on; } return { agent: params.agent, place: null, session: null }; },
    agent_end: ({ agent }) => { agents.splice(agents.findIndex((row) => row.name === agent), 1); return {}; },
  };
  watchErrors(page, errors);
  const server = createServer(async (req, res) => {
    try {
      const url = new URL(req.url, "http://fixture");
      if (url.pathname === "/events") { res.writeHead(200, { "content-type": "text/event-stream" }); res.write(": ready\n\n"); stream = res; return; }
      if (url.pathname === "/session") { res.setHeader("content-type", "application/json"); res.end(JSON.stringify({ signed_in: !signedOut, pairing: signedOut })); return; }
      if (url.pathname === "/manifest.webmanifest") { res.setHeader("content-type", "application/manifest+json"); res.end(JSON.stringify({ name: "fixture", start_url: "/index.html" })); return; }
      if (url.pathname === "/rpc") {
        let raw = ""; for await (const chunk of req) raw += chunk;
        const { method, params } = JSON.parse(raw);
        calls.push({ method, params });
        if (signedOut) { res.writeHead(401).end(); return; }
        res.setHeader("content-type", "application/json");
        if (!Object.hasOwn(rpc, method)) { unexpected.push(`RPC ${method}`); res.end(JSON.stringify({ ok: false, error: `Unknown fixture RPC ${method}` })); return; }
        try { res.end(JSON.stringify({ ok: true, result: await rpc[method](params || {}) })); }
        catch (error) { res.end(JSON.stringify({ ok: false, error: error.message })); }
        return;
      }
      const path = resolve(root, `.${decodeURIComponent(url.pathname)}`);
      if (!path.startsWith(root + sep)) { unexpected.push(req.url); res.writeHead(404); res.end(); return; }
      res.setHeader("content-type", path.endsWith(".css") ? "text/css" : path.endsWith(".html") ? "text/html" : "text/javascript");
      res.end(await readFile(path));
    } catch (error) { res.writeHead(500); res.end(error.message); }
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  try {
    await page.goto(`http://127.0.0.1:${server.address().port}/index.html`);
    if (!failHello && !signedOut) await page.locator("#agents .agent-btn").first().waitFor({ state: "attached" });
    if (agentView && !failHello && !signedOut) await page.evaluate(() => {
      window.opened = [];
      window.ark.agentIdentity((name) => ["white", "blue", "pearl", "ink"][name.length % 4]);
      window.ark.view({ id: "agent-chat", title: "Chat", agentConversation: true, resourceScoped: true, render(el, params, scoped) {
        let current = params;
        window.openedAt = scoped?.location;
        const draw = () => { el.textContent = `Chat with ${current.name} ${current.conversation || "first"}`; window.opened.push({ ...current }); };
        draw();
        return {
          update(next) { current = next; draw(); },
          identity: () => current.name && !window.holdIdentity ? { name: current.name, title: current.conversation === "new" ? "New chat" : `${current.name} chat`, avatar: (size) => window.ark.h("span", { style: { width: `${size}px`, height: `${size}px`, display: "inline-block" } }),
            agent: { name: current.name, project: current.project, conversation: current.conversation === "new" ? "new" : current.conversation || null, program: false } } : null,
          title: () => `${current.name} chat`,
        };
      } });
    });
    if (settle && agentView && !failHello && !signedOut && !failAgents && !holdAgents) await page.waitForFunction((n) => document.querySelectorAll("#agents .agent-item:not(.placeholder):not([data-kind=\"live\"])").length === n, 1 + agents.filter((a) => !(hidden || []).some((h) => h.id === a.project)).length);
    await run(page, { calls, emit, control, summary });
    assert.deepEqual(errors, [], "uncaught page errors");
    assert.deepEqual(unexpected, [], "unexpected fixture requests");
  } finally {
    await context.close(); stream?.end(); server.closeAllConnections();
    await new Promise((done) => server.close(done));
  }
}

const keys = (page) => page.locator("#agents .agent-item:not(.placeholder)").evaluateAll((items) => items.map((item) => [item.dataset.kind, item.dataset.key.replace("/", "/")]));
const agent = (page, project, name) => page.locator(`#agents .agent-btn[data-key="${project}/${name}"]`);
const shot = async (page, name) => {
  if (!shots) return;
  await mkdir(shots, { recursive: true });
  await page.waitForTimeout(250);
  await page.screenshot({ path: resolve(shots, `${name}.png`), animations: "disabled" });
};

test("with no app that draws agents' chats, the sidebar is ARK alone", () => fixture(async (page, { calls }) => {
  // Past the first read of sections, which asks for agents to find the sections of other computers.
  await page.waitForTimeout(900);
  assert.ok(calls.some((call) => call.method === "agents"), "agents were read");
  assert.deepEqual(await keys(page), [["tile", "ark"]]);
  assert.equal(await page.locator("#agents .agent-btn").getAttribute("aria-label"), "ARK");
  assert.equal(await page.locator("#projects, #add-project, #rail-pins, .section-label").count(), 0);
  assert.equal(await page.locator("#agents-note").isHidden(), true);
  await shot(page, "sidebar-ark-only-light");
}, { agentView: false }));

test("tiles: ARK and pins in pin order, two at least; rows after by latest activity; each pin makes a tile up to eight", async () => {
  await fixture(async (page) => {
    const order = await keys(page);
    assert.deepEqual(order.slice(0, 2), [["tile", "ark"], ["tile", "c/Editor"]]);
    // Under the tiles: by project, the latest first within each.
    assert.deepEqual(order.slice(2), ["a/Mia", "a/Builder", "b/Writer", "b/Critic", "b/Mia", "d/Scout", "e/Planner", "f/Archivist"].map((key) => ["row", key]));
    // Pin from the tile menu: it moves after the pins, the menu offers Unpin next time.
    await agent(page, "f", "Archivist").click({ button: "right" });
    await page.getByRole("menuitem", { name: "Pin", exact: true }).click();
    assert.deepEqual((await keys(page)).slice(0, 3).map(([, key]) => key), ["ark", "c/Editor", "f/Archivist"]);
    assert.deepEqual(await page.evaluate(() => JSON.parse(localStorage.getItem("ark-pins:fixture"))), [["c", "Editor"], ["f", "Archivist"]]);
    await agent(page, "f", "Archivist").click({ button: "right" });
    assert.equal(await page.getByRole("menuitem", { name: "Unpin", exact: true }).count(), 1);
    await page.keyboard.press("Escape");
  }, { agents: agentRows(8), pins: [["c", "Editor"]] });
  const many = agentRows(12).slice(0, 12);
  await fixture(async (page) => {
    const order = await keys(page);
    assert.equal(order.filter(([kind]) => kind === "tile").length, 8, "ARK and seven pins; the eighth pin is a row");
  }, { agents: many, pins: many.slice(0, 8).map((row) => [row.project, row.name]) });
});

test("a face has two eyes in its markup, hidden until an app shows them; shown, they follow a near mouse and stay still under reduced motion (ADR 0145)", async () => {
  const faces = (page) => page.evaluate(() => [...document.querySelectorAll(".agent-face")].map((face) => {
    const eyes = [...face.querySelectorAll(".face-eye")];
    const box = face.getBoundingClientRect();
    return { eyes: eyes.length, shown: eyes.some((eye) => getComputedStyle(eye).display !== "none"), width: box.width, height: box.height, marked: face.hasAttribute("data-eyes") };
  }));
  const eyeShift = (page) => page.evaluate(() => parseFloat(getComputedStyle(document.querySelector(".agent-face .face-eye")).translate) || 0);
  await fixture(async (page) => {
    const before = await faces(page);
    assert.ok(before.length >= 2);
    assert.ok(before.every((face) => face.eyes === 2 && !face.shown && face.marked), "two eyes, hidden, no app CSS");
    await page.addStyleTag({ content: ".agent-face { position: relative } .agent-face .face-eye { display: block; position: absolute; top: 40%; width: 10%; height: 20%; background: #000 } .face-eye[data-side=l] { left: 30% } .face-eye[data-side=r] { left: 60% }" });
    const shown = await faces(page);
    assert.deepEqual(shown.map(({ width, height }) => [width, height]), before.map(({ width, height }) => [width, height]), "no layout shift");
    const box = await page.locator(".agent-face").first().boundingBox();
    await page.waitForTimeout(1300); // the style came after the faces were seen: they look again
    await page.mouse.move(box.x + box.width / 2 + 120, box.y + box.height / 2);
    await page.waitForFunction(() => parseFloat(getComputedStyle(document.querySelector(".agent-face .face-eye")).translate) > 1, null, { timeout: 2000 });
    await page.mouse.move(box.x + box.width / 2 - 120, box.y + box.height / 2);
    await page.waitForFunction(() => parseFloat(getComputedStyle(document.querySelector(".agent-face .face-eye")).translate) < 0, null, { timeout: 2000 });
    await page.mouse.move(1100, 780);
    await page.waitForFunction(() => !(parseFloat(getComputedStyle(document.querySelector(".agent-face .face-eye")).translate) || 0), null, { timeout: 2000 });
  });
  await fixture(async (page) => {
    await page.addStyleTag({ content: ".agent-face { position: relative } .agent-face .face-eye { display: block; position: absolute; width: 10%; height: 20% }" });
    const box = await page.locator(".agent-face").first().boundingBox();
    await page.waitForTimeout(100);
    await page.mouse.move(box.x + box.width / 2 + 120, box.y + box.height / 2);
    await page.waitForTimeout(400);
    assert.equal(await eyeShift(page), 0, "still under reduced motion");
  }, { reducedMotion: "reduce" });
});

test("same name in two folders shows the folder; rows show the latest chat; hidden folders and offline", () => fixture(async (page, { emit }) => {
  const twins = page.locator('#agents .agent-btn[aria-label^="Mia,"]');
  assert.equal(await twins.count(), 2);
  assert.deepEqual(await twins.evaluateAll((nodes) => nodes.map((node) => node.querySelector(".agent-sub")?.textContent)), ["Folder A", "Folder B"]);
  assert.equal(await agent(page, "a", "Mia").getAttribute("aria-label"), "Mia, Folder A");
  const row = agent(page, "b", "Builder");
  assert.equal(await row.locator("xpath=..").getAttribute("data-kind"), "row");
  assert.equal(await row.locator(".agent-sub").textContent(), "Latest with Builder");
  assert.equal(await page.locator('#agents .agent-btn[data-key^="c/"]').count(), 0, "a hidden folder's agents get no tile");
  assert.equal(await page.locator('#agents [aria-label="Writer, needs you"] .agent-mark[data-mark="asking"]').count(), 1);
  assert.equal(await page.locator('#agents [aria-label="Scout, working"] .agent-mark[data-mark="working"]').count(), 1);
  await emit({ kind: "reconnecting", delay: 1000 });
  await page.locator('#agents[data-offline="true"]').waitFor();
  assert.equal(await page.locator("#agents .agent-mark").evaluateAll((marks) => marks.filter((mark) => getComputedStyle(mark).display !== "none").length), 0);
  const before = await page.evaluate(() => window.opened.length);
  await agent(page, "a", "Mia").dispatchEvent("click");
  await page.waitForTimeout(200);
  assert.equal(await page.evaluate(() => window.opened.length), before, "clicks wait for the connection");
  // The palette offers the hidden folder back.
  await page.keyboard.press("Meta+k");
  await page.getByRole("option", { name: /Show Garden again/ }).click();
}, { agents: agentRows(8, { projects: ["a", "b", "c", "d", "e"], asking: ["Writer"], working: ["Scout"] }), hidden: [{ id: "c", name: "Garden" }] }));

{
  const rows = agentRows(2, { twin: false });
  test("a computer that answers after the window opened brings its agents in without a reload", () => fixture(async (page, { emit, control }) => {
    assert.equal(await page.locator('#agents .agent-btn[aria-label^="Keeper"]').count(), 0);
    const before = control.agentsCalls;
    rows.push({ ...rows[0], name: "Keeper", project: "m", project_name: "Copy", place: "macbook", preview: "" });
    await emit({ kind: "attention", linked: true });
    await page.locator('#agents .agent-btn[aria-label^="Keeper"]').waitFor({ timeout: 3000 });
    assert.ok(control.agentsCalls > before, "the agents were asked again");
  }, { agents: rows }));
}

test("link events every 100 ms still refresh the agents while they keep coming", () => fixture(async (page, { emit, control }) => {
  const before = control.agentsCalls;
  for (let i = 0; i < 10; i++) {
    await emit({ kind: "attention", linked: true });
    await page.waitForTimeout(100);
  }
  assert.ok(control.agentsCalls - before >= 2, `asked ${control.agentsCalls - before} times during the burst`);
}));

test("an attention event that is not about a link leaves the agents alone", () => fixture(async (page, { emit, control }) => {
  const before = control.agentsCalls;
  await emit({ kind: "attention" });
  await page.waitForTimeout(500);
  assert.equal(control.agentsCalls, before);
}));

test("an agent in another folder opens its latest chat there; latest click wins",() => fixture(async (page, { calls }) => {
  await agent(page, "b", "Writer").click();
  await page.getByText("Chat with Writer conv-2", { exact: true }).waitFor();
  const conversationsCall = calls.find((call) => call.method === "agent_chats" && call.params.agent === "Writer");
  assert.deepEqual(conversationsCall.params, { agent: "Writer", project: "b" });
  assert.deepEqual(calls.filter((call) => call.method === "open_project").map((call) => call.params.id), ["b"]);
  assert.deepEqual(await page.evaluate(() => window.opened.at(-1)), { name: "Writer", project: "b", conversation: "conv-2" });
  assert.equal(await agent(page, "b", "Writer").getAttribute("aria-current"), "true");
  // An agent with no chat yet: a new one.
  await agent(page, "a", "Mia").click();
  await page.getByText("Chat with Mia first", { exact: true }).waitFor();
}, { conversations: { "b:Writer": [
  { id: "conv-2", title: "Chapter two", updated_at: iso(HOUR), turns: 4, running: null, asking: false, default: false },
  { id: "default-Writer", title: "Writer", updated_at: iso(9 * HOUR), turns: 2, running: null, asking: false, default: true },
] } }));

test("an agent with no chat yet opens its first chat; until it has one, New chat opens that one too", () => fixture(async (page, { calls }) => {
  await agent(page, "a", "Mia").click();
  await page.getByText("Chat with Mia first", { exact: true }).waitFor();
  assert.deepEqual(await page.evaluate(() => window.opened.at(-1)), { name: "Mia", project: "a" });
  await page.keyboard.press("Meta+n");
  await page.waitForFunction(() => window.opened.length === 2);
  assert.deepEqual(await page.evaluate(() => window.opened.at(-1)), { name: "Mia", project: "a" }, "no second chat beside a default one that does not exist");
  assert.equal(calls.filter((call) => call.method === "resource" && call.params.operation.kind === "agent_conversation_start").length, 0);
  // Once it has its default chat, New chat is a new one.
  await agent(page, "b", "Writer").click();
  await page.getByText("Chat with Writer first", { exact: true }).waitFor();
  await page.keyboard.press("Meta+n");
  await page.getByText("Chat with Writer new", { exact: true }).waitFor();
}, { conversations: { "a:Mia": [] } }));

test("⌘-click opens ARK's newest chat as a chat tab and an agent as a click does", () => fixture(async (page) => {
  await agent(page, "b", "Writer").click({ modifiers: ["Meta"] });
  await page.getByText("Chat with Writer first", { exact: true }).waitFor();
  await page.locator('#agents .agent-btn[data-key="ark"]').click({ modifiers: ["Meta"] });
  await page.waitForFunction(() => window.ark.summary().session.id === "chat-b");
  assert.equal(await page.locator('#agents .agent-btn[data-key="ark"]').getAttribute("aria-current"), "true");
}));

test("an app opening an agent's chat in another folder marks that folder's agent", () => fixture(async (page) => {
  await page.evaluate(() => window.ark.openView("agent-chat", { name: "Mia", project: "b" }));
  await page.getByText("Chat with Mia first", { exact: true }).waitFor();
  await page.waitForFunction(() => document.querySelector('#agents .agent-btn[data-key="b/Mia"]')?.getAttribute("aria-current") === "true");
  assert.equal(await agent(page, "a", "Mia").getAttribute("aria-current"), null);
}));

test("ARK opens its newest chat with turns, in its own folder", () => fixture(async (page, { calls }) => {
  await page.locator('#agents .agent-btn[data-key="ark"]').click();
  await page.waitForFunction(() => window.ark.summary().session.id === "chat-b");
  assert.deepEqual(calls.filter((call) => call.method === "open_session").map((call) => call.params.id), ["chat-b"]);
  assert.equal(await page.evaluate(() => window.ark.summary().project.id), "b");
}, { general: [
  { id: "chat-new", title: "", turns: 0, updated_at: iso(1000), project: "a", project_name: "Notes" },
  { id: "chat-b", title: "Garden plan", turns: 3, updated_at: iso(HOUR), project: "b", project_name: "Writing" },
  { id: "chat-a", title: "First draft", turns: 2, updated_at: iso(2 * HOUR), project: "a", project_name: "Notes" },
] }));

// The latest chat is looked up before it opens; what the person asks for meanwhile wins.
const general = [{ id: "chat-z", title: "Trip", turns: 2, updated_at: iso(1000), project: "a", project_name: "Notes" }, { id: "chat-b", title: "Garden plan", turns: 3, updated_at: iso(HOUR), project: "b", project_name: "Notes" }];
for (const [name, ask, landed] of [
  ["a new chat", (page) => page.keyboard.press("Meta+n"), () => window.ark.summary().session.id.startsWith("new-")],
  ["another chat", (page) => page.evaluate(() => window.ark.openSession("chat-a")), () => window.ark.summary().session.id === "chat-a"],
  ["another project", (page) => page.evaluate(() => window.ark.openProject("b")), () => window.ark.summary().session.id === "chat-b"],
]) {
  test(`ARK's latest chat does not open over ${name} asked for meanwhile`, () => fixture(async (page, { calls, control }) => {
    let release;
    control.holdGeneral = new Promise((resolve) => { release = resolve; });
    const asked = page.waitForRequest((request) => (request.postData() || "").includes('"general":true'));
    await page.locator('#agents .agent-btn[data-key="ark"]').click();
    await asked;
    await ask(page);
    await page.waitForFunction(landed);
    const chosen = await page.evaluate(() => window.ark.summary().session.id);
    await page.locator("#input").fill("for this chat");
    const answered = page.waitForResponse((response) => (response.request().postData() || "").includes('"general":true'));
    release();
    await answered;
    await page.waitForTimeout(200);
    assert.equal(await page.evaluate(() => window.ark.summary().session.id), chosen);
    assert.equal(await page.locator("#input").inputValue(), "for this chat");
    assert.equal(calls.some((call) => call.method === "open_session" && call.params.id === "chat-z"), false);
  }, { general }));
}

test("⌘N, the tile menu and /new start a chat with the agent in view", () => fixture(async (page, { calls }) => {
  await page.keyboard.press("Meta+n");
  await page.waitForFunction(() => window.ark.summary().session.id.startsWith("new-"));
  assert.equal(calls.filter((call) => call.method === "new_session").length, 1);
  await agent(page, "c", "Editor").click();
  await page.getByText(/Chat with Editor/).waitFor();
  await agent(page, "c", "Editor").click({ button: "right" });
  await page.getByRole("menuitem", { name: "New chat", exact: true }).click();
  await page.getByText("Chat with Editor new", { exact: true }).waitFor();
  assert.deepEqual(await page.evaluate(() => window.opened.at(-1)), { name: "Editor", project: "c", conversation: "new" });
  await page.keyboard.press("Meta+n");
  await page.waitForFunction(() => window.opened.filter((open) => open.conversation === "new").length === 2);
  // An agent on an agent program has one chat: New chat opens that one, its menu has no New chat.
  await agent(page, "d", "Scout").click();
  await page.getByText(/Chat with Scout/).waitFor();
  await page.keyboard.press("Meta+n");
  await page.waitForFunction(() => window.opened.at(-1).name === "Scout" && !window.opened.at(-1).conversation);
  await agent(page, "d", "Scout").click({ button: "right" });
  assert.deepEqual(await page.locator(".context-menu .menu-item").allTextContents(), ["All chats", "Pin"]);
  await page.keyboard.press("Escape");
  // Back to ARK: /new is a new ARK chat.
  await page.locator('#agents .agent-btn[data-key="ark"]').click();
  // The tile opens ARK's latest chat; /new before that ends is another case.
  await page.waitForFunction(() => window.ark.summary().session.id === "chat-a");
  await page.locator("#input").waitFor();
  await page.locator("#input").fill("/new");
  await page.locator("#input").press("Enter");
  await page.waitForFunction(() => window.ark.summary().session.id === "new-2");
  assert.equal(calls.filter((call) => call.method === "new_session").length, 2);
}, { agents: agentRows(4, { program: ["Scout"] }) }));

test("the title bar names the agent at once while its chat has not read it yet, then the chat's own identity replaces it", () => fixture(async (page) => {
  await page.evaluate(() => { window.holdIdentity = true; });
  await agent(page, "b", "Writer").click();
  await page.waitForFunction(() => window.opened.some((o) => o.name === "Writer"));
  const chip = page.locator("#chat-identity");
  assert.equal(await chip.count(), 1, "the capsule is there before the chat answers");
  assert.equal(await chip.locator(".identity-name").textContent(), "Writer");
  assert.equal(await chip.locator(".agent-face").count(), 1, "with the agent's face");
  assert.equal(await chip.getAttribute("title"), "Writer");
  await shot(page, "title-chip-arriving");
  await page.locator(".identity-title-btn").click();
  await page.locator(".identity-panel, .insp-pane, [data-details]").first().waitFor({ state: "attached" }).catch(() => {});
  await page.keyboard.press("Escape");
  await page.evaluate(() => { window.holdIdentity = false; window.ark.refreshViewTitle(); });
  await page.waitForFunction(() => document.querySelector("#chat-identity")?.title === "Writer chat");
}));

test("the chats button opens Recent chats: placeholders, list, current checked, All chats, error, empty", () => fixture(async (page, { control }) => {
  const title = page.locator(".identity-chats-btn");
  await title.waitFor();
  assert.equal(await title.getAttribute("aria-label"), "Chats");
  assert.match(await page.locator(".identity-title-btn").getAttribute("aria-label"), /: details$/);
  await title.click();
  const menu = page.locator(".recent-menu");
  await menu.locator(".recent-row").first().waitFor();
  assert.deepEqual(await menu.locator(".recent-title").allTextContents(), [...Array(8)].map((_, i) => `Chat ${i}`));
  assert.deepEqual(await menu.locator(".recent-folder").evaluateAll((nodes) => nodes.slice(0, 2).map((node) => node.textContent)), ["Writing", "Notes"]);
  assert.equal(await menu.locator('[aria-checked="true"] .recent-title').textContent(), "Chat 1");
  assert.equal(await menu.getByRole("menuitem", { name: "All chats" }).count(), 1);
  await shot(page, "recent-chats-light");
  await page.keyboard.press("Escape");
  await menu.waitFor({ state: "detached" });
  assert.equal(await title.evaluate((node) => document.activeElement === node), true, "Escape returns focus to the chats button");
  // An agent's chats: first time placeholders, then the rows; a failure says so and retries.
  await agent(page, "b", "Writer").click();
  await page.getByText(/Chat with Writer/).waitFor();
  let release;
  control.holdConversations = new Promise((resolve) => { release = resolve; });
  await page.locator(".identity-chats-btn").press("Enter");
  await page.locator(".recent-menu .recent-ghost").first().waitFor();
  assert.equal(await page.locator(".recent-menu .recent-ghost").count(), 3);
  release();
  control.holdConversations = null;
  await page.locator(".recent-menu .recent-row").first().waitFor();
  assert.equal(await page.locator('.recent-menu [aria-checked="true"]').evaluate((node) => document.activeElement === node), true, "opens on the current chat");
  await page.keyboard.press("Escape");
  await page.locator(".recent-menu").waitFor({ state: "detached" });
  control.failConversations = true;
  await page.locator(".identity-chats-btn").click();
  await page.getByText("Could not load", { exact: true }).waitFor();
  assert.equal(await page.locator(".recent-menu .recent-row").count(), 2, "the last list stays");
  control.failConversations = false;
  await page.getByRole("menuitem", { name: "Try again" }).click();
  await page.locator(".recent-menu .recent-error").waitFor({ state: "detached" });
  await page.getByRole("menuitemradio", { name: /Draft two/ }).click();
  await page.getByText("Chat with Writer conv-x", { exact: true }).waitFor();
}, {
  general: [...Array(10)].map((_, i) => ({ id: i === 1 ? "chat-a" : `chat-${i}`, title: `Chat ${i}`, turns: 1, updated_at: iso(i * HOUR), project: i % 2 ? "a" : "b", project_name: i % 2 ? "Notes" : "Writing" })),
  conversations: { "b:Writer": [
    { id: "conv-x", title: "Draft two", updated_at: iso(HOUR), turns: 1, running: "task-1", asking: false, default: false },
    { id: "default-Writer", title: "Writer", updated_at: iso(3 * HOUR), turns: 3, running: null, asking: true, default: true },
  ] },
}));

test("an agent with no other chat has only New chat in its menu", () => fixture(async (page) => {
  await agent(page, "a", "Mia").click();
  await page.getByText(/Chat with Mia/).waitFor();
  await page.locator(".identity-chats-btn").click();
  await page.locator(".recent-menu .recent-list[aria-busy=false]").waitFor({ state: "attached" });
  assert.deepEqual(await page.locator(".recent-menu .menu-item").allInnerTexts().then((texts) => texts.map((t) => t.split("\n")[0])), ["New chat"]);
}, { conversations: { "a:Mia": [] } }));

test("/history opens this agent's chats in the search overlay, filtered by the words, and Enter opens", () => fixture(async (page) => {
  await page.locator("#input").fill("/history garden");
  await page.locator("#input").press("Enter");
  const input = page.locator(".palette-input");
  await input.waitFor();
  assert.equal(await input.inputValue(), "garden");
  await page.locator(".palette-item").first().waitFor();
  assert.deepEqual(await page.locator(".palette-item .palette-item-main > span:first-child").allTextContents(), ["Garden plan"]);
  assert.match(await page.locator(".palette-item").first().textContent(), /Writing/);
  await shot(page, "history-overlay-light");
  await input.press("Enter");
  await page.waitForFunction(() => window.ark.summary().session.id === "chat-b");
  // From a tile's menu, an agent's chats.
  await agent(page, "b", "Writer").click({ button: "right" });
  await page.getByRole("menuitem", { name: "All chats", exact: true }).click();
  await page.locator(".palette-item").first().waitFor();
  assert.equal(await page.locator(".palette-input").getAttribute("placeholder"), "Search chats with Writer");
  await page.locator(".palette-input").fill("two");
  assert.deepEqual(await page.locator(".palette-item .palette-item-main > span:first-child").allTextContents(), ["Chapter two"]);
  await page.keyboard.press("Enter");
  await page.getByText("Chat with Writer conv-2", { exact: true }).waitFor();
}, { conversations: { "b:Writer": [
  { id: "conv-2", title: "Chapter two", updated_at: iso(HOUR), turns: 4, running: null, asking: false, default: false },
  { id: "default-Writer", title: "Chapter one", updated_at: iso(9 * HOUR), turns: 2, running: null, asking: false, default: true },
] } }));

const searchConversations = { "b:Writer": [
  { id: "conv-2", title: "Chapter two", updated_at: iso(HOUR), turns: 0, running: "task-2", asking: false, default: false },
  { id: "default-Writer", title: "Chapter one", updated_at: iso(9 * HOUR), turns: 2, running: null, asking: false, default: true },
], "c:Editor": [{ id: "default-Editor", title: "Edits of a deleted agent", updated_at: iso(HOUR), turns: 3, running: null, asking: false, default: true }] };
const searchGeneral = [
  { id: "chat-a", title: "First draft", turns: 2, updated_at: iso(2 * HOUR), project: "a", project_name: "Notes" },
  { id: "chat-c", title: "Old chat in a hidden folder", turns: 2, updated_at: iso(HOUR), project: "c", project_name: "Garden" },
];
const searchRows = async (page) => {
  await page.locator("#search-chats").click();
  await page.locator('#chat-search-results[aria-busy="false"]').waitFor();
  return page.locator(".palette-item .palette-item-main > span:first-child").allTextContents();
};

test("Search lists agents' chats, a running one too, and nothing from a hidden folder", () => fixture(async (page) => {
  const titles = await searchRows(page);
  assert.ok(titles.includes("Chapter two"), `a chat whose first turn runs is found: ${titles}`);
  assert.ok(titles.includes("Chapter one"));
  assert.ok(titles.includes("First draft"), "ARK's chats stay while the window has ARK");
  assert.ok(!titles.includes("Old chat in a hidden folder"), `hidden folder's chats stay out: ${titles}`);
  assert.ok(!titles.includes("Edits of a deleted agent"), "a hidden folder's agent stays out");
  const running = page.locator(".palette-item", { hasText: "Chapter two" });
  assert.match(await running.innerText(), /Writer/);
  assert.match(await running.innerText(), /Working/);
  await page.locator(".palette-input").fill("chapter two");
  await page.keyboard.press("Enter");
  await page.getByText("Chat with Writer conv-2", { exact: true }).waitFor();
}, { conversations: searchConversations, general: searchGeneral, hidden: [{ id: "c", name: "Garden" }] }));

// An agent's chat in a folder is also one of that folder's chats, and its finished work is a row of
// its own. Either one opened it as ARK's, with the box writing to ARK.
for (const [from, words] of [["the folder's chats", "chapter one"], ["finished work", "quantities"]]) {
  test(`Search opens an agent's chat as the agent's, found by ${from}`, () => fixture(async (page, { control, emit }) => {
    control.attention = { notes: [], away: [], items: [{ id: "finished/t1/1", kind: "finished", project: "b", title: "Count them", agent: "Writer", line: "Done", at_ms: now, done: { chat: "default-Writer", said: "quantities counted", files: [], seen: true } }] };
    await emit({ kind: "attention" });
    await page.waitForTimeout(400);
    await searchRows(page);
    await page.locator(".palette-input").fill(words);
    await page.keyboard.press("Enter");
    await page.getByText("Chat with Writer default-Writer", { exact: true }).waitFor({ timeout: 4000 });
  }, { conversations: searchConversations, general: [{ id: "default-Writer", title: "Chapter one", turns: 2, updated_at: iso(0), project: "b", project_name: "Folder B" }] }));
}

// An agent on another computer keeps its chats there, and this computer has no record of them. Search
// lists them by name and opens one there; it said "Some results are not available" before.
test("Search lists an agent on another computer and opens its chat there", () => fixture(async (page, { control }) => {
  await page.locator("#agents .agent-live-row").first().waitFor();
  const asked = control.placedChatsCalls;
  const titles = await searchRows(page);
  assert.equal(await page.locator(".palette-note").count(), 0, "no warning for an agent of another computer");
  assert.ok(titles.includes("Scout notes") && titles.includes("Scout plan"), `${titles}`);
  assert.equal(await page.locator(".palette-item", { hasText: "Scout plan" }).locator(".palette-item-main .palette-hint").textContent(), "Scout", "the row says whose chat it is, not where it runs");
  assert.equal(control.placedChatsCalls, asked + 1, "asked the agent's computer through this one");
  await page.locator(".palette-input").fill("scout notes");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => window.openedAt);
  assert.deepEqual(await page.evaluate(() => window.openedAt), { runtime: "laptop", project: "remote-p", session: "held-1" });
  assert.deepEqual(await page.evaluate(() => window.opened.at(-1)), { name: "Scout", project: "a", conversation: "far-2" });
}, {
  agents: [...agentRows(3), { project: "a", project_name: "Folder A", name: "Scout", title: "", role: "", state: "idle", asking: false, running: [], updated_ms: now, preview: "", program: false, place: "laptop", online: true, session: "held-1" }],
  held: { "held-1": { runtime: "laptop", project: "remote-p" } },
  conversations: { "far:Scout": [
    { id: "far-2", title: "Scout notes", updated_at: iso(HOUR), turns: 3, running: null, asking: false, default: false },
    { id: "default-Scout", title: "Scout plan", updated_at: iso(5 * HOUR), turns: 2, running: null, asking: false, default: true },
  ] },
}));

// With a chat of another computer on screen, this computer's agents are still asked here. Search
// asked the other computer, which knows no folder of this one ("Some results are not available"),
// found live with an agent of a second Mac open.
test("Search with another computer's chat on screen lists this computer's agents' chats", () => fixture(async (page, { control }) => {
  await page.locator('#agents .agent-btn[data-name="scout"]').first().click();
  await page.waitForFunction(() => window.openedAt);
  const titles = await searchRows(page);
  assert.equal(await page.locator(".palette-note").count(), 0, "no warning");
  assert.ok(titles.includes("Chapter one"), `${titles}`);
  assert.ok(titles.includes("Scout notes"), `${titles}`);
  assert.ok(control.agentChatsCalls > 0, "asked this computer");
}, {
  conversations: { ...searchConversations, "far:Scout": [{ id: "far-2", title: "Scout notes", updated_at: iso(HOUR), turns: 3, running: null, asking: false, default: false }] },
  agents: [...agentRows(3), { project: "a", project_name: "Folder A", name: "Scout", title: "", role: "", state: "idle", asking: false, running: [], updated_ms: now, preview: "", program: false, place: "laptop", online: true, session: "held-1" }],
  held: { "held-1": { runtime: "laptop", project: "remote-p" } },
}));

// An agent placed on another computer keeps its chats there. Its Chats menu lists them, asked of that
// computer through this one, while its own chat is shown (Search covers a chat of this computer
// shown); a past chat opens on that computer. It said "Could not load" before.
{
  test("the Chats menu of an agent on another computer lists its chats there", () => fixture(async (page, { control }) => {
    await page.locator('#agents .agent-btn[data-name="scout"]').first().click();
    await page.waitForFunction(() => window.openedAt);
    await page.locator(".identity-chats-btn").click();
    await page.locator(".recent-menu").waitFor({ state: "attached" });
    await page.locator(".recent-row", { hasText: "Scout notes" }).waitFor();
    assert.equal(await page.locator(".recent-error").count(), 0, "no Could not load");
    assert.ok(control.placedChatsCalls >= 1, "asked the agent's computer through this one");
    await page.locator(".recent-row", { hasText: "Scout notes" }).click();
    await page.waitForFunction(() => window.opened.at(-1)?.conversation === "far-2");
    assert.deepEqual(await page.evaluate(() => window.opened.at(-1)), { name: "Scout", project: "a", conversation: "far-2" });
    assert.deepEqual(await page.evaluate(() => window.openedAt), { runtime: "laptop", project: "remote-p", session: "held-1" });
  }, {
    agents: [...agentRows(3), { project: "a", project_name: "Folder A", name: "Scout", title: "", role: "", state: "idle", asking: false, running: [], updated_ms: now, preview: "", program: false, place: "laptop", online: true, session: "held-1" }],
    held: { "held-1": { runtime: "laptop", project: "remote-p" } },
    conversations: { "far:Scout": [
      { id: "far-2", title: "Scout notes", updated_at: iso(HOUR), turns: 3, running: null, asking: false, default: false },
      { id: "default-Scout", title: "Scout plan", updated_at: iso(5 * HOUR), turns: 2, running: null, asking: false, default: true },
    ] },
  }));
}

// An agent on another computer in the fixture: `extra` changes its row.
const farScout = (extra = {}) => ({ project: "a", project_name: "Folder A", name: "Scout", title: "", role: "", state: "idle", asking: false, running: [], updated_ms: now, preview: "", program: false, place: "laptop", online: true, session: "held-1", ...extra });
const farHeld = { "held-1": { runtime: "laptop", project: "remote-p" } };

test("the Chats menu of an agent on a computer that does not answer says why, with Try again", () => fixture(async (page, { control }) => {
  control.failPlaced = "laptop did not answer in time";
  await page.locator('#agents .agent-btn[data-name="scout"]').first().click();
  await page.waitForFunction(() => window.openedAt);
  await page.locator(".identity-chats-btn").click();
  await page.locator(".recent-error").waitFor();
  assert.equal(await page.locator(".recent-error .recent-reason").textContent(), "laptop did not answer in time");
  assert.equal(await page.locator(".recent-error").getByText("Could not load", { exact: true }).count(), 1);
  control.failPlaced = null;
  await page.getByRole("menuitem", { name: "Try again" }).click();
  await page.locator(".recent-row").first().waitFor();
  assert.equal(await page.locator(".recent-error").count(), 0);
}, { agents: [...agentRows(3), farScout()], held: farHeld }));

test("a raw failure in the Chats menu is worded plainly, never shown as it came", () => fixture(async (page, { control }) => {
  control.failPlaced = "provider: anthropic returned 500: {\"error\":\"x\"}";
  await page.locator('#agents .agent-btn[data-name="scout"]').first().click();
  await page.waitForFunction(() => window.openedAt);
  await page.locator(".identity-chats-btn").click();
  await page.locator(".recent-error").waitFor();
  const reason = await page.locator(".recent-reason").textContent();
  assert.doesNotMatch(reason, /provider|\{|returned/);
}, { agents: [...agentRows(3), farScout()], held: farHeld }));

test("a computer's raw failure in the Chats menu is worded plainly and keeps the computer's name", () => fixture(async (page, { control }) => {
  control.failPlaced = "laptop: serde: expected value at line 1 column 1";
  await page.locator('#agents .agent-btn[data-name="scout"]').first().click();
  await page.waitForFunction(() => window.openedAt);
  await page.locator(".identity-chats-btn").click();
  await page.locator(".recent-error").waitFor();
  assert.equal(await page.locator(".recent-reason").textContent(), "laptop sent a reply ARK could not read. Try again.");
}, { agents: [...agentRows(3), farScout()], held: farHeld }));

// A computer that went away since the sidebar read it counts as a source that is not available:
// Search says so, and still lists what it could read.
test("Search with a far computer that does not answer says some results are not available and keeps the rest", () => fixture(async (page, { control }) => {
  control.failPlaced = "laptop is not answering";
  const titles = await searchRows(page);
  assert.equal(await page.locator(".palette-note").count(), 1);
  assert.match(await page.locator(".palette-note").innerText(), /Some results are not available/);
  assert.ok(titles.includes("Chapter one"), `this computer's chats stay: ${titles}`);
  assert.ok(!titles.some((t) => t.startsWith("Scout")), `${titles}`);
  control.failPlaced = null;
  await page.locator(".palette-note").getByRole("button", { name: "Try again" }).click();
  await page.locator(".palette-item", { hasText: "Scout notes" }).waitFor();
  assert.equal(await page.locator(".palette-note").count(), 0);
}, {
  conversations: { ...searchConversations, "far:Scout": [{ id: "far-2", title: "Scout notes", updated_at: iso(HOUR), turns: 3, running: null, asking: false, default: false }] },
  agents: [...agentRows(3), farScout()], held: farHeld,
}));

// New chat starts a conversation, as it does for an agent of this computer: it opened the agent's
// held chat (its existing conversation) before.
test("New chat with an agent on another computer starts a new conversation there", () => fixture(async (page) => {
  await agent(page, "a", "Scout").click({ button: "right" });
  await page.getByRole("menuitem", { name: "New chat", exact: true }).click();
  await page.waitForFunction(() => window.opened.at(-1)?.conversation === "new");
  assert.deepEqual(await page.evaluate(() => window.opened.at(-1)), { name: "Scout", project: "a", conversation: "new" });
  assert.deepEqual(await page.evaluate(() => window.openedAt), { runtime: "laptop", project: "remote-p", session: "held-1" });
  // ⌘N does the same with the agent in view.
  await page.keyboard.press("Meta+n");
  await page.waitForFunction(() => window.opened.filter((open) => open.conversation === "new").length === 2);
  assert.equal(await page.evaluate(() => window.ark.summary().location.runtime), "laptop", "the window stays on that computer");
}, { agents: [...agentRows(3), farScout()], held: farHeld }));

test("New chat with an agent on another computer that has no default chat yet opens that one", () => fixture(async (page) => {
  await agent(page, "a", "Scout").click({ button: "right" });
  await page.getByRole("menuitem", { name: "New chat", exact: true }).click();
  await page.waitForFunction(() => window.opened.at(-1)?.name === "Scout");
  assert.deepEqual(await page.evaluate(() => window.opened.at(-1)), { name: "Scout", project: "a" });
}, { agents: [...agentRows(3), farScout()], held: farHeld, conversations: { "far:Scout": [{ id: "far-2", title: "Scout notes", updated_at: iso(HOUR), turns: 3, running: null, asking: false, default: false }] } }));

test("New chat with an agent on a computer that does not answer says so and opens nothing", () => fixture(async (page, { control }) => {
  control.failPlaced = "laptop did not answer in time";
  await agent(page, "a", "Scout").click({ button: "right" });
  await page.getByRole("menuitem", { name: "New chat", exact: true }).click();
  await page.locator(".toast", { hasText: "laptop did not answer in time" }).waitFor();
  assert.equal(await page.evaluate(() => window.opened.length), 0);
}, { agents: [...agentRows(3), farScout()], held: farHeld }));

// An agent on another computer shows what it does there: the mark, its line and its chats at work.
test("an agent on another computer shows Needs you and its chats at work under it, and a click opens that chat there", () => fixture(async (page) => {
  const scout = page.locator('#agents .agent-item[data-key="a/Scout"]');
  // Said once: the waiting chat under the row says it, and the row keeps its mark.
  await scout.locator('.agent-mark[data-mark="asking"]').waitFor();
  assert.equal(await scout.getByText("Needs you").count(), 0);
  const live = page.locator('#agents .agent-item[data-agent="a/Scout"] .agent-live-row');
  assert.deepEqual(await live.evaluateAll((rows) => rows.slice(0, 2).map((row) => row.querySelector(".agent-live-title").textContent)), ["Fix the pay button", "Release notes"]);
  assert.equal(await live.nth(0).getAttribute("data-mark"), "asking");
  await live.nth(1).click();
  await page.waitForFunction(() => window.opened.at(-1)?.conversation === "c2");
  assert.deepEqual(await page.evaluate(() => window.opened.at(-1)), { name: "Scout", project: "a", conversation: "c2" });
  assert.deepEqual(await page.evaluate(() => window.openedAt), { runtime: "laptop", project: "remote-p", session: "held-1" }, "opened on its computer");
}, {
  agents: [...agentRows(3), farScout({ state: "running", asking: true, running: ["t1", "t2"], live: [
    { id: "c1", title: "Fix the pay button", asking: true, default: false },
    { id: "c2", title: "Release notes", asking: false, default: false },
  ] })],
  held: farHeld,
}));

test("an agent on another computer whose work was not read still shows Working, and none listed under it", () => fixture(async (page) => {
  const scout = page.locator('#agents .agent-item[data-key="a/Scout"]');
  await scout.locator(".agent-sub").waitFor();
  assert.equal(await scout.locator(".agent-sub").textContent(), "Working");
  assert.equal(await page.locator("#agents .agent-live-row").count(), 0);
}, { agents: [...agentRows(3), farScout({ state: "running", running: ["t1"], live: null })], held: farHeld }));

// An agent's Terminal opens in its own folder on the computer it runs on.
test("the Terminal of an agent on another computer names the agent and that computer", () => fixture(async (page, { control }) => {
  await agent(page, "a", "Scout").click();
  await page.waitForFunction(() => window.openedAt);
  await page.evaluate(() => window.ark.openPanel("terminal"));
  for (let i = 0; i < 100 && !control.terminals?.length; i++) await page.waitForTimeout(20);
  assert.deepEqual(control.terminals.map(({ place, agent }) => ({ place, agent })), [{ place: "laptop", agent: "Scout" }]);
}, { agents: [...agentRows(3), farScout()], held: farHeld }));

test("Search in an app with only its agents lists their chats and the old ones that have no agent", () => fixture(async (page) => {
  await page.evaluate(() => { window.ark.newAgent({ assistant: false, open() {} }); window.ark.refreshSidebar(); });
  await page.waitForFunction(() => !document.querySelector('#agents [data-key="ark"]'));
  const titles = await searchRows(page);
  assert.ok(titles.includes("Chapter two"), `${titles}`);
  assert.ok(titles.includes("First draft"), `an old chat stays readable: ${titles}`);
  assert.ok(!titles.includes("ARK"), `${titles}`);
}, { conversations: searchConversations, general: searchGeneral, hidden: [{ id: "c", name: "Garden" }] }));

test("the list is one tab stop: arrows by tile row, Home, End, typeahead and the menu key", () => fixture(async (page) => {
  await page.locator("#new-agent").focus();
  await page.keyboard.press("Tab");
  const focused = () => page.evaluate(() => document.activeElement?.dataset.key?.replace("/", "/"));
  assert.equal(await focused(), "ark");
  await page.keyboard.press("ArrowRight");
  const second = await focused();
  await page.keyboard.press("ArrowDown");
  const order = (await keys(page)).map(([, key]) => key);
  assert.equal(await focused(), order[3], "down moves by a row of two tiles");
  await page.keyboard.press("ArrowDown");
  assert.equal(await focused(), order[4], "past the tiles: the first row");
  await page.keyboard.press("ArrowDown");
  assert.equal(await focused(), order[5]);
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("ArrowUp");
  assert.equal(await focused(), order[3], "up from the first row: the last tile");
  await page.keyboard.press("End");
  assert.equal(await focused(), order.at(-1));
  await page.keyboard.press("Home");
  assert.equal(await focused(), "ark");
  await page.keyboard.press("p");
  assert.equal(await focused(), "e/Planner");
  assert.equal(await page.locator("#agents .agent-btn[tabindex='0']").count(), 1);
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.press("Tab");
  assert.equal(await focused(), "e/Planner", "the list remembers its stop");
  await page.keyboard.press("Shift+F10");
  await page.getByRole("menuitem", { name: "New chat", exact: true }).waitFor();
  await page.keyboard.press("Escape");
  await page.keyboard.press("Enter");
  await page.getByText(/Chat with Planner/).waitFor();
  assert.notEqual(second, "ark");
}, { agents: agentRows(10), pins: agentRows(10).slice(0, 3).map((row) => [row.project, row.name]) }));

test("an agents call that fails leaves ARK working with a way to try again", () => fixture(async (page, { control }) => {
  await page.getByText("Agents unavailable", { exact: true }).waitFor();
  assert.deepEqual(await keys(page), [["tile", "ark"]]);
  control.failAgents = false;
  await page.getByRole("button", { name: "Try again" }).click();
  await page.waitForFunction(() => document.querySelectorAll("#agents .agent-btn").length === 6);
  assert.equal(await page.locator("#agents-note").isHidden(), true);
}, { failAgents: true }));

test("while agents load, ARK is there at once and three placeholder tiles follow", () => fixture(async (page, { control }) => {
  await page.locator(".agent-item.placeholder").first().waitFor();
  assert.equal(await page.locator(".agent-item.placeholder").count(), 3);
  assert.deepEqual(await keys(page), [["tile", "ark"]]);
  control.release();
  await page.waitForFunction(() => document.querySelectorAll("#agents .agent-btn").length === 6);
  assert.equal(await page.locator(".agent-item.placeholder").count(), 0);
}, { holdAgents: true }));

test("a question in an ARK chat or a waiting board item marks ARK as needing the person", () => fixture(async (page, { emit }) => {
  const ark = page.locator('#agents .agent-btn[data-key="ark"]');
  await page.waitForFunction(() => document.querySelector('#agents .agent-btn[data-key="ark"]')?.getAttribute("aria-label") === "ARK, needs you");
  assert.equal(await ark.locator('.agent-mark[data-mark="asking"]').count(), 1, "board item waiting");
  await emit({ kind: "working", working: [{ session: "chat-b", project: "b" }] });
  assert.equal(await ark.getAttribute("aria-label"), "ARK, needs you", "needs you wins over working");
}, { board: { boards: [{ id: "bd", goal: "Launch" }], items: [{ id: "w1", board: "bd", title: "Sign the brief", state: "todo", owner: "user", blocked: "needs a yes", tasks: [] }], tasks: {}, agents: [] } }));

for (const theme of [null, "dark"]) test(`a board item shows its status and owner under the title, the owner as the sidebar names and draws it${theme ? ` (${theme})` : ""}`, () => fixture(async (page) => {
  await page.evaluate(() => window.ark.openPanel("board", { board: "bd" }));
  await page.locator(".bd-card", { hasText: "Analize marketing" }).click();
  const panel = page.locator(".bd-detail .bd-panel");
  await panel.waitFor();
  // All at once: the title is fitted a frame after the panel opens, and moves what is under it.
  const [title, status, owner, note] = await panel.evaluate((node) => [".bd-p-title", '[aria-label^="Status:"]', '[aria-label^="Assigned to:"]', ".bd-p-note"].map((selector) => node.querySelector(selector).getBoundingClientRect().top));
  assert.ok(title < status && status < note, "status sits between the title and the note");
  assert.ok(Math.abs(status - owner) < 4, "status and owner share a row");
  const chip = panel.getByRole("button", { name: "Assigned to: Censu CMO", exact: true });
  assert.equal(await chip.locator(".agent-face").count(), 1, "the agent's face, not a letter");
  assert.equal(await panel.locator(".bd-avatar").count(), 0);
  assert.equal(await panel.getByText("censu-cmo", { exact: true }).count(), 0, "no id where the name is");
  await shot(page, `board-item${theme ? `-${theme}` : ""}`);
}, { board: { boards: [{ id: "bd", goal: "Launch" }], items: [{ id: "w1", board: "bd", title: "Analize marketing and content creation guidelines", state: "todo", owner: "censu-cmo", tasks: [], log: [{ by: "chat", text: "Added", at_ms: now - HOUR }] }], tasks: {}, agents: [{ name: "censu-cmo", title: "Censu CMO", look: "pearl", role: "marketing" }] }, theme }));

const read = { boards: [{ id: "bd", goal: "Launch" }], items: [{ id: "w1", board: "bd", title: "Write the post", state: "todo", owner: "leo", tasks: [], log: Array.from({ length: 40 }, (_, i) => ({ by: "chat", text: `Step ${i}`, at_ms: now - HOUR })) }], tasks: {}, agents: [{ name: "leo", title: "Leo", look: "pearl", role: "writing" }] };
test("a board item read again keeps its open menu, the press, the focus, the typed words and the scroll place", () => fixture(async (page, { control, emit }) => {
  await page.evaluate(() => window.ark.openPanel("board", { board: "bd" }));
  const card = page.locator(".bd-card", { hasText: "Write the post" });
  await card.waitFor();
  const panel = page.locator(".bd-detail .bd-panel");
  const owner = panel.getByRole("button", { name: "Assigned to: Leo", exact: true });
  const status = panel.getByRole("button", { name: "Status: To do", exact: true });
  // The answer is held back, so the panel is in use when it is drawn again.
  const readAgain = async (due) => {
    let answer;
    control.holdBoard = new Promise((done) => { answer = done; });
    await emit({ kind: "orch", event: { type: "task_progress" } });
    return async () => {
      read.items[0].due = due; answer();
      const shown = panel.getByRole("button", { name: /^Due: / }).filter({ hasNotText: "No due date" });
      // A change in the Tasks store meanwhile makes the panel drop this read as old: the next event brings it.
      for (let i = 0; i < 50 && !await shown.isVisible(); i++) { await emit({ kind: "orch", event: { type: "task_progress" } }); await page.waitForTimeout(100); }
      await shown.waitFor();
    };
  };
  delete read.items[0].due;
  await card.click();
  await panel.locator(".bd-p-history summary").click();
  const message = panel.getByRole("textbox", { name: "Message" });
  await message.fill("Half a sentence");
  const scroller = await panel.locator(".bd-p-history").evaluateHandle((node) => {
    while (node.scrollHeight <= node.clientHeight || !/auto|scroll/.test(getComputedStyle(node).overflowY)) node = node.parentElement;
    node.scrollTop = node.scrollHeight;
    return node;
  });
  const at = await scroller.evaluate((node) => node.scrollTop);
  assert.ok(at > 0, "the panel scrolls");
  let answer = await readAgain(dayOf(0));
  const chip = await owner.elementHandle();
  await chip.evaluate((node) => node.click());
  const menu = page.getByRole("menu").filter({ hasText: "No owner" });
  await menu.waitFor();
  await answer();
  assert.equal(await chip.evaluate((node) => node.isConnected), true, "the menu is still on its chip");
  assert.equal(await menu.isVisible(), true);
  await page.keyboard.press("Escape");
  assert.equal(await chip.evaluate((node) => node === document.activeElement), true, "the focus goes back to it");
  assert.equal(await message.inputValue(), "Half a sentence");
  assert.equal(await scroller.evaluate((node) => node.scrollTop), at, "the scroll place");
  read.items[0].due = undefined;
  await emit({ kind: "orch", event: { type: "task_progress" } });
  await panel.getByRole("button", { name: "Due: No due date" }).waitFor();
  answer = await readAgain(dayOf(1));
  await status.hover();
  await page.mouse.down();
  await answer();
  await page.mouse.up();
  await page.getByRole("menuitemradio", { name: "In progress" }).waitFor();
}, { board: read }));

for (const width of [1180, 390]) for (const theme of [null, "dark"]) test(`a ticket whose task has not started says why, not "Queued" (${width}${theme ? ", dark" : ""})`, () => fixture(async (page) => {
  const words = 'Next, after "Draft the January plan"';
  await page.evaluate(() => window.ark.openPanel("board", { board: "bd" }));
  await page.locator(".bd-card", { hasText: "Write the menu" }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Open task" }).click();
  const line = page.locator(".bd-detail .bd-p-busy");
  await line.waitFor();
  assert.equal(await line.innerText(), words);
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth), "no sideways scroll");
  await shot(page, `ticket-next-${width}${theme ? "-dark" : "-light"}`);
}, { board: { boards: [{ id: "bd", goal: "Launch" }], items: [{ id: "w1", board: "bd", title: "Write the menu", state: "todo", owner: "leo", tasks: ["t-2"], log: [] }], tasks: { "t-2": { owner: "leo", state: "queued", objective: "Write the menu", waits: 'Next, after "Draft the January plan"', view: { word: 'Next, after "Draft the January plan"', tone: "muted", live: true }, outputs: [] } }, agents: [{ name: "leo", title: "Leo", look: "pearl", role: "menus" }] }, theme, width }));

test("ark.rail and ark.projectSection are gone with a named error", () => fixture(async (page) => {
  const result = await page.evaluate(() => ["rail", "projectSection"].map((name) => {
    try { window.ark[name]({ id: "x", label: "x", render() {} }); return null; } catch (error) { return [error.name, error.message]; }
  }));
  for (const [name, message] of result) {
    assert.equal(name, "RemovedExtensionPoint");
    assert.match(message, /ADR 0110/);
  }
}, { agentView: false }));

test("narrow: the drawer lists agents and a pick closes it", () => fixture(async (page) => {
  await page.locator("#reveal-sidebar").click();
  await page.locator('.app[data-drawer="open"]').waitFor();
  const box = await agent(page, "b", "Writer").boundingBox();
  assert.ok(box.height >= 44 || (await agent(page, "b", "Writer").locator("xpath=..").getAttribute("data-kind")) === "tile");
  const width = await page.evaluate(() => document.documentElement.scrollWidth);
  assert.ok(width <= 390, "no sideways scroll");
  await agent(page, "b", "Writer").click();
  await page.locator('.app[data-drawer="closed"]').waitFor();
}, { width: 390, coarse: true }));

// Evidence only: `ARK_UI_SHOTS=<dir>` draws each state in light and dark. With
// `ARK_UI_BRAND_CSS=<path to a consumer's brand.css>`, faces wear that app's look.
const centers = (page) => page.evaluate(() => {
  const list = document.querySelector("#agents").getBoundingClientRect();
  const mid = list.left + list.width / 2;
  return [...document.querySelectorAll('#agents .agent-item[data-kind="tile"]')].map((item) => {
    const box = item.getBoundingClientRect();
    return [Math.round(box.top), Math.round(box.left + box.width / 2 - mid)];
  });
});

test("tiles sit centered: one alone, two side by side, a third alone on the next row", async () => {
  await fixture(async (page) => {
    assert.deepEqual((await centers(page)).map(([, dx]) => dx), [0], "ARK alone is centered");
  }, { agents: [] });
  await fixture(async (page) => {
    const tiles = await centers(page);
    assert.equal(tiles.length, 2);
    assert.equal(tiles[0][0], tiles[1][0], "one row");
    assert.ok(Math.abs(tiles[0][1] + tiles[1][1]) <= 1, "the pair is centered");
  }, { agents: agentRows(1) });
  await fixture(async (page) => {
    const tiles = await centers(page);
    assert.equal(tiles.length, 3);
    assert.ok(Math.abs(tiles[0][1] + tiles[1][1]) <= 1, "the first pair is centered");
    assert.ok(tiles[2][0] > tiles[0][0], "the third starts a row");
    assert.equal(tiles[2][1], 0, "and is centered on it");
    await shot(page, "sidebar-centered-3");
  }, { agents: agentRows(3), pins: agentRows(3).slice(0, 2).map((row) => [row.project, row.name]) });
});

test("tiles in a row share one height when a name takes two lines", () => fixture(async (page) => {
  const heights = await page.evaluate(() => [...document.querySelectorAll('#agents .agent-item[data-kind="tile"] > .agent-btn')]
    .map((button) => [Math.round(button.getBoundingClientRect().top), Math.round(button.getBoundingClientRect().height)]));
  assert.equal(heights.length, 2);
  assert.equal(heights[0][0], heights[1][0], "one row");
  assert.equal(heights[0][1], heights[1][1], "ARK's tile is as tall as the two-line name's");
  await shot(page, "sidebar-two-line-name");
}, { agents: agentRows(1).map((row) => ({ ...row, name: "Online Ecommerce CEO" })), width: 1180 }));

test("the header row is one size across the sidebar and the title bar, as the tiles are big", () => fixture(async (page) => {
  await agent(page, "a", "Mia").click();
  await page.getByText("Chat with Mia first", { exact: true }).waitFor();
  await page.waitForFunction(() => document.querySelector("#chat-identity"));
  const row = await page.evaluate(() => {
    const rect = (selector) => document.querySelector(selector).getBoundingClientRect();
    const name = getComputedStyle(document.querySelector(".identity-name"));
    return {
      topbar: rect(".topbar").height, sidebarTop: rect(".sidebar-top").height,
      face: rect("#chat-identity > *").width, name: parseFloat(name.fontSize), weight: Number(name.fontWeight),
      searchMid: rect("#search-chats").top + rect("#search-chats").height / 2, faceMid: rect("#chat-identity").top + rect("#chat-identity").height / 2,
      searchBox: rect("#search-chats").width,
    };
  });
  assert.equal(row.topbar, 52);
  assert.equal(row.sidebarTop, row.topbar, "the sidebar's top row is as tall as the title bar");
  assert.equal(row.face, 24);
  assert.equal(row.name, 14);
  assert.ok(row.weight >= 600, "the name is semibold");
  assert.equal(row.searchMid, row.faceMid, "Search and the face sit on one line");
  assert.equal(row.searchBox, 36);
  await shot(page, "header-scale");
}));

test("a working agent shows a spinner and no words; one that needs you keeps its badge", () => fixture(async (page) => {
  const spinner = (name) => agent(page, "d", name).locator(".agent-mark").evaluate((mark) => {
    const ring = getComputedStyle(mark, "::before");
    return { text: mark.textContent, animation: ring.animationName, state: mark.dataset.mark, ring: ring.borderTopColor !== ring.borderBottomColor };
  });
  assert.deepEqual(await spinner("Scout"), { text: "", animation: "agent-spin", state: "working", ring: true });
  const turn = () => agent(page, "d", "Scout").locator(".agent-mark").evaluate((mark) => getComputedStyle(mark, "::before").rotate);
  const first = await turn();
  await page.waitForTimeout(200);
  assert.notEqual(await turn(), first, "the ring turns");
  assert.equal(await agent(page, "b", "Writer").locator(".agent-mark").getAttribute("data-mark"), "asking");
  assert.equal(await agent(page, "b", "Writer").locator(".agent-mark svg").count(), 1, "the badge stays");
  assert.equal(await page.locator("#agents .agent-end").count(), 0, "no status line beside a row");
  assert.equal(await page.locator("#agents").getByText("Needs you").count(), 0);
  assert.equal(await page.locator("#agents").getByText("Working").count(), 0);
  await shot(page, "sidebar-spinner");
}, { agents: agentRows(5, { asking: ["Writer"], working: ["Scout"] }), pins: [["d", "Scout"], ["b", "Writer"]] }));

test("the spinner holds still when the person asks for less motion", () => fixture(async (page) => {
  const animation = await agent(page, "d", "Scout").locator(".agent-mark").evaluate((mark) => getComputedStyle(mark, "::before").animationName);
  assert.equal(animation, "none");
  assert.equal(await agent(page, "d", "Scout").locator(".agent-mark").getAttribute("data-mark"), "working", "still marked working");
}, { agents: agentRows(5, { working: ["Scout"] }), pins: [["d", "Scout"]], reducedMotion: "reduce" }));

test("on a phone the page draws edge to edge, fields do not zoom, and nothing scrolls sideways", () => fixture(async (page) => {
  assert.match(await page.locator('meta[name="viewport"]').getAttribute("content"), /viewport-fit=cover/);
  assert.doesNotMatch(await page.locator('meta[name="viewport"]').getAttribute("content"), /user-scalable|maximum-scale/);
  const state = await page.evaluate(() => ({
    scroll: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    field: parseFloat(getComputedStyle(document.querySelector(".composer textarea")).fontSize),
    chrome: document.querySelector('meta[name="theme-color"]')?.content,
    header: document.querySelector(".topbar").getBoundingClientRect().height,
    composerRows: document.querySelector(".composer textarea").getBoundingClientRect().width,
    bar: document.querySelector(".composer-bar").getBoundingClientRect().width,
  }));
  assert.equal(state.scroll, 0, "no horizontal scroll at 390");
  assert.ok(state.field >= 16, "a field under 16px zooms the page on focus");
  assert.match(state.chrome, /^#|^rgb/, "the browser bar takes the page colour");
  assert.equal(state.header, 52);
  assert.ok(state.composerRows >= state.bar - 2, "the message field has the full row");
  await page.locator("#reveal-sidebar").click();
  await page.waitForTimeout(400);
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth), 0);
  await shot(page, "phone-drawer");
}, { width: 390, coarse: true }));

test("+ makes an agent through the app; with no app it starts a chat", () => fixture(async (page, { calls }) => {
  const plus = page.locator("#new-agent");
  assert.equal(await plus.getAttribute("aria-label"), "New chat");
  await plus.click();
  await page.waitForFunction(() => window.ark.summary().session.id.startsWith("new-"));
  assert.equal(calls.filter((call) => call.method === "new_session").length, 1);
  await page.evaluate(() => window.ark.newAgent({ open: ({ location }) => { window.made = location; } }));
  await page.waitForFunction(() => document.querySelector("#new-agent").getAttribute("aria-label") === "New agent");
  await plus.click();
  await page.waitForFunction(() => window.made);
  assert.equal(await page.evaluate(() => window.made.runtime), "fixture");
  assert.equal(calls.filter((call) => call.method === "new_session").length, 1, "no chat besides");
  await page.evaluate(() => window.ark.newAgent({ open() {} })).then(() => assert.fail("a second handler"), (error) => assert.match(error.message, /duplicate New agent/));
  assert.equal(await page.locator("#destinations, #toggle-sidebar, #new-session").count(), 0, "no rail, no hide button, no New chat row");
}));

test("the foot of the rail holds the app's views, then the person, who opens Settings", () => fixture(async (page) => {
  await page.evaluate(() => {
    window.ark.profile(() => ({ name: "Ada Lovelace" }));
    window.ark.setting({ id: "account", title: "Account", render(el) { el.textContent = "Account section"; } });
    window.ark.view({ id: "board", title: "Board", nav: true, icon: "box", render(el) { el.textContent = "Board view"; } });
  });
  const profile = page.locator("#open-settings");
  await profile.waitFor();
  assert.equal(await profile.locator(".profile-name").textContent(), "Ada Lovelace");
  assert.equal(await profile.locator(".account-avatar").textContent(), "A");
  const board = page.locator('#sidebar-views [data-view="board"]');
  assert.equal(await board.getAttribute("aria-label"), "Board");
  const top = async (selector) => page.locator(selector).evaluate((el) => Math.round(el.getBoundingClientRect().top + el.getBoundingClientRect().height / 2));
  const [above, person] = [await board.boundingBox(), await profile.boundingBox()];
  assert.ok(Math.abs(above.x + above.width / 2 - person.x - person.width / 2) <= 1, "in one column");
  assert.equal(Math.round(person.y - above.y - above.height), 4, "the person is right under the app's views");
  await board.click();
  await page.getByText("Board view").waitFor();
  assert.equal(await board.getAttribute("aria-current"), "page");
  await profile.click();
  await page.getByText("Account section").waitFor();
  assert.equal(await profile.getAttribute("aria-current"), "true");
  assert.equal(await board.getAttribute("aria-current"), null);
  await shot(page, "sidebar-foot");
}));

for (const coarse of [false, true]) test(`the sidebar's round buttons share one size and one icon size (${coarse ? "touch" : "mouse"})`, () => fixture(async (page) => {
  await page.evaluate(() => {
    window.ark.setting({ id: "account", title: "Account", render(el) { el.textContent = "Account section"; } });
    window.ark.view({ id: "board", title: "Board", nav: true, icon: "box", render(el) { el.textContent = "Board view"; } });
  });
  await page.locator('#sidebar-views [data-view="board"]').waitFor();
  const sizes = await page.evaluate(() => ["#search-chats", "#new-agent", "#rail-chats", '#sidebar-views [data-view="board"]'].map((selector) => {
    const button = document.querySelector(selector);
    const box = button.getBoundingClientRect();
    const glyph = button.querySelector(".ico").getBoundingClientRect();
    return { selector, box: `${box.width}x${box.height}`, icon: `${glyph.width}x${glyph.height}` };
  }));
  for (const size of sizes) assert.deepEqual({ box: size.box, icon: size.icon }, { box: sizes[0].box, icon: sizes[0].icon }, size.selector);
  assert.equal(sizes[0].box, coarse ? "44x44" : "36x36");
}, { coarse }));

test("the sidebar edge resizes, remembers, hides past the minimum, and keys move it", () => fixture(async (page) => {
  const width = () => page.locator(".side-panel").evaluate((el) => Math.round(el.getBoundingClientRect().width));
  const grip = page.locator("#sidebar-grip");
  const start = await width();
  const box = await grip.boundingBox();
  const y = box.y + box.height / 2;
  await page.mouse.move(box.x + 3, y);
  await page.mouse.down();
  await page.mouse.move(box.x + 63, y, { steps: 4 });
  await page.mouse.up();
  await page.waitForTimeout(300);
  assert.equal(await width(), start + 60);
  assert.equal(await page.evaluate(() => localStorage.getItem("ark-sidebar-width")), String(start + 60));
  await page.mouse.move(box.x + 63, y);
  await page.mouse.down();
  await page.mouse.move(box.x + 63 + 400, y, { steps: 4 });
  await page.mouse.up();
  await page.waitForTimeout(300);
  assert.equal(await width(), 400, "no wider than the maximum");
  await grip.focus();
  await page.keyboard.press("ArrowLeft");
  await page.waitForTimeout(300);
  assert.equal(await width(), 384);
  const now = await grip.boundingBox();
  await page.mouse.move(now.x + 3, y);
  await page.mouse.down();
  await page.mouse.move(40, y, { steps: 4 });
  await page.mouse.up();
  await page.waitForFunction(() => document.querySelector("#app").dataset.sidebar === "closed");
  assert.equal(await page.evaluate(() => localStorage.getItem("ark-sidebar-width")), "384", "hiding keeps the width");
  await page.locator("#reveal-sidebar").click();
  await page.waitForFunction(() => document.querySelector("#app").dataset.sidebar === "open");
  await page.waitForTimeout(300);
  assert.equal(await width(), 384);
  // No handler of the hiding drag is left: a stray cancel later changes nothing.
  await grip.dispatchEvent("pointercancel");
  await page.mouse.click((await grip.boundingBox()).x + 3, y);
  await page.waitForTimeout(300);
  assert.equal(await page.evaluate(() => document.querySelector("#app").dataset.sidebar), "open");
  assert.equal(await width(), 384);
  await grip.focus();
  await page.keyboard.press("Home");
  await page.waitForTimeout(300);
  assert.equal(await width(), 200, "Home: the narrowest");
  const inside = await page.evaluate(() => {
    const edge = document.querySelector(".sidebar").getBoundingClientRect().right;
    return ["#new-agent", "#search-chats", "#agents .agent-btn"].map((s) => Math.round(document.querySelector(s).getBoundingClientRect().right) <= Math.round(edge));
  });
  assert.deepEqual(inside, [true, true, true], "nothing is cut off at the narrowest width");
  await grip.dblclick();
  await page.waitForTimeout(300);
  assert.equal(await width(), start, "double click: the default width");
}));

test("an app's agent actions sit in an agent tile's menu, not ARK's, and a toast can offer Undo", () => fixture(async (page) => {
  await page.evaluate(() => {
    window.done = [];
    window.ark.action({ id: "delete", label: "Delete", where: "agent", when: ({ agent }) => agent.name !== "Scout", run: ({ agent }, api) => {
      window.done.push(agent);
      api.toast(`Deleted ${agent.title}`, { action: { label: "Undo", run: () => window.done.push("undo") } });
    } });
  });
  await page.locator('#agents .agent-btn[data-key="ark"]').click({ button: "right" });
  assert.equal(await page.getByRole("menuitem", { name: "Delete", exact: true }).count(), 0, "not on ARK");
  await page.keyboard.press("Escape");
  await agent(page, "d", "Scout").click({ button: "right" });
  assert.equal(await page.getByRole("menuitem", { name: "Delete", exact: true }).count(), 0, "when() hides it");
  await page.keyboard.press("Escape");
  await agent(page, "c", "Editor").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Delete", exact: true }).click();
  assert.deepEqual(await page.evaluate(() => window.done[0]), { name: "Editor", project: "c", title: "Editor" });
  const toast = page.locator("#toast");
  assert.match(await toast.innerText(), /Deleted Editor/);
  await toast.getByRole("button", { name: "Undo" }).click();
  assert.deepEqual(await page.evaluate(() => window.done.at(-1)), "undo");
  await page.waitForFunction(() => document.querySelector("#toast").dataset.show === "false");
  assert.equal(await toast.getByRole("button").count(), 0, "Undo runs once and leaves with the toast");
}));

test("screenshots of each sidebar state", { skip: !shots }, async () => {
  const brand = process.env.ARK_UI_BRAND_CSS;
  const both = async (page, name) => {
    if (brand) {
      let css = await readFile(brand, "utf8");
      for (const [match, file] of [...css.matchAll(/url\("(mascot\/[^"]+)"\)/g)]) {
        const bytes = await readFile(resolve(brand, "..", file)).catch(() => null);
        if (bytes) css = css.replaceAll(match, `url("data:image/${file.endsWith(".png") ? "png" : "webp"};base64,${bytes.toString("base64")}")`);
      }
      await page.addStyleTag({ content: css });
    }
    for (const theme of ["light", "dark"]) {
      await page.evaluate((mode) => window.arkTheme.setMode(mode), theme);
      await shot(page, `${name}-${theme}`);
    }
  };
  await fixture(async (page) => { await both(page, "sidebar-ark-only"); }, { agentView: false });
  await fixture(async (page) => {
    await agent(page, "b", "Writer").click();
    await page.getByText(/Chat with Writer/).waitFor();
    await both(page, "sidebar-3-agents");
  }, { agents: agentRows(3, { twin: false, working: ["Writer"] }) });
  const looks = ["blob-purple", "pebble-pink", "arch-blue", "block-green", "pebble-white"];
  const pets = agentRows(5, { twin: false }).map((row, i) => ({ ...row, name: ["Censu CEO", "Online Ecommerce CEO", "Writer", "Editor", "Scout"][i], look: looks[i] }));
  await fixture(async (page) => {
    await page.evaluate(() => window.ark.agentIdentity((name, look) => look || "white"));
    await both(page, "sidebar-pets");
  }, { agents: pets, pins: pets.map((row) => [row.project, row.name]) });
  const thirty = agentRows(29, { asking: ["Scout", "Legal"], working: ["Mia", "Docs", "Sales"] });
  await fixture(async (page) => {
    await both(page, "sidebar-30-agents");
    await page.locator(".agents-scroll").evaluate((el) => { el.scrollTop = el.scrollHeight; });
    await both(page, "sidebar-30-agents-scrolled");
  }, { agents: thirty, pins: [["c", "Editor"]] });
  await fixture(async (page) => {
    await page.locator(".identity-chats-btn").click();
    await page.locator(".recent-menu .recent-row").first().waitFor();
    await both(page, "recent-chats");
  }, { agents: agentRows(4), general: [...Array(10)].map((_, i) => ({ id: i === 0 ? "chat-a" : `chat-${i}`, title: ["First draft", "Garden plan", "Budget for March", "Trip to Lisbon", "Reply to Ana", "Quarterly review", "Fix the invoice", "Notes from Monday", "Hiring plan", "Book list"][i], turns: 1, updated_at: iso(i * 5 * HOUR), project: i % 2 ? "b" : "a", project_name: i % 2 ? "Writing" : "Notes" })) });
  await fixture(async (page) => {
    await page.locator("#input").fill("/history plan");
    await page.locator("#input").press("Enter");
    await page.locator(".palette-item").first().waitFor();
    await both(page, "history-overlay");
  }, { general: [
    { id: "chat-a", title: "First draft", turns: 2, updated_at: iso(2 * HOUR), project: "a", project_name: "Notes" },
    { id: "chat-b", title: "Garden plan", turns: 3, updated_at: iso(HOUR), project: "b", project_name: "Writing" },
    { id: "chat-c", title: "Hiring plan", turns: 3, updated_at: iso(30 * HOUR), project: "c", project_name: "Garden" },
  ] });
  await fixture(async (page) => {
    await page.locator("#reveal-sidebar").click();
    await page.locator('.app[data-drawer="open"]').waitFor();
    await page.waitForTimeout(300);
    await both(page, "narrow-390-drawer");
  }, { width: 390, coarse: true, agents: agentRows(12, { asking: ["Scout"], working: ["Mia"] }) });
});

test("an app with only its agents: no ARK tile, the latest agent opens, groups are tiles, none left offers New agent", () => fixture(async (page, { calls }) => {
  await page.evaluate(() => {
    window.ark.view({ id: "group-chat", title: "Group", groupConversation: true, render(el, params) {
      el.textContent = `Group ${params.id}`;
      return { update(next) { el.textContent = `Group ${next.id}`; } };
    } });
    window.ark.newAgent({ assistant: false, open({ anchor }) { window.madeFrom = anchor?.id || anchor?.className; } });
    window.ark.refreshSidebar();
  });
  await page.waitForFunction(() => !document.querySelector('#agents [data-key="ark"]') && document.querySelector('#agents [data-key="group:g1"]'));
  assert.equal((await keys(page)).some(([, key]) => key === "ark"), false, "no assistant tile");
  // At start the latest agent opens in place of the assistant's chat.
  await page.waitForFunction(() => window.opened.some((o) => o.name === "Mia"));
  assert.equal(await agent(page, "a", "Mia").getAttribute("aria-current"), "true");
  // A group's tile opens the app's group view and becomes the current one.
  await page.locator('#agents .agent-btn[data-key="group:g1"]').click();
  await page.getByText("Group g1").waitFor();
  // A group tile's menu holds the app's `where: "group"` actions.
  await page.evaluate(() => window.ark.action({ id: "g-del", label: "Delete", where: "group", run: ({ group }) => { window.deleted = group; } }));
  await page.locator('#agents .agent-btn[data-key="group:g1"]').click({ button: "right" });
  await page.locator(".popover .menu-item", { hasText: "Delete" }).click();
  await page.waitForFunction(() => window.deleted?.id === "g1" && window.deleted.name === "Launch team");
  assert.equal(await page.locator('#agents .agent-btn[data-key="group:g1"]').getAttribute("aria-current"), "true");
  assert.ok(calls.some((call) => call.method === "groups"));
}, { agents: agentRows(3) }));

test("an app with only its agents and none yet shows one New agent button", () => fixture(async (page) => {
  await page.evaluate(() => {
    window.ark.newAgent({ assistant: false, open({ anchor }) { window.madeFrom = anchor?.className; } });
    window.ark.refreshSidebar();
  });
  const start = page.locator("#no-agents button");
  await start.waitFor();
  assert.equal((await start.innerText()).trim(), "New agent");
  assert.equal(await page.locator("#no-agents .empty").getAttribute("data-pose"), "friendly");
  assert.equal(await page.locator("#no-agents .empty-line").innerText(), "Ready when you are.");
  assert.equal(await page.locator("#no-agents .empty").getAttribute("role"), null, "a first-run state is static: no live region");
  assert.equal(await page.evaluate(() => window.ark.empty), undefined, "the component is not page API");
  await start.click();
  await page.waitForFunction(() => /empty-action/.test(window.madeFrom || ""));
  await page.waitForFunction(() => !document.querySelector('#agents [data-key="ark"]'), null, { timeout: 2000 });
  // Settings (or a chat from Search) opened from the start state replaces it.
  await page.evaluate(() => window.ark.openSettings());
  await page.locator("#stage").waitFor({ state: "visible" });
  await page.locator("#no-agents").waitFor({ state: "hidden" });
}, { agents: [] }));

const lastAgent = agentRows(1, { twin: false });
test("when the last agent goes, its chat gives way to the New agent start", () => fixture(async (page) => {
  await page.evaluate(() => {
    window.ark.newAgent({ assistant: false, open() {} });
    window.ark.refreshSidebar();
  });
  await page.waitForFunction(() => window.opened.some((o) => o.name === "Mia"));
  await page.locator("#stage").waitFor({ state: "visible" });
  lastAgent.length = 0;
  await page.evaluate(() => window.ark.refreshSidebar());
  await page.locator("#no-agents button").waitFor({ state: "visible" });
  await page.locator("#stage").waitFor({ state: "hidden" });
}, { agents: lastAgent }));

// A placed or mirrored agent (ADR 0114, 0139) has its chat on another computer: its view opens
// there, once the window has moved to that chat. It opened on this runtime's project before
// ("No such agent").
test("an agent whose chat is on another computer opens there", () => fixture(async (page) => {
  await page.locator('#agents .agent-btn[data-name="scout"]').first().click();
  await page.waitForFunction(() => window.openedAt);
  assert.deepEqual(await page.evaluate(() => window.openedAt), { runtime: "laptop", project: "remote-p", session: "held-1" });
  assert.equal(await page.evaluate(() => window.opened.at(-1).name), "Scout");
}, {
  agents: [...agentRows(3), { project: "a", project_name: "Folder A", name: "Scout", title: "", role: "", state: "idle", asking: false, running: [], updated_ms: now, preview: "", program: false, place: "laptop", online: true, session: "held-1" }],
  held: { "held-1": { runtime: "laptop", project: "remote-p" } },
}));

// A folder mirrored from ARK Cloud also holds this computer's own agents. With such an agent's
// chat on screen, its Terminal opens here and names the agent, whatever the window's chat
// underneath; with ARK's own chat it still opens where that chat runs.
test("the Terminal of an agent of this computer opens here, also over a chat that runs elsewhere", () => fixture(async (page, { emit, control, summary }) => {
  summary.place = { name: "ARK Cloud", state: "ok" };
  await emit({ kind: "summary", summary: structuredClone(summary) });
  await agent(page, "a", "Mia").click();
  await page.waitForFunction(() => window.opened.some((o) => o.name === "Mia"));
  await page.evaluate(() => window.ark.openPanel("terminal"));
  await page.waitForFunction(() => document.querySelector(".wb-terminal"));
  for (let i = 0; i < 100 && !control.terminals?.length; i++) await page.waitForTimeout(20);
  assert.deepEqual(control.terminals.map(({ place, agent }) => ({ place, agent })), [{ place: "", agent: "Mia" }]);
  assert.match(await page.locator(".pane-tab[aria-selected='true']").getAttribute("title"), /^Terminal · Notes$/);

  await page.evaluate(() => window.ark.closePanel("terminal"));
  await page.locator('#agents .agent-btn[data-key="ark"]').click();
  await page.locator("#stage").waitFor({ state: "hidden" });
  await page.evaluate(() => window.ark.openPanel("terminal"));
  for (let i = 0; i < 100 && control.terminals.length < 2; i++) await page.waitForTimeout(20);
  assert.deepEqual(control.terminals.slice(1).map(({ place, agent }) => ({ place, agent })), [{ place: "ARK Cloud", agent: undefined }]);
}));

// Two agents of this computer in one folder each get their own Terminal, not the first one's.
test("each agent of this computer in a folder opens its own Terminal", () => fixture(async (page, { emit, control, summary }) => {
  summary.place = { name: "ARK Cloud", state: "ok" };
  await emit({ kind: "summary", summary: structuredClone(summary) });
  for (const name of ["Mia", "Scout"]) {
    await page.evaluate((name) => window.ark.openAgentChat(name, { project: "a" }), name);
    await page.waitForFunction((name) => window.opened.at(-1)?.name === name, name);
    await page.evaluate(() => window.ark.openPanel("terminal"));
    for (let i = 0; i < 100 && (control.terminals?.length || 0) < (name === "Mia" ? 1 : 2); i++) await page.waitForTimeout(20);
  }
  assert.deepEqual(control.terminals.map(({ place, agent }) => ({ place, agent })), [{ place: "", agent: "Mia" }, { place: "", agent: "Scout" }]);
  assert.equal(await page.locator(".wb-terminal").count(), 2, "one Terminal per agent");
}, {
  agents: [
    ...agentRows(4),
    { project: "a", project_name: "Folder A", name: "Scout", title: "", role: "", state: "idle", asking: false, running: [], updated_ms: now - HOUR, preview: "", program: false },
  ],
}));

test("words a team computer gave are text only and short: no markup, no control characters, capped (ADR 0147)", () => fixture(async (page) => {
  const evil = '<img src=x onerror="window.pwned=1">' + "x".repeat(200);
  const row = page.locator('#agents .agent-item[data-kind="row"]').filter({ hasText: "<img" });
  await row.waitFor();
  assert.equal(await page.locator("#agents img").count(), 0, "markup from the team is text");
  assert.equal(await page.evaluate(() => window.pwned), undefined);
  const name = await row.locator(".agent-name").textContent();
  const sub = await row.locator(".agent-sub").textContent();
  assert.ok([...name].length <= 60 && name.endsWith("…"), name);
  assert.ok([...sub].length <= 120 && sub.endsWith("…"), sub);
  assert.ok(!/[\u0000-\u001f‮]/.test(name + sub));
  // Its own agents keep their full words.
  const subs = await page.locator('#agents .agent-item[data-kind="row"] .agent-sub').allTextContents();
  assert.ok(subs.some((t) => t.startsWith("Latest with ") && !t.endsWith("…")), subs.join("|"));
}, {
  agents: [...agentRows(3), { project: "a", project_name: "Folder A", name: evilName(), title: "", role: "", state: "idle", asking: false, running: [], updated_ms: now - 100 * HOUR, preview: `line\nbreak‮${"y".repeat(300)}`, program: false, place: "ARK Cloud", online: true, mirror: true, session: "held-2" }],
  held: { "held-2": { runtime: "cloud", project: "cloud-p" } },
}));

function evilName() {
  return '<img src=x onerror="window.pwned=1">' + "x".repeat(200);
}

// The owner on Desktop 0.30.6: an agent moved to a MacBook that did not answer opened, then the
// agent they came from said "Could not open": its chats were asked of the MacBook.
test("back from an agent on another computer, an agent here opens in its folder", () => fixture(async (page) => {
  await page.locator('#agents .agent-btn[data-name="scout"]').first().click();
  await page.waitForFunction(() => window.openedAt?.runtime === "laptop");
  await page.locator('#agents .agent-btn[data-name="writer"]').first().click();
  await page.waitForFunction(() => window.opened.at(-1)?.name === "Writer");
  assert.deepEqual(await page.evaluate(() => window.ark.summary().location.runtime), "fixture");
  assert.equal(await page.evaluate(() => window.ark.summary().project.id), "b");
  assert.equal(await page.locator(".toast", { hasText: "Could not open" }).count(), 0);
}, {
  agents: [...agentRows(3), { project: "a", project_name: "Folder A", name: "Scout", title: "", role: "", state: "idle", asking: false, running: [], updated_ms: now, preview: "", program: false, place: "laptop", online: false, session: "held-1" }],
  held: { "held-1": { runtime: "laptop", project: "remote-p", away: true, slow: 1500 } },
}));

// A computer that does not answer keeps the open waiting: the agent shows at once, saying so,
// and a click on another agent meanwhile is the one that stays.
test("an agent on a computer that does not answer shows at once, and a later click wins", () => fixture(async (page) => {
  await page.locator('#agents .agent-btn[data-name="scout"]').first().click();
  // Before the call returns (1.5 s): the agent shows, on its computer, with no toast.
  await page.waitForFunction(() => window.opened.at(-1)?.name === "Scout", null, { timeout: 1000 });
  assert.equal(await page.evaluate(() => window.openedAt?.runtime), "laptop");
  assert.deepEqual(await page.locator(".toast", { hasText: /\S/ }).allTextContents(), []);
  await page.locator('#agents .agent-btn[data-name="writer"]').first().click();
  await page.waitForTimeout(2200);
  assert.equal(await page.evaluate(() => window.opened.at(-1)?.name), "Writer");
  assert.equal(await page.evaluate(() => window.ark.summary().location.runtime), "fixture");
  assert.deepEqual(await page.locator(".toast", { hasText: /\S/ }).allTextContents(), [], "a superseded open says nothing");
}, {
  agents: [...agentRows(3), { project: "a", project_name: "Folder A", name: "Scout", title: "", role: "", state: "idle", asking: false, running: [], updated_ms: now, preview: "", program: false, place: "laptop", online: false, session: "held-1" }],
  held: { "held-1": { runtime: "laptop", project: "remote-p", away: true, slow: 1500 } },
}));

// Schedules (one list of every schedule, ../board/evidence/agent-suite-20261215).
// The `view` the runtime sends for a schedule (`state_view::schedule`) and a task (`state_view::task`).
const flags = { needs_you: false, ended: false, working: false };
const SCHEDULE_VIEWS = {
  scheduled: { word: "scheduled", tone: "normal", ...flags },
  running: { word: "running now", tone: "accent", ...flags, working: true },
  asking: { word: "waits for you", tone: "warning", ...flags, needs_you: true },
  paused: { word: "paused", tone: "muted", ...flags },
};
const TASK_RUNNING = { word: "Working", tone: "accent", ...flags, working: true };
const viewOf = (state) => SCHEDULE_VIEWS[state];
const sched = (id, agent, objective, extra = {}) => ({ id, agent, objective, says: "every day at 09:00", when: { at: "09:00", days: [], tz: "UTC" }, next_ms: now + HOUR, next: "Mon 09:00", paused: false, state: "scheduled", status: "next Mon 09:00", chat: `default-${agent}`, view: viewOf(extra.state || "scheduled"), ...extra });
const twoFolders = () => ({
  a: [sched("s-1", "Mia", "Sum up the week", { next_ms: now + 5 * HOUR, status: "next Fri 09:00" }), sched("s-2", "Mia", "Weekly invoices", { paused: true, state: "paused", status: "paused", next_ms: null })],
  b: [sched("s-3", "Writer", "Check the site is up", { says: "every 30 minutes", when: { every_minutes: 30 }, next_ms: now + HOUR / 2, status: "next 14:30" }), sched("s-4", "Writer", "Draft the newsletter", { state: "running", status: "running now" })],
});
const openSchedules = async (page) => {
  if (await page.evaluate(() => document.querySelector(".app")?.dataset.compact === "true")) await page.locator("#reveal-sidebar").click();
  await page.locator('#rail [data-view="plan"]').click();
  await page.locator(".schedules .sched-head").waitFor();
};
const newSchedule = async (page) => {
  await page.locator(".sched-list .sched-row, .sched-list > .empty, .sched-list .sched-down").first().waitFor();
  await page.locator(".sched-head .btn.primary:visible, .sched-list > .empty .empty-action").first().click();
};
const choose = async (page, chip, name) => {
  await page.locator(`.task-panel .task-${chip}`).click();
  await page.locator(".popover.open [role=menuitemradio]", { hasText: name }).first().click();
};
const pickWho = (page, name) => choose(page, "who", name);
/// The when of the panel, its popover open.
const openWhen = async (page) => {
  await page.locator(".task-panel .task-when").click();
  const when = page.getByRole("dialog", { name: "When" });
  await when.waitFor();
  return when;
};
const closeWhen = async (page) => {
  await page.keyboard.press("Escape");
  await page.getByRole("dialog", { name: "When" }).waitFor({ state: "detached" });
};
/// An item of the panel's "…" menu, beside Close.
const more = async (page, name) => {
  await page.getByRole("button", { name: "More actions" }).click();
  await page.getByRole("menuitem", { name }).click();
};
const titleBox = (page) => page.getByRole("textbox", { name: "Task", exact: true });
const aboutBox = (page) => page.getByRole("textbox", { name: "Description", exact: true });
const panel = (page) => page.locator(".task-panel");
/// What the page asked of a folder's board, once it has.
const boardCall = async (page, control, test) => {
  for (let i = 0; i < 100 && !(control.boardCalls || []).some(test); i++) await page.waitForTimeout(20);
  return (control.boardCalls || []).find(test);
};
const rowTexts = (page) => page.locator(".sched-row .sched-what").allTextContents();

test("Schedules lists every folder's schedules, running first, then soonest, paused last, in plain words", () => fixture(async (page) => {
  await openSchedules(page);
  await page.waitForFunction(() => document.querySelectorAll(".sched-row").length === 4);
  assert.deepEqual(await rowTexts(page), ["Draft the newsletter", "Check the site is up", "Sum up the week", "Weekly invoices"]);
  assert.match(await page.locator(".sched-row").nth(1).locator(".sched-when").textContent(), /every 30 minutes · next 14:30/);
  assert.equal(await page.locator(".sched-row.dim .sched-what").textContent(), "Weekly invoices");
  const text = await page.locator(".schedules").innerText();
  assert.doesNotMatch(text, /\b(tool|session|MCP|cron|harness|worker)\b/i);
  await shot(page, "schedules-list-light");
}, { scheds: twoFolders() }));

test("Schedules order by the state the runtime sent, not by a state name the page knows", () => fixture(async (page) => {
  await openSchedules(page);
  await page.waitForFunction(() => document.querySelectorAll(".sched-row").length === 4);
  assert.equal((await rowTexts(page))[0], "Check the site is up");
}, { scheds: (() => { const rows = twoFolders(); rows.b[0].view = { ...rows.b[0].view, working: true }; rows.b[1].view = { ...rows.b[1].view, working: false }; return rows; })() }));

test("a row opens in place: change the words, pause, run now; Esc closes and keeps focus", () => fixture(async (page, { control }) => {
  await openSchedules(page);
  await page.locator(".sched-row", { hasText: "Sum up the week" }).click();
  const words = page.locator(".task-panel textarea");
  await page.waitForFunction(() => document.activeElement?.matches(".task-panel textarea"), null, { timeout: 1000 });
  let when = await openWhen(page);
  assert.equal(await when.locator(".seg[aria-pressed=true]").textContent(), "Every day");
  await closeWhen(page);
  assert.equal(control.scheduleCalls.filter((c) => c.kind === "schedule_set").length, 0, "looking changes nothing");
  await shot(page, "schedules-open-light");
  await words.fill("Sum up the month");
  await page.keyboard.press("Meta+Enter");
  await page.locator(".sched-row", { hasText: "Sum up the month" }).waitFor();
  const set = control.scheduleCalls.find((c) => c.kind === "schedule_set");
  assert.deepEqual(set, { folder: "a", kind: "schedule_set", input: { schedule: "s-1", objective: "Sum up the month" } }, "words alone keep the kept time and its zone");
  // A new time is written in the schedule's own zone, not this browser's.
  when = await openWhen(page);
  await when.locator("input[type=time]").fill("10:30");
  await closeWhen(page);
  for (let i = 0; i < 100 && control.scheduleCalls.filter((c) => c.kind === "schedule_set").length < 2; i++) await page.waitForTimeout(20);
  const retimed = control.scheduleCalls.filter((c) => c.kind === "schedule_set").at(-1);
  assert.deepEqual(retimed.input.when, { at: "10:30", days: [], tz: "UTC" });
  await more(page, "Pause");
  await page.waitForFunction(() => [...document.querySelectorAll(".sched-row.dim .sched-what")].some((el) => el.textContent === "Sum up the month"));
  await page.locator(".sched-row", { hasText: "Check the site" }).click();
  await more(page, "Run now");
  await page.waitForFunction(() => [...document.querySelectorAll(".sched-row")].some((el) => /Check the site.*running now/s.test(el.textContent)));
  await page.locator(".sched-row", { hasText: "Draft the newsletter" }).click();
  await page.waitForFunction(() => document.activeElement?.matches(".task-panel textarea"));
  await page.keyboard.press("Escape");
  assert.equal(await panel(page).count(), 0);
  assert.equal(await page.evaluate(() => document.activeElement?.textContent?.includes("Draft the newsletter")), true);
}, { scheds: twoFolders() }));

test("Schedules: a change of words sends only the words, and the form has no time limit", () => fixture(async (page, { control }) => {
  await openSchedules(page);
  await page.locator(".sched-row", { hasText: "Sum up the week" }).click();
  assert.equal(await page.getByLabel("Time limit").count(), 0);
  await page.locator(".task-panel textarea").fill("Sum up the month");
  await page.keyboard.press("Meta+Enter");
  await page.locator(".sched-row", { hasText: "Sum up the month" }).waitFor();
  assert.deepEqual(control.scheduleCalls.find((c) => c.kind === "schedule_set").input, { schedule: "s-1", objective: "Sum up the month" });
}, { scheds: twoFolders() }));

test("Schedules: the run line says in words how the last run ended, only when it did not complete", () => fixture(async (page) => {
  await openSchedules(page);
  await page.waitForFunction(() => document.querySelectorAll(".sched-row").length === 4);
  const line = (what) => page.locator(".sched-row", { hasText: what }).locator(".sched-when").textContent();
  assert.match(await line("Sum up the week"), /next Fri 09:00 · Stopped at its limit$/);
  assert.match(await line("Check the site"), /next 14:30 · Missing report\.md$/);
  assert.doesNotMatch(await line("Weekly invoices"), /Stopped|Missing/, "a run that completed adds nothing");
  assert.match(await line("Fetch the report"), /did not finish Mon 09:00 · Missing report\.md$/, "a failed schedule says why its last run did not finish");
  await shot(page, "schedules-run-line-light");
}, { scheds: {
  a: [sched("s-1", "Mia", "Sum up the week", { next_ms: now + 5 * HOUR, status: "next Fri 09:00", last_run: { end: "budget", says: "Stopped at its limit", tokens: 10, used_model: "m", missing: [] } }), sched("s-2", "Mia", "Weekly invoices", { last_run: { end: "completed", says: null, tokens: 10, used_model: "m", missing: [] } })],
  b: [sched("s-3", "Writer", "Check the site is up", { says: "every 30 minutes", when: { every_minutes: 30 }, next_ms: now + HOUR / 2, status: "next 14:30", last_run: { end: "incomplete", says: "Missing report.md", tokens: 10, used_model: "m", missing: ["report.md"] } }),
    sched("s-5", "Writer", "Fetch the report", { next_ms: null, state: "failed", status: "did not finish Mon 09:00", last_run: { end: "incomplete", says: "Missing report.md", tokens: 10, used_model: "m", missing: ["report.md"] } })],
} }));

test("New: pick an agent, say what, Every on weekdays; Save once even when pressed twice; a refusal stays under Save", () => fixture(async (page, { control }) => {
  await openSchedules(page);
  await newSchedule(page);
  const save = page.locator(".task-panel .btn.primary");
  assert.equal(await save.isDisabled(), true, "no words yet");
  await pickWho(page, "Writer");
  const when = await openWhen(page);
  await when.getByRole("button", { name: "Every day" }).click();
  for (const day of ["sat", "sun"]) await page.locator(`.sched-day[title=${day}]`).click();
  await closeWhen(page);
  await titleBox(page).fill("Post the weekly update");
  await shot(page, "schedules-new-light");
  control.refuseSave = "this folder keeps at most 50 schedules; delete one first";
  await save.click();
  await page.locator(".sched-why", { hasText: "at most 50" }).waitFor();
  assert.equal(await titleBox(page).inputValue(), "Post the weekly update");
  control.refuseSave = null;
  let release; control.holdSave = new Promise((done) => { release = done; });
  await save.click();
  assert.equal(await save.isDisabled(), true, "held while it saves");
  await save.click({ force: true });
  release();
  await page.locator(".sched-row", { hasText: "Post the weekly update" }).waitFor();
  const made = control.scheduleCalls.filter((c) => c.kind === "schedule_set" && !c.input.schedule);
  assert.equal(made.length, 2, "the refused one and one more");
  assert.deepEqual(made[1].input.when.days, ["mon", "tue", "wed", "thu", "fri"]);
  assert.equal(made[1].folder, "b");
  assert.equal(made[1].input.agent, "Writer");
}, { scheds: {} }));

test("Delete hides the row with Undo; Undo brings it back; after the toast it is gone; a reload inside it still deletes", () => fixture(async (page, { control }) => {
  await openSchedules(page);
  await page.locator(".sched-row", { hasText: "Sum up the week" }).click();
  await more(page, "Delete");
  await page.waitForFunction(() => ![...document.querySelectorAll(".sched-row")].some((el) => el.textContent.includes("Sum up the week")));
  await page.locator("#toast button", { hasText: "Undo" }).click();
  await page.locator(".sched-row", { hasText: "Sum up the week" }).waitFor();
  assert.deepEqual(control.scheduleCalls.filter((c) => c.input.schedule === "s-1").map((c) => c.kind), ["schedule_pause", "schedule_resume"]);
  await page.locator(".sched-row", { hasText: "Sum up the week" }).focus();
  await page.keyboard.press("Delete");
  await page.waitForTimeout(6400);
  assert.equal(control.scheduleCalls.filter((c) => c.input.schedule === "s-1").at(-1).kind, "unschedule");
  // A window that closed inside the Undo time left its delete listed: the next window sends it.
  await page.evaluate(() => localStorage.setItem("ark.schedules.deleting", JSON.stringify([{ runtime: "fixture", project: "b", id: "s-3" }])));
  const next = await page.context().newPage();
  await next.goto(page.url());
  const deadline = Date.now() + 3000;
  while (Date.now() < deadline && !control.scheduleCalls.some((c) => c.kind === "unschedule" && c.input.schedule === "s-3")) await page.waitForTimeout(100);
  assert.ok(control.scheduleCalls.some((c) => c.kind === "unschedule" && c.input.schedule === "s-3"), "the delete reached the host");
  await next.waitForFunction(() => localStorage.getItem("ark.schedules.deleting") === "[]");
  await next.close();
}, { scheds: twoFolders() }));

test("a picked project shows only its schedules; All shows every one again", () => fixture(async (page) => {
  await openSchedules(page);
  await page.waitForFunction(() => document.querySelectorAll(".sched-row").length === 4);
  const pick = async (name) => {
    await page.locator("#agents-scope").click();
    await page.locator(".context-menu").getByRole("menuitem", { name }).click();
  };
  await pick("Folder B");
  await page.waitForFunction(() => document.querySelectorAll(".sched-row").length === 2);
  assert.deepEqual(await rowTexts(page), ["Draft the newsletter", "Check the site is up"]);
  await pick("All");
  await page.waitForFunction(() => document.querySelectorAll(".sched-row").length === 4);
  await pick("Folder A");
  await page.waitForFunction(() => document.querySelectorAll(".sched-row").length === 2);
  assert.deepEqual(await rowTexts(page), ["Sum up the week", "Weekly invoices"]);
  const box = await page.locator("#agents-scope").boundingBox();
  assert.ok(box.width < 140, `the project line fits its name (${box.width} px)`);
}, { scheds: twoFolders() }));

test("agents of one project in their own folders: a picked folder shows only its agents' schedules", () => fixture(async (page) => {
  await openSchedules(page);
  await page.waitForFunction(() => document.querySelectorAll(".sched-row").length === 3);
  await page.locator("#agents-scope").click();
  await page.locator(".context-menu").getByRole("menuitem", { name: "qendaweb" }).click();
  await page.waitForFunction(() => document.querySelectorAll(".sched-row").length === 2);
  assert.deepEqual((await rowTexts(page)).sort(), ["Plan the launch", "Review the booking page"]);
  assert.equal(await page.locator(".sched-row.dim").count(), 0, "no row reads as a deleted agent's");
}, { agents: ownFolders(), scheds: { p: [sched("s-1", "Engineer", "Review the booking page"), sched("s-2", "Ceo", "Plan the launch"), sched("s-3", "Fre", "Count the orders")] } }));

test("a task with a helper of its own is not a deleted agent's: it reads as scheduled and can run now", () => fixture(async (page) => {
  await openSchedules(page);
  const row = page.locator(".sched-row", { hasText: "Count the orders" });
  await row.waitFor();
  assert.doesNotMatch(await row.innerText(), /deleted/);
  assert.equal(await page.locator(".sched-row.dim").count(), 0);
  await row.click();
  await page.getByRole("button", { name: "More" }).click();
  assert.equal(await page.getByRole("menuitem", { name: "Run now" }).isDisabled(), false);
}, { scheds: { a: [sched("s-1", "count-the-orders", "Count the orders", { own_agent: true })] } }));

test("a folder of this computer that keeps failing is named after a few quiet tries, never shown as no schedules", () => fixture(async (page, { control }) => {
  control.silent = "b";
  await openSchedules(page);
  const down = page.locator(".sched-down");
  await page.locator(".sched-row").first().waitFor();
  assert.equal(await down.count(), 0, "the first failure says nothing");
  await down.waitFor();
  assert.equal(await down.textContent(), "Folder B could not be read.Try again");
  assert.deepEqual(await rowTexts(page), ["Sum up the week", "Weekly invoices"]);
  control.silent = null;
  await down.getByRole("button", { name: "Try again" }).click();
  await page.waitForFunction(() => document.querySelectorAll(".sched-row").length === 4);
  assert.equal(await page.locator(".sched-down").count(), 0);
}, { scheds: twoFolders() }));

test("a delete left for a folder that is gone is dropped, not sent forever", () => fixture(async (page, { control }) => {
  await page.evaluate(() => localStorage.setItem("ark.schedules.deleting", JSON.stringify([{ runtime: "fixture", project: "gone", id: "s-9" }])));
  await openSchedules(page);
  await page.waitForFunction(() => document.querySelectorAll(".sched-row").length === 4);
  await page.waitForFunction(() => JSON.parse(localStorage.getItem("ark.schedules.deleting") || "[]").length === 0);
  assert.equal(control.scheduleCalls.some((c) => c.folder === "gone"), false);
}, { scheds: twoFolders() }));

// An agent on another computer keeps its schedules there. The view reads them through this computer, lists
// them with the others, and changes them there as it does the ones here (ADR 0170).
test("Schedules lists an agent's schedules on another computer, and changes, pauses and deletes them there", () => fixture(async (page, { control }) => {
  await openSchedules(page);
  await page.waitForFunction(() => document.querySelectorAll(".sched-row").length === 2);
  assert.deepEqual((await rowTexts(page)).sort(), ["Check the far build", "Sum up the week"]);
  assert.deepEqual(control.placedScheduleCalls, [{ project: "a", place: "laptop", op: "list" }], "asked once, through this computer");
  await page.locator(".sched-row", { hasText: "Check the far build" }).click();
  const form = panel(page);
  await form.waitFor();
  await form.locator("textarea").fill("Check the far build and say why");
  await page.keyboard.press("Meta+Enter");
  await page.locator(".sched-row", { hasText: "Check the far build and say why" }).waitFor();
  assert.ok(control.placedScheduleCalls.some((c) => c.op === "set" && c.place === "laptop" && c.project === "a"));
  await more(page, "Pause");
  await page.locator(".sched-row.dim", { hasText: "Check the far build" }).waitFor();
  assert.ok(control.scheduleCalls.some((c) => c.folder === "laptop/a" && c.kind === "schedule_pause" && c.input.schedule === "s-9"));
  assert.ok(control.placedScheduleCalls.some((c) => c.op === "pause" && c.place === "laptop" && c.project === "a"));
  await page.locator(".sched-row", { hasText: "Check the far build" }).click();
  await more(page, "Delete");
  assert.deepEqual(await page.evaluate(() => JSON.parse(localStorage.getItem("ark.schedules.deleting"))), [{ runtime: "fixture", project: "a", id: "s-9", place: "laptop" }], "a delete left for later knows its computer");
}, {
  scheds: { a: [sched("s-1", "Mia", "Sum up the week")], b: [], c: [], "laptop/a": [sched("s-9", "Scout", "Check the far build", { place: "laptop" })] },
  agents: [...agentRows(3), farScout()], held: farHeld,
}));

test("New offers the agents of every computer that answers", () => fixture(async (page) => {
  await openSchedules(page);
  await page.locator(".sched-row").first().waitFor();
  await page.locator(".sched-head .btn.primary").click();
  await page.locator(".task-who").click();
  await page.locator(".popover.open").waitFor();
  const names = await page.locator(".popover.open [role=menuitemradio]").allTextContents();
  assert.ok(names.length >= 2, `${names}`);
  assert.ok(names.some((n) => /Scout/.test(n)), `${names}`);
}, { scheds: { a: [sched("s-1", "Mia", "Sum up the week")], b: [], c: [], "laptop/a": [sched("s-9", "Scout", "Check the far build", { place: "laptop" })] }, agents: [...agentRows(3), farScout()], held: farHeld }));

test("a far computer that cannot be read is never an error: what it last said stays, and it is asked again", () => fixture(async (page, { control }) => {
  await openSchedules(page);
  await page.waitForFunction(() => document.querySelectorAll(".sched-row").length === 2);
  control.failPlaced = "laptop did not answer in time";
  await page.evaluate(() => document.dispatchEvent(new Event("ark:scope")));
  await page.locator(".sched-row.dim", { hasText: "Check the far build" }).waitFor();
  assert.doesNotMatch(await page.locator(".schedules").innerText(), /did not answer|Try again|could not/);
  assert.match(await page.locator(".sched-row.dim .sched-when").innerText(), /laptop$/);
  await page.locator(".sched-row.dim").click();
  assert.deepEqual(await page.locator(".pane-acts button").evaluateAll((all) => all.map((b) => b.getAttribute("aria-label"))), ["Open chat"], "nothing its computer cannot do now");
  assert.equal(await page.locator(".task-panel textarea").evaluate((e) => e.readOnly), true);
  await page.locator("#close-pane").click();
  control.failPlaced = null;
  await page.waitForFunction(() => !document.querySelector(".sched-row.dim"), null, { timeout: 8000 });
}, {
  scheds: { a: [sched("s-1", "Mia", "Sum up the week")], b: [], c: [], "laptop/a": [sched("s-9", "Scout", "Check the far build", { place: "laptop" })] },
  agents: [...agentRows(3), farScout()], held: farHeld,
}));

test("an away computer never read leaves this computer's schedules alone and says nothing is scheduled here", () => fixture(async (page) => {
  await openSchedules(page);
  await page.locator(".sched-list > .empty").waitFor();
  assert.equal(await page.locator(".sched-list .empty-line").textContent(), "Nothing planned on this computer");
  assert.doesNotMatch(await page.locator(".schedules").innerText(), /laptop|did not answer|Try again/);
}, { scheds: { a: [], b: [], c: [] }, agents: [...agentRows(3), farScout({ online: false })], held: farHeld }));

// The person never has to know where an agent runs to give it work (ADR 0170).
test("a task is made for, given to and taken back from an agent on another computer", () => fixture(async (page, { control }) => {
  await openSchedules(page);
  const calls = () => control.boardCalls || [];
  await page.locator(".empty-action").click();
  await titleBox(page).fill("Fix the build");
  await aboutBox(page).fill("The release job fails at signing.");
  await pickWho(page, "Scout");
  await page.locator(".task-form").getByRole("button", { name: "Start" }).click();
  await page.locator(".task-open", { hasText: "Fix the build" }).waitFor();
  // The page shows a change before the computer has it.
  const saved = async (done) => { for (let i = 0; i < 100 && !done(); i++) await page.waitForTimeout(20); };
  await saved(() => control.boards["laptop/a"].items[0]?.state === "doing");
  assert.deepEqual(control.boards["laptop/a"].items.map((w) => [w.title, w.note, w.owner, w.state]), [["Fix the build", "The release job fails at signing.", "Scout", "doing"]]);
  assert.equal((control.boards.a?.items || []).length, 0, "nothing is left here");

  await page.locator(".task-open", { hasText: "Fix the build" }).click();
  await titleBox(page).fill("Fix the build today");
  await titleBox(page).press("Meta+Enter");
  await saved(() => control.boards["laptop/a"].items[0]?.title === "Fix the build today");
  // To the person: it moves to their project, with its description, and stays open.
  await pickWho(page, "Me");
  await page.waitForFunction(() => document.activeElement?.matches(".task-who"));
  assert.equal(await aboutBox(page).inputValue(), "The release job fails at signing.");
  await page.locator(".task-open", { hasText: "Fix the build today" }).waitFor();
  await saved(() => control.boards.a?.items?.length && !control.boards["laptop/a"].items.length);
  assert.deepEqual(control.boards.a.items.map((w) => [w.title, w.note, w.owner]), [["Fix the build today", "The release job fails at signing.", "user"]], "the person's own task is in their project");
  assert.deepEqual(control.boards["laptop/a"].items, []);
  assert.equal(await page.locator(".task-open", { hasText: "Fix the build" }).count(), 1);
  assert.ok(calls().length > 0);
}, {
  scheds: { a: [], b: [], c: [], "laptop/a": [] }, agents: [...agentRows(3), farScout()], held: farHeld,
}));

test("a note of another computer is written, foldered and deleted like any other", () => fixture(async (page, { control }) => {
  control.boards = { "laptop/a": { boards: [{ id: "far-1", goal: "Far plan", body: "", created_ms: now }], items: [], tasks: {} } };
  await page.evaluate(() => window.ark.openView("notes"));
  await page.locator(".note-item", { hasText: "Far plan" }).click();
  await page.locator(".note-title").fill("Far plan two");
  await page.locator(".note-title").press("Enter");
  await page.waitForFunction(() => document.querySelector(".note-item")?.textContent.includes("Far plan two"));
  // The page shows the name before the computer has it.
  for (let i = 0; i < 40 && control.boards["laptop/a"].boards[0].goal !== "Far plan two"; i++) await page.waitForTimeout(50);
  assert.equal(control.boards["laptop/a"].boards[0].goal, "Far plan two");
  assert.equal(control.boardCalls.every((c) => c.project === "laptop/a"), true, JSON.stringify(control.boardCalls));
  assert.equal(await page.locator(".note-crumb").isEnabled(), true);
  assert.equal(await page.getByRole("button", { name: "Note options" }).count(), 1);
}, {
  scheds: { a: [], b: [], c: [] }, agents: [...agentRows(3), farScout({ mirror: true })], held: farHeld,
}));

// The task's panel: the whole title, the description, chips, and each change saved at once.
const BRIEF = "Read the ticket of 28 December and say why it stopped, with the file and the line.";
const ended = { state: "done", view: { ended: true } };
const boardOf = (items, extra = {}) => ({ a: { boards: [{ id: "list", goal: "Tasks", created_ms: 1, body: "" }], items: items.map((w) => ({ board: "list", tasks: [], state: "todo", created_ms: 1, ...w })), tasks: {}, ...extra } });
const openTask = async (page, title) => {
  await page.locator(".task-open", { hasText: title }).click();
  await panel(page).waitFor();
};

test("a stopped task shows its whole words, one calm line and Continue, which goes on", () => fixture(async (page, { control }) => {
  control.boards = boardOf([{ id: "w-1", title: BRIEF.slice(0, 79), note: BRIEF, owner: "Mia", state: "doing", tasks: ["t-1"], blocked: "It stopped here before it was done." }], { tasks: { "t-1": ended } });
  await openSchedules(page);
  await openTask(page, "Read the ticket");
  assert.equal(await titleBox(page).inputValue(), BRIEF.slice(0, 79));
  assert.equal(await aboutBox(page).inputValue(), BRIEF);
  assert.equal(await panel(page).locator(".task-need p").textContent(), "It stopped here before it was done.");
  assert.equal(await panel(page).locator(".segs, .identity-face").count(), 0);
  assert.equal(await page.getByRole("button", { name: "State: To do" }).count(), 1);
  assert.equal(await page.getByRole("button", { name: "Who: Mia" }).count(), 1);
  assert.equal(await page.getByRole("button", { name: "When: Any time" }).innerText(), "");
  await panel(page).getByRole("button", { name: "Continue" }).click();
  assert.ok(await boardCall(page, control, (c) => c.op === "give" && c.input.item === "w-1" && c.input.agent === "Mia"));
  await page.getByRole("button", { name: "State: Working" }).waitFor();
  assert.equal(await panel(page).locator(".task-need").isVisible(), false);
}, { scheds: {} }));

test("state, who, when, title and description each save at once, by keyboard too, and are kept after a reload", () => fixture(async (page, { control }) => {
  control.boards = boardOf([{ id: "w-1", title: "Plan the offsite", owner: "user" }]);
  await openSchedules(page);
  await openTask(page, "Plan the offsite");
  assert.equal(await panel(page).locator(".btn").count(), 0, "no Save and no Cancel");
  await titleBox(page).fill("Plan the autumn offsite");
  await titleBox(page).press("Enter");
  assert.equal(await aboutBox(page).evaluate((e) => e === document.activeElement), true, "Return goes on to the description");
  assert.equal(control.boardCalls, undefined, "nothing is saved on the way to the description");
  await page.keyboard.type("A room for twelve.");
  await page.keyboard.press("Enter");
  await page.keyboard.type("Near the river.");
  await page.keyboard.press("Meta+Enter");
  assert.ok(await boardCall(page, control, (c) => c.input.change?.note === "A room for twelve.\nNear the river." && c.input.change.title === "Plan the autumn offsite"));
  await page.locator(".task-state").focus();
  await page.keyboard.press("Enter");
  await page.locator(".popover.open [role=menuitemradio]").first().waitFor();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  assert.ok(await boardCall(page, control, (c) => c.input.change?.state === "doing"));
  assert.equal(await page.evaluate(() => document.activeElement?.getAttribute("aria-label")), "State: Working", "the focus is back on the chip");
  await pickWho(page, "Mia");
  assert.ok(await boardCall(page, control, (c) => c.input.change?.owner === "Mia"));
  const when = await openWhen(page);
  await when.getByRole("button", { name: "On a day" }).click();
  await when.locator("input[type=date]").fill("2027-03-04");
  await closeWhen(page);
  assert.ok(await boardCall(page, control, (c) => /^2027-03-04/.test(c.input.change?.due || "")));
  assert.equal(await page.evaluate(() => document.activeElement?.classList.contains("task-when")), true);
  await page.locator(".toast").getByRole("button", { name: "Undo" }).click();
  assert.ok(await boardCall(page, control, (c) => c.input.change?.due === ""));
  await page.reload();
  await page.locator("#agents .agent-btn").first().waitFor({ state: "attached" });
  await page.evaluate(() => window.ark.view({ id: "agent", title: "Agent", agentConversation: true, render: () => {} }));
  await openSchedules(page);
  await openTask(page, "Plan the autumn offsite");
  assert.equal(await aboutBox(page).inputValue(), "A room for twelve.\nNear the river.");
  assert.equal(await page.getByRole("button", { name: "State: Working" }).count(), 1);
  assert.equal(await page.getByRole("button", { name: "Who: Mia" }).count(), 1);
  await titleBox(page).focus();
  await page.keyboard.press("Escape");
  await panel(page).waitFor({ state: "detached" });
  assert.equal(await page.evaluate(() => document.activeElement?.textContent.includes("Plan the autumn offsite")), true, "the focus goes back to its line");
}, { scheds: {} }));

test("a task just opened leaves the focus where the person already put it", () => fixture(async (page, { control }) => {
  control.boards = boardOf([{ id: "w-1", title: "Call the bank", owner: "user" }]);
  await openSchedules(page);
  // In the description before the frame that gives a new panel its focus.
  await page.locator(".task-open", { hasText: "Call the bank" }).evaluate((row) => { row.click(); document.querySelector(".task-panel-note").focus(); });
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  await page.keyboard.type("Ask");
  assert.equal(await aboutBox(page).inputValue(), "Ask");
}, { scheds: {} }));

test("a save that fails keeps the words, says so in one line, and keeps them for the next time", () => fixture(async (page, { control }) => {
  control.boards = boardOf([{ id: "w-1", title: "Call the bank", owner: "user" }]);
  await openSchedules(page);
  await openTask(page, "Call the bank");
  control.refuseBoard = "fetch failed";
  await aboutBox(page).fill("Ask for the statement of March.");
  await aboutBox(page).press("Meta+Enter");
  await panel(page).locator(".sched-why", { hasText: "Not saved. Try again." }).waitFor();
  assert.equal(await aboutBox(page).inputValue(), "Ask for the statement of March.");
  await page.locator("#close-pane").click();
  await panel(page).waitFor({ state: "detached" });
  await openTask(page, "Call the bank");
  assert.equal(await aboutBox(page).inputValue(), "Ask for the statement of March.");
  control.refuseBoard = null;
  await aboutBox(page).focus();
  await aboutBox(page).press("Meta+Enter");
  for (let i = 0; i < 100 && control.boards.a.items[0].note !== "Ask for the statement of March."; i++) await page.waitForTimeout(20);
  assert.equal(control.boards.a.items[0].note, "Ask for the statement of March.");
}, { scheds: {} }));

test("a description keeps its lines, its links open, and a click on its words edits there", () => fixture(async (page, { control }) => {
  control.boards = boardOf([{ id: "w-1", title: "Read the notes", note: "First line of the notes.\nSee https://example.com/notes.\nLast line.", owner: "user" }]);
  await openSchedules(page);
  await openTask(page, "Read the notes");
  await page.locator(".task-panel-title").evaluate((e) => e.blur());
  const link = panel(page).getByRole("link", { name: "https://example.com/notes" });
  assert.equal(await link.getAttribute("href"), "https://example.com/notes");
  const copy = panel(page).locator(".growing[data-links] > .growing-copy");
  assert.equal(await copy.isVisible(), true);
  assert.ok((await copy.boundingBox()).height > 60, "three lines");
  await copy.click({ position: { x: 12, y: 16 } });
  assert.equal(await aboutBox(page).evaluate((e) => e === document.activeElement && e.selectionStart < 5), true, "the caret is where the press was");
}, { scheds: {} }));

const LONG = {
  title: "REVIEW THE QUARTERLY NUMBERS FOR THE WAREHOUSE MOVE AND WRITE TO THE ACCOUNTANT", // 80
  note: `Ünïcode, 中文, עברית, 🧾 https://example.com/${"a".repeat(300)}\n${"Antidisestablishmentarianism".repeat(12)}\n${"Every word of this brief counts.\n".repeat(230)}`.slice(0, 8000),
};
for (const theme of ["light", "dark"]) {
  test(`the longest words fit a 390 px window, ${theme}: nothing is cut and nothing overflows`, () => fixture(async (page, { control }) => {
    control.boards = boardOf([
      { id: "w-1", title: LONG.title, note: LONG.note, owner: "Mia" },
      { id: "w-2", title: "Pneumonoultramicroscopicsilicovolcanoconiosis".repeat(2).slice(0, 80), owner: "user" },
    ]);
    await openSchedules(page);
    await page.setViewportSize({ width: 390, height: 800 });
    const whole = (at = ".task-row") => page.locator(`${at} .task-title`).evaluateAll((all) => all.map((e) => e.scrollHeight <= e.clientHeight + 1 && e.scrollWidth <= e.clientWidth + 1));
    await page.locator(".task-title").first().waitFor();
    assert.deepEqual(await whole(), [true, true], "lines in the list");
    await shot(page, `task-list-390-${theme}`);
    await page.getByRole("button", { name: "Board", exact: true }).click();
    await page.locator(".task-card").first().waitFor();
    assert.deepEqual(await whole(".task-card"), [true, true], "cards on the board");
    await page.getByRole("button", { name: "List", exact: true }).click();
    await openTask(page, "REVIEW");
    // The pane slides in.
    await page.evaluate(() => Promise.allSettled(document.getAnimations().map((a) => a.finished)));
    await page.waitForFunction(() => document.querySelector("#pane").getBoundingClientRect().left < 1);
    const over = await panel(page).evaluate((root) => [...root.querySelectorAll("textarea, .growing-copy, .ticket-property, .task-need")]
      .filter((e) => e.scrollWidth > e.clientWidth + 1 || e.getBoundingClientRect().right > innerWidth + 0.5).map((e) => e.className));
    assert.deepEqual(over, []);
    const cut = await panel(page).locator("textarea").evaluateAll((all) => all.map((e) => e.scrollHeight <= e.clientHeight + 1));
    assert.deepEqual(cut, [true, true, true], "title, description and comment are whole, with no box of their own that scrolls");
    assert.equal(await aboutBox(page).inputValue(), LONG.note);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
    for (const box of [titleBox(page), aboutBox(page)]) assert.ok(await box.evaluate((e) => parseFloat(getComputedStyle(e).fontSize) >= 16));
    assert.equal(await panel(page).locator(".growing:has(.task-panel-title)").evaluate((e) => [...e.children].map((x) => getComputedStyle(x).fontSize).join()), "20px,20px", "the title and what sizes it agree");
    for (const chip of await panel(page).locator("button.ticket-property").all()) {
      const size = await chip.boundingBox();
      assert.ok(size.height >= 44 && size.width >= 44, JSON.stringify(size));
    }
    await shot(page, `task-panel-390-${theme}`);
  }, { scheds: {}, width: 700, coarse: true, theme }));
}

test("a card names its board only when several boards show together", () => fixture(async (page, { control }) => {
  control.boards = boardOf([{ id: "w-1", title: "One", board: "note" }, { id: "w-2", title: "Two", board: "note" }]);
  control.boards.a.boards.push({ id: "note", goal: "Trip", created_ms: 2, body: "" });
  await openSchedules(page);
  await page.getByRole("button", { name: "Board", exact: true }).click();
  await page.locator(".task-card").first().waitFor();
  assert.equal(await page.locator(".task-card", { hasText: "Trip" }).count(), 0);
  control.boards.a.items.push({ id: "w-3", title: "Three", board: "list", state: "todo", tasks: [], created_ms: 3 });
  await page.evaluate(() => document.dispatchEvent(new Event("ark:scope")));
  await page.locator(".task-card", { hasText: "Three" }).waitFor();
  assert.equal(await page.locator(".task-card", { hasText: "Trip" }).count(), 2);
  await page.locator(".task-card", { hasText: "Two" }).click();
  await titleBox(page).waitFor();
  await titleBox(page).focus();
  await page.keyboard.press("Escape");
  await page.waitForFunction(() => document.activeElement?.matches(".task-card"));
}, { scheds: {} }));

test("typed words are kept through a reload before anything saved them", () => fixture(async (page, { control }) => {
  control.boards = boardOf([{ id: "w-1", title: "Call the bank", owner: "user" }]);
  await openSchedules(page);
  await openTask(page, "Call the bank");
  await aboutBox(page).fill("Half a thought");
  await page.reload();
  await page.locator("#agents .agent-btn").first().waitFor({ state: "attached" });
  await page.evaluate(() => window.ark.view({ id: "agent", title: "Agent", agentConversation: true, render: () => {} }));
  await openSchedules(page);
  await openTask(page, "Call the bank");
  assert.equal(await aboutBox(page).inputValue(), "Half a thought");
  await page.locator("#close-pane").click();
  await panel(page).waitFor({ state: "detached" });
  await page.locator(".sched-head .btn.primary:visible").click();
  await titleBox(page).fill("Water the plants");
  await page.locator("#close-pane").click();
  await panel(page).waitFor({ state: "detached" });
  await page.locator(".sched-head .btn.primary:visible").click();
  assert.equal(await titleBox(page).inputValue(), "Water the plants", "a new one too");
}, { scheds: {} }));

test("a task deleted elsewhere while words are typed goes on as a new one with them", () => fixture(async (page, { control, emit }) => {
  control.boards = boardOf([{ id: "w-1", title: "Call the bank", owner: "user" }]);
  await openSchedules(page);
  await openTask(page, "Call the bank");
  await aboutBox(page).fill("Ask for the statement of March.");
  control.boards.a.items.length = 0;
  await emit({ kind: "attention", linked: true });
  await panel(page).locator(".btn", { hasText: "Add" }).waitFor();
  assert.equal(await titleBox(page).inputValue(), "Call the bank");
  assert.equal(await aboutBox(page).inputValue(), "Ask for the statement of March.");
}, { scheds: {} }));

test("Undo of a title moved into the description brings back both as they were", () => fixture(async (page, { control }) => {
  control.boards = boardOf([{ id: "w-1", title: "Call the bank", note: "In the morning.", owner: "user" }]);
  await openSchedules(page);
  await openTask(page, "Call the bank");
  await titleBox(page).fill("Call the bank about March");
  await page.locator(".task-state").focus();
  await page.locator(".toast").getByRole("button", { name: "Undo" }).click();
  const undone = await boardCall(page, control, (c) => c.input.change?.title === "Call the bank");
  assert.equal(undone.input.change.note, "In the morning.");
}, { scheds: {} }));

test("a schedule's words and time save with Undo, and the time never takes words that were not saved", () => fixture(async (page, { control }) => {
  await openSchedules(page);
  await page.locator(".sched-row", { hasText: "Sum up the week" }).click();
  const words = page.locator(".task-panel textarea");
  const sets = () => control.scheduleCalls.filter((c) => c.kind === "schedule_set").map((c) => c.input);
  const sent = async (n) => { for (let i = 0; i < 100 && sets().length < n; i++) await page.waitForTimeout(20); return sets()[n - 1]; };
  await words.fill("Sum up the month");
  await words.press("Meta+Enter");
  await sent(1);
  await page.locator(".toast").getByRole("button", { name: "Undo" }).click();
  assert.deepEqual(await sent(2), { schedule: "s-1", objective: "Sum up the week" });
  await page.waitForFunction(() => document.querySelector(".task-panel textarea").value === "Sum up the week");
  control.refuseSave = "Load failed";
  await words.fill("Half a thou");
  await words.press("Meta+Enter");
  await page.locator(".sched-why", { hasText: /./ }).waitFor();
  const when = await openWhen(page);
  await page.waitForTimeout(100);
  control.refuseSave = null;
  const refused = sets().length;
  await when.locator("input[type=time]").fill("11:30");
  await closeWhen(page);
  const timed = await sent(refused + 1);
  assert.equal(timed.when.at, "11:30");
  assert.equal(timed.objective, "Sum up the week");
  assert.equal(await words.inputValue(), "Half a thou", "the words are still there");
}, { scheds: twoFolders() }));

test("Continue shows only when the agent's computer answers", () => fixture(async (page, { control }) => {
  control.boards = boardOf([{ id: "w-1", title: "Count the boxes", owner: "Scout", state: "doing", tasks: ["t-1"], blocked: "It stopped here before it was done." }], { tasks: { "t-1": ended } });
  await openSchedules(page);
  await openTask(page, "Count the boxes");
  await panel(page).locator(".task-need p").waitFor();
  assert.equal(await panel(page).locator(".task-need .btn").count(), 0);
}, { scheds: { a: [], b: [], c: [] }, agents: [...agentRows(3), farScout({ online: false })], held: farHeld }));

test("a screen reader gets a description's words once, and its links", () => fixture(async (page, { control }) => {
  control.boards = boardOf([{ id: "w-1", title: "Read the notes", note: "Only once: https://example.com/notes", owner: "user" }]);
  await openSchedules(page);
  await openTask(page, "Read the notes");
  await page.locator(".task-panel-title").evaluate((e) => e.blur());
  const tree = await panel(page).ariaSnapshot();
  assert.equal(tree.split("Only once").length - 1, 1, tree);
  assert.match(tree, /link "https:\/\/example\.com\/notes"/);
}, { scheds: {} }));

test("the check sits level with a title's first line, and a card says a task did not finish", () => fixture(async (page, { control }) => {
  control.boards = boardOf([
    { id: "w-1", title: LONG.title, owner: "user" },
    { id: "w-2", title: "Count the boxes", owner: "Mia", state: "doing", tasks: ["t-1"], blocked: "It stopped here before it was done." },
  ], { tasks: { "t-1": ended } });
  await openSchedules(page);
  await page.setViewportSize({ width: 390, height: 800 });
  await page.locator(".task-row").nth(1).waitFor();
  for (const id of ["w-1", "w-2"]) {
    const off = await page.locator(`.task-row[data-id="${id}"]`).evaluate((row) => {
      const tick = row.querySelector(".task-tick").getBoundingClientRect(), title = row.querySelector(".task-title");
      return tick.top + tick.height / 2 - (title.getBoundingClientRect().top + 10);
    });
    assert.ok(Math.abs(off) <= 2, `${id}: ${off}`);
  }
  await page.setViewportSize({ width: 1180, height: 800 });
  await page.getByRole("button", { name: "Board", exact: true }).click();
  await page.locator(".task-card", { hasText: "Count the boxes" }).locator(".task-meta", { hasText: "Did not finish" }).waitFor();
}, { scheds: {} }));

// The calendar of Schedules (ADR 0165).
const dayOf = (days) => { const d = new Date(now); d.setDate(d.getDate() + days); return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`; };
const at = (days, clock) => new Date(`${dayOf(days)}T${clock}:00`).toISOString();
const planned = (id, schedule, title, agent, days, from, extra = {}) => ({ id, title, agent, start: at(days, from), end: new Date(Date.parse(at(days, from)) + 60000).toISOString(), all_day: false, end_known: false, state: "planned", delivery: "agent_run", source_record: schedule, ...extra });
const calendars = () => ({
  a: [planned("s-1-x", "s-1", "Sum up the week", "Mia", 1, "09:00"),
    { id: "work-w-1", title: "Publish the post", agent: "Mia", start: dayOf(1), end: dayOf(2), all_day: true, state: "planned", delivery: "deadline", source_record: "w-1" }],
  b: Array.from({ length: 12 }, (_, i) => planned(`s-3-${i}`, "s-3", "Check the site is up", "Writer", 1, `${String(8 + i).padStart(2, "0")}:00`)),
});
const connected = () => ({ state: "ready", events: [{ id: "event-1", title: "Call with Ada", start: at(1, "10:00"), end: at(1, "11:00"), all_day: false, state: "planned", delivery: "event", account: "ada@example.com", place: "Room 2" }] });
const tomorrow = async (page) => {
  await openSchedules(page);
  await page.getByRole("button", { name: "Month", exact: true }).click();
  const day = page.locator(`.cal-date-group[data-date="${dayOf(1)}"]`);
  if (!await day.count()) await page.getByRole("button", { name: "Next period" }).click();
  await day.locator(".cal-event", { hasText: "Check the site is up" }).waitFor();
  return day;
};

test("Schedules on a calendar shows schedules, due board items and the connected calendar in month, week and day", () => fixture(async (page, { control }) => {
  control.calendars = calendars(); control.connected = connected();
  const day = await tomorrow(page);
  await day.locator(".cal-event", { hasText: "Call with Ada" }).waitFor();
  assert.deepEqual(await day.locator(".cal-event-title").allTextContents(), ["Publish the post", "Check the site is up", "Call with Ada"]);
  assert.equal(await day.locator(".cal-event", { hasText: "Check the site" }).locator(".cal-event-time").textContent(), "\u00d712", "work that repeats all day is one line");
  await shot(page, "schedules-calendar-month-light");
  await day.locator(".cal-date").click();
  assert.equal(await page.locator('.sched-head [data-shows="day"]').getAttribute("aria-pressed"), "true", "a day opens from its number, and the switch follows");
  assert.equal(await page.locator(".cal-days.day .cal-date-group").getAttribute("data-date"), dayOf(1));
  await shot(page, "schedules-calendar-day-light");
  await page.getByRole("button", { name: "Week", exact: true }).click();
  assert.equal(await page.locator(".cal-days.week .cal-date-group").count(), 7);
  await shot(page, "schedules-calendar-week-light");
  const boxes = await page.evaluate(() => [...document.querySelectorAll(".cal-days.week .cal-event")].map((e) => ({ words: e.title, height: e.getBoundingClientRect().height })));
  assert.ok(boxes.find((b) => b.words === "Call with Ada").height > boxes.find((b) => b.words === "Sum up the week").height, `an event is as tall as it lasts: ${JSON.stringify(boxes)}`);
  await page.evaluate(() => { document.documentElement.dataset.theme = "dark"; });
  await shot(page, "schedules-calendar-week-dark");
  assert.equal(await page.evaluate(() => localStorage.getItem("ark.plan.view")), "week", "the choice is kept");
}, { scheds: twoFolders() }));

test("a month leaves a daily schedule to Week and Day", () => fixture(async (page, { control }) => {
  control.calendars = calendars();
  const day = await tomorrow(page);
  const daily = day.locator(".cal-event", { hasText: "Sum up the week" });
  assert.equal(await daily.count(), 0);
  await day.locator(".cal-date").click();
  await daily.waitFor();
}, { scheds: twoFolders() }));

test("focus goes back to the event when the calendar was drawn again under the editor", () => fixture(async (page, { control }) => {
  control.calendars = calendars();
  const day = await tomorrow(page);
  let release;
  control.holdCalendar = new Promise((done) => { release = done; });
  await day.locator(".cal-date").click();
  const event = day.locator(".cal-event", { hasText: "Sum up the week" });
  await event.click();
  await panel(page).locator("textarea").waitFor();
  const before = await event.elementHandle();
  release();
  await page.waitForFunction((button) => !button.isConnected, before);
  await page.keyboard.press("Escape");
  await panel(page).waitFor({ state: "detached" });
  assert.equal(await page.evaluate(() => document.activeElement?.title), "Sum up the week");
}, { scheds: twoFolders() }));

test("a schedule opens the list's own editor from the calendar, and an empty hour makes one at that time", () => fixture(async (page, { control }) => {
  control.calendars = calendars();
  const day = await tomorrow(page);
  await day.locator(".cal-date").click();
  await day.locator(".cal-event", { hasText: "Sum up the week" }).click();
  const form = panel(page);
  assert.equal(await form.locator("textarea").inputValue(), "Sum up the week");
  await shot(page, "schedules-calendar-editor-light");
  await page.keyboard.press("Escape");
  await form.waitFor({ state: "detached" });
  assert.equal(await page.evaluate(() => document.activeElement?.title), "Sum up the week", "focus goes back to the event");
  await day.locator(".cal-event", { hasText: "Sum up the week" }).click();
  await page.getByRole("button", { name: "More actions" }).click();
  assert.deepEqual(await page.getByRole("menuitem").allTextContents(), ["Pause", "Run now", "Delete"]);
  await page.keyboard.press("Escape");
  await form.locator("textarea").focus();
  await page.keyboard.press("Escape");
  await form.waitFor({ state: "detached" });
  const column = page.locator(".cal-days.day .cal-date-group");
  await page.locator(".cal-hours").evaluate((e) => { e.scrollTop = 0; });
  await column.click({ position: { x: 300, y: 48 * 6 + 30 } });
  const when = await openWhen(page);
  assert.equal(await when.getByLabel("Date").inputValue(), dayOf(1));
  assert.equal(await when.getByLabel("Time", { exact: true }).inputValue(), "06:30");
  await closeWhen(page);
  await titleBox(page).fill("Water the plants");
  await pickWho(page, "Mia");
  await form.getByRole("button", { name: "Add" }).click();
  await form.waitFor({ state: "detached" });
  const made = control.boardCalls.find((c) => c.op === "add");
  assert.equal(made.input.owner, "Mia");
  assert.match(made.input.due, new RegExp(`^${dayOf(1)}T06:30\\[`), "a task of an agent with a time starts then");
}, { scheds: twoFolders() }));

test("an event of the connected calendar can be handed to an agent; with none connected one button connects it", () => fixture(async (page, { control }) => {
  control.calendars = calendars(); control.connected = connected();
  const day = await tomorrow(page);
  await day.locator(".cal-event", { hasText: "Call with Ada" }).click();
  await page.locator(".task-event", { hasText: "Room 2" }).getByText("Call with Ada").waitFor();
  await shot(page, "schedules-calendar-event-light");
  await page.getByRole("button", { name: "Ask an agent" }).click();
  assert.equal(await titleBox(page).inputValue(), 'Prepare for "Call with Ada"');
  assert.equal(await (await openWhen(page)).getByLabel("Time", { exact: true }).inputValue(), "10:00");
  await closeWhen(page);
  await page.locator("#close-pane").click();
  control.connected = { state: "connect", capability: "calendar", provider: "Google", events: [] };
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await page.getByRole("button", { name: "Connect Google Calendar" }).click();
  await page.waitForFunction(() => true);
  assert.equal(control.connecting, "calendar");
}, { scheds: twoFolders() }));

test("a calendar source that fails or holds too much never says so: the rest shows, and a long range is asked in parts", () => fixture(async (page, { control }) => {
  control.calendars = calendars(); control.failConnected = true; control.crowded = 8 * 24 * HOUR;
  const day = await tomorrow(page);
  await day.locator(".cal-event", { hasText: "Check the site is up" }).waitFor();
  assert.ok(control.calendarCalls.some((c) => c.to_ms - c.from_ms <= 8 * 24 * HOUR));
  assert.doesNotMatch(await page.locator(".schedules").innerText(), /did not answer|could not|Try again|occurrences|offline/i);
  assert.deepEqual(await page.locator(".toast", { hasText: /\S/ }).allTextContents(), []);
}, { scheds: twoFolders() }));

test("Schedules has no button without an app that draws agents' chats, and says No schedules when empty", async () => {
  await fixture(async (page) => {
    await page.waitForTimeout(300);
    assert.equal(await page.locator('#rail [data-view="plan"]').count(), 0);
  }, { agentView: false, scheds: {} });
  await fixture(async (page) => {
    await openSchedules(page);
    await page.locator(".sched-list .empty", { hasText: "Nothing planned" }).waitFor();
    await shot(page, "schedules-empty-light");
  }, { scheds: {} });
});

test("an empty Schedules view holds New schedule in its state, its one entry point", () => fixture(async (page) => {
  await openSchedules(page);
  const stage = page.locator(".sched-list > .empty");
  await stage.waitFor();
  assert.equal(await stage.locator(".empty-line").innerText(), "Nothing planned");
  assert.equal(await stage.locator("button").innerText(), "New task");
  assert.equal(await page.locator(".sched-head .btn.primary").isVisible(), false, "one entry point");
  await stage.locator("button").click();
  await titleBox(page).waitFor();
  await page.waitForFunction(() => document.activeElement?.tagName === "TEXTAREA");
  await page.keyboard.press("Escape");
  await stage.waitFor();
  assert.equal(await page.evaluate(() => document.activeElement.className), "btn primary empty-action", "focus goes back to the action");
}, { scheds: {} }));

test("when a folder does not answer, Schedules is not empty: it says so and a person can still create", () => fixture(async (page, { control }) => {
  control.silent = "a";
  await openSchedules(page);
  await page.locator(".sched-down").waitFor();
  assert.equal(await page.locator(".sched-list > .empty").count(), 0);
  assert.equal(await page.locator(".sched-head .btn.primary").isVisible(), true);
  await page.locator(".sched-head .btn.primary").click();
  await titleBox(page).waitFor();
}, { scheds: {} }));

test("deleting the last schedule shows the empty state with focus on its action", () => fixture(async (page) => {
  await openSchedules(page);
  await page.locator(".sched-row", { hasText: "Only one" }).focus();
  await page.keyboard.press("Delete");
  await page.locator(".sched-list > .empty").waitFor();
  assert.equal(await page.evaluate(() => document.activeElement.className), "btn primary empty-action");
}, { agents: agentRows(1, { twin: false }), scheds: { a: [sched("s-1", "Mia", "Only one")] } }));

test("a runtime that does not answer says Not connected with a Try again that reloads", () => fixture(async (page) => {
  const empty = page.locator("#thread .empty");
  await empty.waitFor();
  assert.equal(await empty.locator(".empty-line").innerText(), "Not connected");
  assert.equal(await empty.getAttribute("role"), "status");
  assert.equal(await empty.locator(".empty-detail").innerText(), "The runtime is not answering");
  const reloaded = page.waitForEvent("framenavigated");
  await empty.getByRole("button", { name: "Try again" }).click();
  await reloaded;
}, { failHello: true }));

test("the sign-in screen is one quiet line that keeps Settings › Devices together, at 1180 and 700 px", () => fixture(async (page) => {
  const empty = page.locator("#thread .empty");
  await empty.waitFor();
  assert.equal(await page.locator("h1.sr-only").innerText(), "Sign in");
  assert.equal(await empty.locator(".empty-line").count(), 0, "no heading-sized line");
  const line = empty.locator(".empty-detail");
  assert.match(await line.innerText(), /Settings\u00a0›\u00a0Devices/);
  for (const width of [1180, 700]) {
    await page.setViewportSize({ width, height: 800 });
    const look = await line.evaluate((node) => ({ size: getComputedStyle(node).fontSize, weight: getComputedStyle(node).fontWeight, lines: Math.round(node.getBoundingClientRect().height / parseFloat(getComputedStyle(node).lineHeight)) }));
    assert.deepEqual(look, { size: "14px", weight: "400", lines: 1 }, `at ${width}`);
    const box = await empty.boundingBox();
    assert.ok(box.width >= 300 && Math.abs(box.x + box.width / 2 - width / 2) <= 2, `centered and not squeezed at ${width}: ${JSON.stringify(box)}`);
    assert.ok(box.y > 120 && box.y + box.height < 700, `in the middle of the window, not at the top at ${width}`);
    assert.equal(await page.evaluate(([x, y]) => !!document.elementFromPoint(x, y)?.closest("#thread .empty"), [box.x + box.width / 2, box.y + 40]), true, `nothing covers the screen at ${width}`);
  }
}, { signedOut: true }));

test("Search with no match echoes the words and says it as a status; with no chats it says so plainly", () => fixture(async (page) => {
  await page.locator("#search-chats").click();
  const input = page.locator(".palette-input");
  await input.fill("zzz");
  const line = page.locator(".palette-empty");
  await page.waitForFunction(() => /No match/.test(document.querySelector(".palette-empty")?.textContent));
  assert.equal(await line.innerText(), "No match for \"zzz\"");
  const live = page.locator(".palette-box > [role=status]");
  assert.equal(await line.getAttribute("role"), null, "the visible line is not a fresh live node");
  assert.equal(await live.textContent(), "No match for \"zzz\"");
  await page.evaluate(() => { document.querySelector(".palette-box > [role=status]").dataset.same = "yes"; });
  await input.fill("zzzz");
  await page.waitForFunction(() => document.querySelector(".palette-empty")?.textContent === 'No match for "zzzz"');
  assert.equal(await live.getAttribute("data-same"), "yes", "one live region, updated in place");
  assert.equal(await live.textContent(), "No match for \"zzzz\"");
  assert.equal(await page.locator(".palette-box > [role=status]").count(), 1);
  assert.equal(await page.locator(".palette-empty img").count(), 0, "no pet in a utility list");
}));

test("the Recent chats menu with no chat says No chats", () => fixture(async (page) => {
  await agent(page, "a", "Mia").click();
  await page.getByText(/Chat with Mia/).waitFor();
  await page.locator(".identity-chats-btn").click();
  await page.locator(".recent-none").waitFor();
  assert.equal(await page.locator(".recent-none").innerText(), "No chats");
}, { conversations: { "a:Mia": [] } }));

test("Schedules in dark and in a narrow window", () => fixture(async (page) => {
  await openSchedules(page);
  await page.waitForFunction(() => document.querySelectorAll(".sched-row").length === 4);
  // Read in one step: a list that is drawn again replaces its rows.
  const width = await page.evaluate(() => document.querySelector(".sched-row").getBoundingClientRect().width);
  assert.ok(width > 0 && width <= 520, `rows fit the window: ${width}`);
  await shot(page, "schedules-dark-narrow");
}, { scheds: twoFolders(), theme: "dark", width: 560 }));

test("a working agent's tile opens the chat that waits or works, and its Chats menu lists those first", () => fixture(async (page) => {
  await agent(page, "a", "Mia").click();
  await page.waitForFunction(() => window.opened.at(-1)?.name === "Mia");
  assert.equal((await page.evaluate(() => window.opened.at(-1))).conversation, "ask-1", "the chat that waits for the person opens, not the newest");
  await page.locator(".identity-chats-btn").click();
  const menu = page.locator(".recent-menu");
  await menu.locator(".recent-row").first().waitFor();
  assert.deepEqual((await menu.locator(".recent-title").allTextContents()).slice(0, 5), ["Needs an answer", "Long job", "Older job", "Newest idle", "Mia"]);
}, {
  agents: agentRows(4, { working: ["Mia"] }),
  conversations: { "a:Mia": [
    { id: "idle-1", title: "Newest idle", updated_at: iso(HOUR / 4), turns: 2, running: null, asking: false, default: false },
    { id: "busy-1", title: "Long job", updated_at: iso(3 * HOUR), turns: 1, running: "t-9", asking: false, default: false },
    { id: "busy-2", title: "Older job", updated_at: iso(4 * HOUR), turns: 1, running: "t-7", asking: false, default: false },
    { id: "ask-1", title: "Needs an answer", updated_at: iso(5 * HOUR), turns: 1, running: "t-8", asking: true, default: false },
    { id: "default-Mia", title: "Mia", updated_at: iso(9 * HOUR), turns: 3, running: null, asking: false, default: true },
  ] },
}));

// Projects: a project is a top folder with several agents (owner's option A), optional.
const listed = (page) => page.locator("#agents .agent-item:not(.placeholder):not([data-leaving])").evaluateAll((items) => items.map((item) => item.dataset.key));

test("one folder of agents: the project line still offers New project", () => fixture(async (page) => {
  const line = page.locator("#agents-scope");
  await line.waitFor();
  assert.equal(await line.textContent(), "All");
  await line.click();
  assert.deepEqual(await page.locator(".context-menu .menu-item > span:not(.ico)").allTextContents(), ["All", "Folder A", "New project"]);
}, { agents: agentRows(3, { projects: ["a"], twin: false }) }));

// The owner's store (2026-12-15): every agent in one top project, each working in its own
// folder. The folder an agent works in is its project.
function ownFolders() {
  const at = (name, folder, i) => ({ project: "p", project_name: "Personal", name, title: "", role: "", state: "idle", asking: false, running: [],
    updated_ms: now - i * HOUR, preview: `Latest with ${name}`, program: false, folder, own_folder: true });
  return [at("Engineer", "/u/projects/qendaweb", 0), at("Ceo", "/u/projects/qendaweb", 1), at("Efefw", "/u/projects/redagro", 2),
    at("Ewfefwd", "/u/projects/FeastQR", 3), at("Fre", "/u/projects/FeastQR", 4)];
}

test("a pick kept from before (a top folder's id) still shows that project", () => fixture(async (page) => {
  await page.waitForFunction(() => document.querySelector("#agents-scope")?.textContent === "Folder B");
  assert.deepEqual((await listed(page)).sort(), ["ark", "b/Mia", "b/Writer"]);
}, { scope: { id: "b", name: "Folder B" }, settle: false }));

test("a picked folder whose last agent is gone reads as All; a New project one stays", () => fixture(async (page) => {
  await page.waitForTimeout(300);
  assert.equal(await page.locator("#agents-scope").textContent(), "All");
}, { agents: ownFolders(), scope: { id: "/u/projects/gone", name: "gone", project: "p", folder: "/u/projects/gone" } }));

test("a folder that is a top folder's own and another agent's own folder: + goes into that top folder", () => fixture(async (page) => {
  await page.evaluate(() => { window.ark.newAgent({ open: ({ location }) => { window.newAgentAt = location; } }); });
  await page.locator("#agents-scope").click();
  await page.locator(".context-menu").getByRole("menuitem", { name: "qendaweb" }).click();
  await page.waitForFunction(() => document.querySelectorAll("#agents .agent-item:not(.placeholder):not([data-leaving])").length === 4);
  await page.locator("#new-agent").click();
  await page.waitForFunction(() => window.newAgentAt);
  assert.deepEqual(await page.evaluate(() => window.newAgentAt), { runtime: "fixture", project: "q" });
}, { agents: [...ownFolders(), { project: "q", project_name: "qendaweb", name: "Site", title: "", role: "", state: "idle", asking: false, running: [], updated_ms: now - 9 * HOUR, preview: "", program: false, folder: "/u/projects/qendaweb", own_folder: false }] }));

test("agents of one project in their own folders: each folder is a project, and + makes the agent in the picked folder", () => fixture(async (page) => {
  await page.evaluate(() => { window.ark.newAgent({ open: ({ location }) => { window.newAgentAt = location; } }); });
  const line = page.locator("#agents-scope");
  await line.waitFor();
  await line.click();
  const menu = page.locator(".context-menu");
  assert.deepEqual(await menu.locator(".menu-item > span:not(.ico)").allTextContents(), ["All", "FeastQR", "qendaweb", "redagro", "New project"]);
  await menu.getByRole("menuitem", { name: "qendaweb" }).click();
  await page.waitForFunction(() => document.querySelector("#agents-scope").textContent === "qendaweb");
  await page.waitForFunction(() => document.querySelectorAll("#agents .agent-item:not(.placeholder):not([data-leaving])").length === 3);
  assert.deepEqual((await listed(page)).sort(), ["ark", "p/Ceo", "p/Engineer"]);
  await page.locator("#new-agent").click();
  await page.waitForFunction(() => window.newAgentAt);
  assert.deepEqual(await page.evaluate(() => window.newAgentAt), { runtime: "fixture", project: "p", folder: "/u/projects/qendaweb" });
}, { agents: ownFolders() }));

test("two folders: a project line picks All or one project; the list follows, + makes the agent there, and the pick is kept", () => fixture(async (page) => {
  await page.evaluate(() => { window.ark.newAgent({ open: ({ location }) => { window.newAgentAt = location; } }); });
  const line = page.locator("#agents-scope");
  await line.waitFor();
  assert.equal(await line.textContent(), "All");
  await shot(page, "projects-all-light");
  await line.click();
  const menu = page.locator(".context-menu");
  assert.deepEqual(await menu.locator(".menu-item > span:not(.ico)").allTextContents(), ["All", "Folder A", "Folder B", "Folder C", "Folder D", "New project"]);
  assert.deepEqual(await menu.locator('.menu-item[aria-current="true"]').allTextContents(), ["All"], "the shown one is checked");
  await menu.getByRole("menuitem", { name: "Folder B" }).click();
  await page.waitForFunction(() => document.querySelector("#agents-scope").textContent === "Folder B");
  await page.waitForFunction(() => document.querySelectorAll("#agents .agent-item:not(.placeholder)").length === 3);
  assert.deepEqual((await listed(page)).sort(), ["ark", "b/Mia", "b/Writer"]);
  await shot(page, "projects-picked-light");
  await page.locator("#new-agent").click();
  await page.waitForFunction(() => window.newAgentAt);
  assert.deepEqual(await page.evaluate(() => window.newAgentAt), { runtime: "fixture", project: "b" });
  assert.deepEqual(await page.evaluate(() => JSON.parse(localStorage.getItem("ark-project:fixture"))), { id: "b", name: "Folder B", project: "b" }, "the pick is kept");
  await page.locator("#agents-scope").click();
  await page.locator(".context-menu").getByRole("menuitem", { name: "All" }).click();
  await page.waitForFunction(() => document.querySelectorAll("#agents .agent-item:not(.placeholder)").length === 6);
}));

// Two computers with a project of the same name, one of them away, and an agent of this computer
// that was moved to the other one.
function farProjects() {
  const base = { title: "", role: "", state: "idle", asking: false, running: [], updated_ms: now, preview: "", program: false };
  const far = (project, name, place, folder, online) => ({ ...base, project, project_name: "site", name, place, online, mirror: true, session: `s-${name}`, folder, own_folder: false,
    location: { runtime: place, project: "theirs", session: `s-${name}` }, home: { project, name: "site", folder, place } });
  return [{ ...base, project: "a", project_name: "site", name: "Local", folder: "/me/site", own_folder: false },
    far("m1", "Far", "MacBook", "/Users/x/site", true), far("m2", "Away", "Studio", "/srv/site", false),
    { ...base, project: "a", project_name: "site", name: "Moved", place: "MacBook", online: true, mirror: false, session: "s-moved", folder: "/copies/site", own_folder: false,
      location: { runtime: "MacBook", project: "copy", session: "s-moved" }, home: { project: "a", name: "site", folder: "/me/site" } }];
}
test("projects of every computer are one list that names no computer; the folder tells same names apart, and one out of reach is dimmed", () => fixture(async (page) => {
  await page.evaluate(() => { window.ark.newAgent({ open: ({ location }) => { window.newAgentAt = location; } }); });
  const line = page.locator("#agents-scope"), menu = page.locator(".context-menu");
  await line.click();
  assert.deepEqual(await menu.locator(":scope > *").allTextContents(), ["All", "siteme", "sitex", "sitesrv", "", "New project"]);
  assert.deepEqual(await menu.locator(".menu-item[data-away]").allTextContents(), ["sitesrv"]);
  await shot(page, "projects-far-light");
  assert.equal(await menu.locator(".menu-item").nth(2).getAttribute("title"), "/Users/x/site");
  const shows = async (nth, keys, label) => {
    if (!await menu.count()) await line.click();
    await menu.locator(".menu-item").nth(nth).click();
    await page.waitForFunction((n) => document.querySelectorAll("#agents .agent-item:not(.placeholder):not([data-leaving])").length === n, keys.length);
    assert.deepEqual((await listed(page)).sort(), keys);
    assert.equal(await line.getAttribute("aria-label"), label);
  };
  await shows(1, ["a/Local", "a/Moved", "ark"], "Project: site, me");
  assert.equal(await page.locator("#new-agent").isDisabled(), false);
  await shows(2, ["ark", "m1/Far"], "Project: site, x");
  assert.equal(await page.locator("#new-agent").isDisabled(), false, "its agents are made there from here");
  await shows(3, ["ark", "m2/Away"], "Project: site, srv");
  assert.equal(await page.locator("#new-agent").isDisabled(), true, "nothing is made while its computer does not answer");
  await shows(0, ["a/Local", "a/Moved", "ark", "m1/Far", "m2/Away"], "Project: All");
}, { agents: farProjects() }));

test("a picked project that was hidden falls back to All", () => fixture(async (page) => {
  await page.waitForTimeout(200);
  assert.equal(await page.locator("#agents-scope").textContent(), "All");
}, { agents: agentRows(4), hidden: [{ id: "c", name: "Garden" }], scope: { id: "c", name: "Garden" } }));

test("a Save whose answer is lost after the schedule was made shows that one, and sends nothing again", () => fixture(async (page, { control }) => {
  await openSchedules(page);
  await newSchedule(page);
  await pickWho(page, "Writer");
  await titleBox(page).fill("Back up the notes");
  await (await openWhen(page)).getByRole("button", { name: "Every day" }).click();
  await closeWhen(page);
  control.loseSave = true;
  await panel(page).getByRole("button", { name: "Add" }).click();
  await panel(page).waitFor({ state: "detached" });
  assert.equal(await page.locator(".sched-row", { hasText: "Back up the notes" }).count(), 1);
  assert.equal(control.scheduleCalls.filter((c) => c.kind === "schedule_set").length, 1);
  await page.waitForFunction(() => document.activeElement?.closest(".sched-row")?.textContent.includes("Back up the notes"));
  // Another failure the host answered: a plain line under Save, the words kept, Save again.
  control.loseSave = false;
  control.refuseSave = "store: disk I/O error {code: 5}";
  await newSchedule(page);
  await pickWho(page, "Writer");
  await titleBox(page).fill("Water the plants");
  await (await openWhen(page)).getByRole("button", { name: "Every day" }).click();
  await closeWhen(page);
  await panel(page).getByRole("button", { name: "Add" }).click();
  await page.locator(".sched-why", { hasText: "Not saved. Try again." }).waitFor();
  assert.equal(await panel(page).getByRole("button", { name: "Add" }).isDisabled(), false);
  assert.equal(await titleBox(page).inputValue(), "Water the plants");
}, { scheds: {} }));

test("words typed in a schedule's form keep the focus and the caret when the list updates behind it", () => fixture(async (page) => {
  await openSchedules(page);
  await page.locator('.sched-row[data-id="s-1"]').click();
  await page.waitForFunction(() => document.activeElement?.matches(".task-panel textarea"));
  await page.keyboard.press("Meta+A");
  await page.keyboard.type("Sum up");
  await page.keyboard.press("ArrowLeft");
  await page.evaluate(async () => {
    const list = document.querySelector(".sched-list");
    const drawn = new Promise((ok) => new MutationObserver(ok).observe(list, { childList: true }));
    document.dispatchEvent(new CustomEvent("ark:scope"));
    await drawn;
  });
  await page.keyboard.type("X");
  assert.equal(await page.locator(".task-panel textarea").inputValue(), "Sum uXp");
}, { scheds: twoFolders() }));

test("keyboard only: open a row, change it, pause, run now, delete and undo; focus stays on the row", () => fixture(async (page, { control }) => {
  await openSchedules(page);
  const focusedRow = () => page.evaluate(() => document.activeElement?.closest(".sched-row")?.dataset.id || null);
  await page.locator(".sched-row").first().focus();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  const id = await focusedRow();
  assert.equal(id, "s-1");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.activeElement?.matches(".task-panel textarea"));
  await page.keyboard.press("Meta+A");
  await page.keyboard.type("Sum up the month");
  await page.keyboard.press("Meta+Enter");
  await page.locator(".sched-row", { hasText: "Sum up the month" }).waitFor();
  await page.keyboard.press("Escape");
  await page.waitForFunction(() => document.activeElement?.closest(".sched-row")?.dataset.id === "s-1");
  assert.match(await page.locator('.sched-row[data-id="s-1"]').textContent(), /Sum up the month/);
  for (const name of ["Pause", "Run now"]) {
    await page.keyboard.press("Enter");
    await page.waitForFunction(() => document.activeElement?.matches(".task-panel textarea"));
    await page.getByRole("button", { name: "More actions" }).focus();
    await page.keyboard.press("Enter");
    await page.getByRole("menuitem", { name, exact: true }).focus();
    await page.keyboard.press("Enter");
    await page.waitForFunction(() => document.activeElement?.closest(".sched-row")?.dataset.id === "s-1");
  }
  assert.deepEqual(control.scheduleCalls.filter((c) => c.input.schedule === "s-1").map((c) => c.kind), ["schedule_set", "schedule_pause", "schedule_run"]);
  await page.keyboard.press("Delete");
  await page.waitForFunction(() => !document.querySelector('.sched-row[data-id="s-1"]'));
  assert.ok(await page.evaluate(() => !!document.activeElement?.closest(".sched-row")), "focus moves to the next row");
  await page.keyboard.press("Meta+z");
  await page.waitForFunction(() => document.activeElement?.closest(".sched-row")?.dataset.id === "s-1");
}, { scheds: twoFolders() }));

test("New project: a folder becomes the picked project, + opens there, and the pick is kept with its name", () => fixture(async (page, { control }) => {
  await page.evaluate(() => { window.ark.newAgent({ open: ({ location }) => { window.newAgentAt = location; } }); });
  await page.locator("#agents-scope").click();
  await page.locator(".context-menu").getByRole("menuitem", { name: "New project" }).click();
  const input = page.locator(".menu-input");
  await input.fill("/work/launch");
  await input.press("Enter");
  await page.waitForFunction(() => window.newAgentAt);
  assert.deepEqual(control.added, { path: "/work/launch" });
  assert.deepEqual(await page.evaluate(() => window.newAgentAt), { runtime: "fixture", project: "n" });
  await page.waitForFunction(() => document.querySelector("#agents-scope").textContent === "launch");
  await page.waitForFunction(() => document.querySelectorAll("#agents .agent-item:not(.placeholder):not([data-leaving])").length === 1);
  assert.deepEqual(await listed(page), ["ark"], "no agent there yet");
  assert.deepEqual(await page.evaluate(() => JSON.parse(localStorage.getItem("ark-project:fixture"))), { id: "/work/launch", name: "launch", project: "n", fresh: true });
}));

/// An agent's parallel work in sight (board/evidence/orca-threads-20261215): a row with two or
/// more chats at work lists them under it, waiting first, and its grey line says the state.
function liveRows() {
  const rows = agentRows(8);
  const builder = rows.find((r) => r.name === "Builder");
  Object.assign(builder, { state: "running", asking: true, running: ["t1", "t2"], live: [
    { id: "c1", title: "Fix the pay button", asking: true, default: false },
    { id: "c2", title: "Release notes", asking: false, default: false },
  ] });
  const scout = rows.find((r) => r.name === "Scout");
  Object.assign(scout, { state: "running", running: ["t3"], live: [{ id: "s1", title: "Triage", asking: false, default: true }] });
  // Work in no listed chat (a stale task id, an unlisted lane): the mark stays, the line does not say so.
  Object.assign(rows.find((r) => r.name === "Editor"), { state: "running", running: ["t9"], live: [] });
  const planner = rows.find((r) => r.name === "Planner");
  Object.assign(planner, { state: "running", running: ["t4", "t5"], live: [
    { id: "p1", title: "Plan the week", asking: false, default: true },
    { id: "p2", title: "Budget", asking: false, default: false },
  ] });
  return rows;
}

test("an agent row lists its chats at work under it, waiting first, and a click opens that chat", () => fixture(async (page) => {
  const builder = page.locator('#agents .agent-item[data-key="a/Builder"]');
  const live = page.locator('#agents .agent-item[data-agent="a/Builder"] .agent-live-row');
  await live.first().waitFor();
  assert.deepEqual(await live.evaluateAll((rows) => rows.slice(0, 2).map((row) => row.querySelector(".agent-live-title").textContent)), ["Fix the pay button", "Release notes"]);
  assert.equal(await live.nth(0).getAttribute("data-mark"), "asking");
  assert.equal(await live.nth(1).getAttribute("data-mark"), "working");
  assert.equal(await builder.locator(".agent-sub").textContent(), "Latest with Builder", "the waiting chat under it says it needs the person");
  assert.equal(await builder.locator('.agent-mark[data-mark="asking"]').count(), 1);
  await live.nth(1).click();
  await page.waitForFunction(() => window.opened.at(-1)?.conversation === "c2");
  assert.deepEqual(await page.evaluate(() => window.opened.at(-1)), { name: "Builder", project: "a", conversation: "c2" });
  // The default chat opens without an id, as a click on the agent does.
  await page.locator('#agents .agent-item[data-agent="e/Planner"] .agent-live-row').first().click();
  await page.waitForFunction(() => window.opened.at(-1)?.name === "Planner");
  assert.equal(await page.evaluate(() => window.opened.at(-1).conversation), undefined);
  assert.equal(await page.locator('#agents .agent-item[data-key="e/Planner"] .agent-sub').textContent(), "Latest with Planner", "the listed chats say it");
  assert.equal(await page.locator('#agents .agent-item[data-key="e/Planner"] .agent-mark').count(), 0);
}, { agents: liveRows(), pins: [["f", "Archivist"]] }));

test("one chat at work shows under its agent, which does not say it again; work in no listed chat keeps the ring", () => fixture(async (page) => {
  const scout = page.locator('#agents .agent-item[data-key="d/Scout"]');
  const chats = page.locator('#agents .agent-item[data-agent="d/Scout"] .agent-live-row');
  await chats.first().waitFor();
  assert.equal(await chats.count(), 1);
  assert.equal(await scout.locator(".agent-sub").textContent(), "Latest with Scout");
  assert.equal(await scout.locator(".agent-mark").count(), 0);
  assert.equal(await page.locator('#agents .agent-item[data-key="c/Editor"] .agent-mark[data-mark="working"]').count(), 1, "work in no listed chat");
  assert.equal(await page.locator('#agents .agent-item[data-key="c/Editor"] .agent-sub').textContent(), "Latest with Editor", "no listed chat: the last answer");
  assert.equal(await page.locator("#agents .agent-live-row[data-mark]").count(), 5, "Builder's two, Planner's two and Scout's one");
}, { agents: liveRows(), pins: [["f", "Archivist"]] }));

test("a tile keeps its ring: its chats are listed further down", () => fixture(async (page) => {
  await page.locator('#agents .agent-item[data-agent="d/Scout"] .agent-live-row').waitFor();
  assert.equal(await page.locator('#agents .agent-item[data-key="d/Scout"][data-kind="tile"] .agent-mark[data-mark="working"]').count(), 1);
}, { agents: liveRows(), pins: [["d", "Scout"]] }));

const oneAsks = agentRows(6, { projects: ["a"], twin: false });
oneAsks.find((row) => row.name === "Archivist").asking = true;
test("who needs the person comes after ARK and the pins; one who begins to ask does not move the list", () => fixture(async (page, { emit }) => {
  const order = async () => (await keys(page)).map(([, key]) => key);
  await page.locator('#agents .agent-item[data-key="a/Archivist"]').waitFor();
  const before = await order();
  assert.deepEqual(before.slice(0, 3), ["ark", "a/Editor", "a/Archivist"]);
  oneAsks.find((row) => row.name === "Planner").asking = true;
  await emit({ kind: "attention", linked: true });
  await page.locator('#agents .agent-item[data-key="a/Planner"] .agent-mark[data-mark="asking"]').waitFor();
  assert.deepEqual(await order(), before);
}, { agents: oneAsks, pins: [["a", "Editor"]] }));

const manyChats = () => ({ "b:Writer": [["Garden plan", 2], ["Letter", 1], ["Invoice", 2.5], ["Too old", 4], ["Old but new to me", 30]].map(([title, hours], i) => ({ id: `w-${i}`, title, updated_at: iso(hours * HOUR), turns: 2, running: null, asking: false, default: i === 1, model: i ? undefined : "codex:gpt" })) });
const quiet = agentRows(4);
quiet.find((row) => row.name === "Writer").updated_ms = Date.parse(iso(30 * HOUR));
const endedAway = { items: [{ id: "n-1", kind: "done", project: "b", agent: "Writer", chat: "w-4", title: "Old but new to me", at_ms: Date.now(), done: {} }], notes: [], away: [] };
for (const after of [0, 1500]) {
  test(`a chat that ended while the page was closed is marked new, the bell's list answering after ${after} ms`, () => fixture(async (page) => {
    await page.locator('#agents .agent-item[data-agent="b/Writer"] .agent-live-row[data-mark="new"]').waitFor();
  }, { agents: quiet, conversations: manyChats(), attention: new Promise((answer) => setTimeout(answer, after, endedAway)) }));
}

const chatsOf = (page, key) => page.locator(`#agents .agent-item[data-agent="${key}"]:not([data-leaving]) .agent-live-row`);

test("an agent's chats show while they matter, at most three, the newest first, each with its model and state", () => fixture(async (page, { control, emit }) => {
  const chats = chatsOf(page, "b/Writer"), titles = () => chats.locator(".agent-live-title").allTextContents();
  await chats.nth(2).waitFor();
  assert.deepEqual(await titles(), ["Letter", "Garden plan", "Invoice"]);
  assert.equal(await page.locator(".agent-more").count(), 0, "nothing to open");
  assert.equal(await chats.locator(".agent-live-state[data-state]").count(), 0);
  // Something not seen yet matters, however old, and goes ahead of what was only used.
  control.attention = { items: [{ id: "f1", kind: "finished", project: "b", agent: "Writer", chat: "w-4" }], notes: [], away: [] };
  await emit({ kind: "attention" });
  await page.locator('#agents .agent-live-state[data-state="new"]').waitFor();
  assert.deepEqual(await titles(), ["Letter", "Garden plan", "Old but new to me"]);
  assert.equal(await chats.nth(2).getAttribute("aria-label"), "Old but new to me, Writer, new");
  await page.evaluate(() => window.ark.modelPicker({ label: (d) => d, render() {}, mark: (spec) => window.ark.h("b", spec) }));
  await page.evaluate(() => window.ark.refreshSidebar());
  await page.waitForFunction(() => [...document.querySelectorAll(".agent-live-model")].some((m) => m.textContent === "codex gpt"));
  assert.deepEqual(await chats.locator(".agent-live-model").allTextContents(), ["claude sonnet", "codex gpt", "claude sonnet"], "a chat's own model, else its agent's");
  await shot(page, "chats-that-matter");
}, { conversations: manyChats(), agents: liveRows().map((row) => (row.name === "Writer" ? { ...row, model: "claude:sonnet" } : row)) }));

test("no chat row comes or goes under the pointer or the focus, and the left arrow goes back to its agent", () => fixture(async (page, { control, emit }) => {
  const chats = chatsOf(page, "b/Writer");
  await chats.nth(2).waitFor();
  const arrive = () => { control.attention = { items: [{ id: "f1", kind: "finished", project: "b", agent: "Writer", chat: "w-4" }], notes: [], away: [] }; return emit({ kind: "attention" }); };
  await chats.nth(0).hover();
  await arrive();
  await page.waitForTimeout(400);
  assert.deepEqual(await chats.locator(".agent-live-title").allTextContents(), ["Letter", "Garden plan", "Invoice"], "held under the pointer");
  await page.mouse.move(900, 400);
  await chats.filter({ hasText: "Old but new to me" }).waitFor();
  await chats.nth(1).focus();
  await page.keyboard.press("ArrowLeft");
  assert.equal(await page.evaluate(() => document.activeElement.dataset.key), "b/Writer");
}, { conversations: manyChats() }));

test("an agent whose chats cannot be read stands alone, with no error", () => fixture(async (page, { control }) => {
  control.failConversations = true;
  await page.evaluate(() => window.ark.refreshSidebar());
  await page.waitForTimeout(300);
  assert.equal(await page.locator("#agents .agent-live-row").count(), 0);
  assert.equal(await page.locator("#toast", { hasText: "Could not" }).count(), 0);
}));

test("with every project shown the rows are grouped under their project's name; one project needs none", async () => {
  await fixture(async (page) => {
    const heads = page.locator("#agents .agents-head");
    await heads.first().waitFor();
    assert.deepEqual(await heads.allTextContents(), ["Folder A", "Folder B", "Folder D", "Folder E", "Folder F"]);
    await page.locator("#agents-scope").click();
    await page.getByRole("menuitem", { name: "Folder B" }).click();
    await page.waitForFunction(() => document.querySelector("#agents").textContent && [...document.querySelectorAll("#agents .agents-head:not([data-leaving])")].map((head) => head.textContent).join() === "Folder B");
  }, { agents: agentRows(8), pins: [["c", "Editor"]] });
  await fixture(async (page) => {
    assert.equal(await page.locator("#agents .agents-head").count(), 0);
  }, { agents: agentRows(5, { projects: ["a"], twin: false }) });
});

test("a project's name shows only that project, and again shows all; the menu agrees", () => fixture(async (page) => {
  const heads = page.locator("#agents .agents-head:not([data-leaving])");
  const label = page.getByRole("button", { name: "Folder B", exact: true });
  const rows = () => page.locator("#agents .agent-item:not([data-leaving])").count();
  await label.waitFor();
  const all = await rows();
  const checked = async () => {
    await page.locator("#agents-scope").click();
    const name = await page.locator('.context-menu [aria-current="true"]').textContent();
    await page.keyboard.press("Escape");
    return name;
  };
  await label.click();
  assert.deepEqual(await heads.allTextContents(), ["Folder B"]);
  assert.equal(await label.getAttribute("aria-pressed"), "true");
  assert.ok(await rows() < all);
  assert.match(await checked(), /Folder B/);
  await label.click();
  assert.equal(await rows(), all);
  assert.match(await checked(), /All/);
  for (const key of ["Enter", "Space"]) {
    await label.focus();
    await page.keyboard.press(key);
    assert.deepEqual(await heads.allTextContents(), ["Folder B"], `${key} on ${await page.evaluate(() => document.activeElement.outerHTML.slice(0, 120))}`);
    assert.equal(await page.evaluate(() => document.activeElement.textContent), "Folder B");
    await page.keyboard.press(key);
    assert.equal(await rows(), all);
  }
  await label.click();
  await label.click();
  await page.waitForFunction(() => !document.querySelector("#agents [data-leaving]"));
  assert.equal(await rows(), all);
}, { agents: agentRows(8), pins: [["c", "Editor"]] }));

test("a tile's chats at work come after the tiles with its face, and the arrows reach them", () => fixture(async (page) => {
  const live = page.locator('#agents .agent-item[data-agent="a/Builder"] .agent-live-row');
  await live.first().waitFor();
  const order = await page.locator("#agents .agent-item").evaluateAll((items) => items.map((item) => item.dataset.kind));
  const lastTile = order.lastIndexOf("tile");
  assert.deepEqual(order.slice(lastTile + 1, lastTile + 3), ["live", "live"], `${order}`);
  assert.equal(await live.first().locator(".agent-live-face").count(), 1, "its face says whose chat it is");
  assert.equal(await live.first().getAttribute("aria-label"), "Fix the pay button, Builder, needs you");
  await page.locator('#agents .agent-btn[data-key="a/Builder"]').focus();
  await page.keyboard.press("ArrowDown");
  assert.equal(await page.evaluate(() => document.activeElement.querySelector(".agent-live-title")?.textContent), "Fix the pay button");
}, { agents: liveRows(), pins: [["a", "Builder"]] }));

for (const [theme, width] of [["light", 1180], ["dark", 1180], ["light", 760]]) {
  test(`chats at work under their agents read in ${theme} at ${width} px`, () => fixture(async (page) => {
    // A narrow window keeps the sidebar as a drawer: open it as a person does.
    if (width < 900) {
      await page.locator("#reveal-sidebar").click();
      await page.locator('.app[data-drawer="open"]').waitFor();
      await page.waitForTimeout(500);
    }
    await page.locator("#agents .agent-live-row").first().waitFor();
    const row = page.locator('#agents .agent-item[data-agent="a/Builder"] .agent-live-row').first();
    const box = await row.boundingBox();
    const title = await row.locator(".agent-live-title").boundingBox();
    const name = await page.locator('#agents .agent-btn[data-key="a/Builder"] .agent-name').boundingBox();
    assert.ok(Math.abs(title.x - name.x) <= 2, `the title lines up under the agent's name: ${title.x} ${name.x}`);
    assert.ok(box.height >= 28, "a row is a target of 28 px at least");
    await shot(page, `live-rows-${theme}-${width}`);
  }, { agents: liveRows(), theme, width, pins: [["f", "Archivist"]] }));
}

// An agent's own parts (board/evidence/parallel-chats-20261230): no rows, counted on their chat's.
const partsOf = (...states) => states.map((state, i) => ({ id: `p-${i}`, title: ["Compare prices", "Check stock", "Draft the note"][i], state, turn: "t1" }));
const partChat = (id, title, hours, extra = {}) => ({ id, title, updated_at: iso(hours * HOUR), turns: 2, running: null, asking: false, default: false, ...extra });
/// The person's chat split in three, two other chats, and the three parts, newer than all of them.
function splitWork(states, asking = false) {
  const parts = partsOf(...states);
  const mine = { default: true, asking, mark: asking ? "asking" : null, parts };
  const conversations = { "b:Writer": [
    partChat("w-0", "Letter", 1, mine),
    partChat("w-1", "Garden plan", 2),
    partChat("w-2", "Invoice", 2.5, { parts: partsOf("done", "done", "done") }),
    ...parts.map((part) => partChat(part.id, part.title, 0.1, { part_of: "w-0", asking: part.state === "needs_you" })),
  ] };
  const live = states.some((state) => state === "working" || state === "needs_you") ? [{ id: "w-0", title: "Letter", asking, default: true, parts }] : [];
  const agents = liveRows().map((row) => (row.name === "Writer" ? { ...row, state: live.length ? "running" : "idle", asking, running: live.length ? ["t8"] : [], live } : row));
  return { conversations, agents };
}
const rowTitles = (page) => chatsOf(page, "b/Writer").locator(".agent-live-title").allTextContents();

test("parts have no row of their own; their chat's row counts them while one works", () => fixture(async (page) => {
  const chats = chatsOf(page, "b/Writer");
  await chats.nth(2).waitFor();
  assert.deepEqual(await rowTitles(page), ["Letter", "Garden plan", "Invoice"]);
  assert.deepEqual(await chats.locator(".agent-live-parts").allTextContents(), ["1 of 3"], "the chat whose parts all ended says nothing");
  assert.equal(await chats.nth(0).getAttribute("aria-label"), "Letter, 3 parts, 1 done, Writer, working");
}, splitWork(["done", "working", "working"])));

test("a part that failed is counted in the short words and in the heard ones", () => fixture(async (page) => {
  const chats = chatsOf(page, "b/Writer");
  await chats.nth(2).waitFor();
  assert.equal(await chats.nth(0).locator(".agent-live-parts").textContent(), "1 of 3, 1 failed");
  assert.equal(await chats.nth(0).getAttribute("aria-label"), "Letter, 3 parts, 1 done, 1 failed, Writer, working");
}, splitWork(["done", "failed", "working"])));

const longSplit = splitWork(["done", "failed", "working"]);
longSplit.conversations["b:Writer"][0].title = longSplit.agents.find((row) => row.name === "Writer").live[0].title = "Count the stock in the shop";
for (const [theme, width] of [["light", 390], ["dark", 390], ["light", 1180], ["dark", 1180]]) {
  test(`a split chat with a failed part keeps its name in ${theme} at ${width} px`, () => fixture(async (page) => {
    if (width < 900) {
      await page.locator("#reveal-sidebar").click();
      await page.locator('.app[data-drawer="open"]').waitFor();
      await page.waitForTimeout(500);
    }
    const chats = chatsOf(page, "b/Writer");
    await chats.nth(2).waitFor();
    const title = await chats.nth(0).locator(".agent-live-title").boundingBox();
    const parts = await chats.nth(0).locator(".agent-live-parts").boundingBox();
    const row = await chats.nth(0).boundingBox();
    assert.ok(parts.y >= title.y + title.height - 1, `progress is under the name: ${parts.y} ${title.y}`);
    assert.ok(title.width >= row.width - 110, `the name has the row: ${title.width} of ${row.width}`);
    await shot(page, `split-failed-${theme}-${width}`);
  }, { ...longSplit, theme, width }));
}

test("a chat whose parts all ended says nothing about them", () => fixture(async (page) => {
  await chatsOf(page, "b/Writer").nth(2).waitFor();
  assert.deepEqual(await rowTitles(page), ["Letter", "Garden plan", "Invoice"]);
  assert.equal(await page.locator("#agents .agent-live-parts").count(), 0);
  assert.doesNotMatch((await chatsOf(page, "b/Writer").allTextContents()).join(), /null/);
}, splitWork(["done", "done", "done"])));

const endedSince = splitWork(["done", "working", "working"]);
endedSince.agents = endedSince.agents.map((row) => (row.name === "Writer" ? { ...row, state: "idle", running: [], live: [] } : row));
test("a chat that left the live list says nothing about parts an earlier read saw working", () => fixture(async (page) => {
  await chatsOf(page, "b/Writer").nth(2).waitFor();
  assert.equal(await page.locator("#agents .agent-live-parts").count(), 0);
}, endedSince));

test("a part that asks puts the needs-you mark on its chat's row", () => fixture(async (page) => {
  const chats = chatsOf(page, "b/Writer");
  await chats.nth(2).waitFor();
  assert.deepEqual(await rowTitles(page), ["Letter", "Garden plan", "Invoice"]);
  assert.equal(await chats.nth(0).getAttribute("data-mark"), "asking");
  assert.equal(await chats.nth(0).locator(".agent-live-parts").textContent(), "1 of 3");
}, splitWork(["done", "needs_you", "working"], true)));

for (const theme of ["light", "dark"]) {
  for (const width of [1200, 390]) {
    test(`the row of a split chat reads in ${theme} at ${width} px`, () => fixture(async (page) => {
      if (width < 900) {
        await page.locator("#reveal-sidebar").click();
        await page.locator('.app[data-drawer="open"]').waitFor();
        await page.waitForTimeout(500);
      }
      await chatsOf(page, "b/Writer").nth(2).waitFor();
      await shot(page, `parts-sidebar-${theme}-${width}`);
    }, { ...splitWork(["done", "needs_you", "working"], true), theme, width }));
  }
}

test("⌘1 to ⌘9 count agents, not their chats at work", () => fixture(async (page) => {
  await page.locator("#agents .agent-live-row").first().waitFor();
  const agents = await page.locator("#agents .agent-btn:not(.agent-live-row)").evaluateAll((buttons) => buttons.map((b) => b.dataset.key));
  const index = agents.indexOf("e/Planner");
  assert.ok(index > 0 && index < 9, `${agents}`);
  await page.keyboard.press(`Meta+${index + 1}`);
  await page.waitForFunction(() => window.opened.at(-1)?.name === "Planner");
}, { agents: liveRows(), desktop: true }));

// Now, Tasks, Notes and the one search field: the person's work across projects.
const work = (id, title, extra = {}) => ({ id, title, state: "todo", owner: "user", board: "b-list", tasks: [], ...extra });
const boardsOf = () => ({
  a: { boards: [{ id: "b-list", goal: "Tasks", created_ms: 1, body: "" }, { id: "b-launch", goal: "Launch", created_ms: 2, body: "Ship on Friday.\n\n- one page\n- one price" }],
    items: [
      work("w-late", "Pay the invoice", { due: dayOf(-1) }), work("w-today", "Call the bank", { due: dayOf(0) }),
      work("w-next", "Draft the post", { due: dayOf(3), owner: "Mia", board: "b-launch" }), work("w-free", "Choose a name", { board: "b-launch" }),
      work("w-doing", "Research prices", { state: "doing", owner: "Mia" }), work("w-ask", "Book the venue", { state: "doing", owner: "Mia", tasks: ["t-1"], board: "b-launch" }),
      work("w-done", "Open the account", { state: "done", done_ms: now }),
    ],
    tasks: { "t-1": { state: "running", view: TASK_RUNNING, owner: "Mia", question: { id: "q1", title: "Mia wants to book the venue" } } } },
  b: { boards: [], items: [], tasks: {} },
});
const seed = async (page, control, view) => {
  control.boards = boardsOf();
  await page.locator(`#rail [data-view="${view}"]`).click();
};

test("Tasks lists them by when, with what is late and what waits first; a tick is done with Undo", () => fixture(async (page, { control }) => {
  await seed(page, control, "plan");
  await page.locator(".task-row", { hasText: "Pay the invoice" }).waitFor();
  // What repeats is read apart from the tasks and may land after them.
  await page.locator(".plan-group", { hasText: "Scheduled" }).waitFor();
  assert.deepEqual(await page.locator(".plan-group").allTextContents(), ["Today", "Next", "No date", "Scheduled", "Done"]);
  assert.equal((await page.locator(".task-row .task-title").allTextContents())[0], "Book the venue", "what waits for the person first");
  assert.equal(await page.locator(".task-row", { hasText: "Pay the invoice" }).locator(".task-meta").getAttribute("data-late"), "true");
  await shot(page, "plan-list-light");
  await page.getByRole("checkbox", { name: "Done: Pay the invoice" }).click();
  await page.locator('.task-row[data-status="done"]', { hasText: "Pay the invoice" }).waitFor();
  await page.locator("#toast button", { hasText: "Undo" }).click();
  await page.locator('.task-row[data-status="todo"]', { hasText: "Pay the invoice" }).waitFor();
  assert.deepEqual(control.boardCalls.map((c) => c.input.change), [{ state: "done" }, { state: "todo" }]);
  control.refuseBoard = "that task is being worked on";
  await page.getByRole("checkbox", { name: "Done: Call the bank" }).click();
  await page.locator("#toast", { hasText: "That task is being worked on" }).waitFor();
  assert.equal(await page.getByRole("checkbox", { name: "Done: Call the bank" }).getAttribute("aria-checked"), "false", "a refused change goes back");
}, { scheds: twoFolders() }));

test("a schedule's runs are one row: today's run while it is on, the rest in its details; a stopped run is not Working", () => fixture(async (page, { control }) => {
  control.boards = boardsOf();
  const words = "Read the leads folder and write the daily report";
  const ended = { state: "failed", view: { word: "Failed", tone: "danger", needs_you: false, ended: true, working: false }, owner: "Mia" };
  control.boards.a.items = [
    ...Array.from({ length: 12 }, (_, i) => work(`w-old-${i}`, words, { state: "doing", owner: "Mia", tasks: [`t-old-${i}`], conversation: `c-${i}`, blocked: "budget exceeded: time 3600s", created_ms: now - (i + 1) * 24 * HOUR })),
    work("w-now", words, { state: "doing", owner: "Mia", tasks: ["t-now"], conversation: "c-now", created_ms: now }),
    ...Array.from({ length: 3 }, (_, i) => work(`w-other-${i}`, "Fix the form", { state: "doing", owner: "Mia", tasks: [`t-old-${i}`], blocked: "stopped", created_ms: now - i * HOUR })),
  ];
  control.boards.a.tasks = { "t-now": { state: "running", view: TASK_RUNNING, owner: "Mia" }, ...Object.fromEntries(Array.from({ length: 12 }, (_, i) => [`t-old-${i}`, ended])) };
  await page.locator('#rail [data-view="plan"]').click();
  const rows = page.locator(".task-row", { hasText: words });
  await rows.first().waitFor();
  await page.locator(".sched-row").first().waitFor();
  assert.equal(await rows.count(), 1, "thirteen runs, one row");
  assert.equal(await rows.getAttribute("data-status"), "doing");
  const other = page.locator(".task-row", { hasText: "Fix the form" });
  assert.equal(await other.count(), 1);
  assert.equal(await other.locator(".task-meta").textContent(), "Did not finish");
  await shot(page, "plan-runs-light");
  await page.locator(".sched-row", { hasText: words }).click();
  const pane = page.locator(".pane .task-panel");
  await pane.waitFor();
  assert.equal(await pane.locator(".task-runs button").count(), 10, "the latest runs");
  assert.equal(await page.locator(".sched-list .task-panel").count(), 0, "nothing opens inside the list");
  await shot(page, "plan-details-light");
  control.boards.a.items = control.boards.a.items.filter((w) => w.id !== "w-now");
  await page.evaluate(() => window.ark.openView("notes"));
  await pane.waitFor({ state: "detached" });
  await page.locator('#rail [data-view="plan"]').click();
  await rows.first().waitFor({ state: "detached" });
  assert.equal(await page.locator(".sched-row", { hasText: words }).count(), 1, "between runs only the schedule shows");
}, { scheds: { a: [sched("s-lead", "Mia", "Read the leads folder and write the daily report")], b: [] } }));

test("words of a new task stay while another view is on screen, and a note's task leaves the pane with its note", () => fixture(async (page, { control }) => {
  await seed(page, control, "plan");
  await page.locator(".task-row").first().waitFor();
  await page.locator(".sched-head .btn.primary").click();
  await titleBox(page).fill("Half a thought");
  await page.locator('#rail [data-view="notes"]').click();
  await page.locator(".task-form").waitFor({ state: "detached" });
  await page.locator(".note-page .task-row .task-open").first().click();
  assert.notEqual(await titleBox(page).inputValue(), "Half a thought");
  await page.locator('#rail [data-view="plan"]').click();
  await page.waitForFunction(() => document.querySelector(".task-form .task-panel-title")?.value === "Half a thought");
  assert.equal(await page.locator(".task-form").count(), 1);
}, { scheds: twoFolders() }));

test("Notes opened while a side pane still takes the room opens a note once the pane is gone", () => fixture(async (page, { control }) => {
  const pane = await page.addStyleTag({ content: ".view.notes { max-width: 600px; }" });
  await seed(page, control, "notes");
  await page.locator(".note-item", { hasText: "Launch" }).waitFor();
  await page.waitForTimeout(1200); // Nothing else draws the list by then.
  assert.equal(await page.locator(".note-title").count(), 0, "only the list fits");
  await pane.evaluate((el) => el.remove());
  await page.locator(".note-title").waitFor();
}, { scheds: {} }));

test("a computer that does not answer is not asked for its chats again and again, and a chat with no date does not stay", () => fixture(async (page, { control }) => {
  await page.waitForFunction(() => document.querySelector("#agents .agent-item"));
  await page.waitForTimeout(600);
  const asked = control.placedChatsCalls || 0;
  assert.ok(asked >= 1, "asked once");
  for (let i = 0; i < 6; i++) { await page.evaluate(() => window.ark.refreshSidebar()); await page.waitForTimeout(80); }
  await page.waitForTimeout(600);
  assert.ok((control.placedChatsCalls || 0) <= asked + 1, `${asked} then ${control.placedChatsCalls}`);
  control.failPlaced = null;
}, { agents: [...agentRows(3), farScout({ updated_ms: now })], held: farHeld, failPlaced: "laptop did not answer in time" }));

test("a chat with no date and nothing at work is not shown under its agent", () => fixture(async (page) => {
  await page.locator("#agents .agent-item", { hasText: "Dated chat" }).waitFor();
  assert.equal(await page.locator("#agents .agent-item", { hasText: "Dateless chat" }).count(), 0);
}, { agents: [...agentRows(3), farScout({ updated_ms: now })], held: farHeld, conversations: { "far:Scout": [
  { id: "c-dated", title: "Dated chat", updated_at: iso(HOUR / 2), turns: 2, running: null, asking: false },
  { id: "c-none", title: "Dateless chat", turns: 2, running: null, asking: false }] } }));

test("the check of a done task is centred in its ring", () => fixture(async (page, { control }) => {
  await seed(page, control, "plan");
  const tick = page.locator('.task-row[data-status="done"] .task-tick').first();
  await tick.waitFor();
  const off = await tick.evaluate((el) => {
    const box = el.getBoundingClientRect(), ring = getComputedStyle(el, "::before"), mark = el.querySelector("svg").getBoundingClientRect();
    const x = box.left + parseFloat(ring.left) + parseFloat(ring.width) / 2, y = box.top + parseFloat(ring.top) + parseFloat(ring.height) / 2;
    return [Math.abs(mark.left + mark.width / 2 - x), Math.abs(mark.top + mark.height / 2 - y)];
  });
  assert.ok(off.every((d) => d <= 0.5), `off by ${off}`);
}, { scheds: twoFolders() }));

test("one form makes a task for the person, gives one to an agent, and changes it", () => fixture(async (page, { control }) => {
  await seed(page, control, "plan");
  await page.locator(".task-row").first().waitFor();
  await page.locator(".sched-head .btn.primary").click();
  await titleBox(page).fill("Buy cups");
  await shot(page, "plan-new-light");
  await page.keyboard.press("Enter");
  await page.locator(".task-row", { hasText: "Buy cups" }).waitFor();
  assert.deepEqual(control.boardCalls.at(-1), { project: "a", op: "add", input: { title: "Buy cups", owner: "user", board: "b-list" } });
  await page.locator(".sched-head .btn.primary").click();
  await titleBox(page).fill("Find a printer");
  await pickWho(page, "Writer");
  await page.locator(".task-form").getByRole("button", { name: "Start" }).click();
  await page.locator('.task-row[data-status="doing"]', { hasText: "Find a printer" }).waitFor();
  assert.deepEqual(control.boardCalls.slice(-3).map((c) => [c.project, c.op]), [["b", "board_add"], ["b", "add"], ["b", "give"]], "its project gets a list, then the task, then the agent");
  await page.locator(".task-row", { hasText: "Choose a name" }).locator(".task-open").click();
  const when = await openWhen(page);
  await when.getByRole("button", { name: "On a day" }).click();
  await when.getByLabel("Date").fill(dayOf(2));
  await shot(page, "plan-edit-light");
  await closeWhen(page);
  await boardCall(page, control, (c) => c.input.item === "w-free");
  assert.deepEqual(control.boardCalls.at(-1).input, { item: "w-free", change: { due: dayOf(2) } });
}, { scheds: twoFolders() }));

const drag = async (page, from, to) => {
  // The board may be drawn again meanwhile: a card that was replaced has no box.
  const box = async (el) => { for (;;) { const at = await el.boundingBox(); if (at) return at; await page.waitForTimeout(20); } };
  const a = await box(from), b = await box(to);
  await page.mouse.move(a.x + a.width / 2, a.y + a.height / 2);
  await page.mouse.down();
  await page.mouse.move(a.x + a.width / 2 + 12, a.y + a.height / 2 + 12, { steps: 3 });
  await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2, { steps: 8 });
  return () => page.mouse.up();
};

test("on the board a card dragged to a column changes its state, to an agent gives it, and Needs you takes none", () => fixture(async (page, { control }) => {
  await seed(page, control, "plan");
  await page.locator(".sched-head").getByRole("button", { name: "Board" }).click();
  const card = (words) => page.locator(".task-card", { hasText: words });
  await card("Choose a name").waitFor();
  await shot(page, "plan-board-light");
  let drop = await drag(page, card("Choose a name"), page.locator('.plan-lane[data-state="done"] .plan-cards'));
  await shot(page, "plan-board-drag-light");
  await drop();
  await page.locator('.plan-lane[data-state="done"] .task-card', { hasText: "Choose a name" }).waitFor();
  assert.equal(await page.locator(".task-form").count(), 0, "a drag does not open the card");
  const calls = control.boardCalls.length;
  drop = await drag(page, card("Call the bank"), page.locator('.plan-lane[data-state="ask"] .plan-cards'));
  await drop();
  assert.equal(control.boardCalls.length, calls);
  drop = await drag(page, card("Call the bank"), agent(page, "a", "Mia"));
  await drop();
  await page.locator('.plan-lane[data-state="doing"] .task-card', { hasText: "Call the bank" }).waitFor();
  assert.deepEqual(control.boardCalls.at(-1), { project: "a", op: "give", input: { item: "w-today", agent: "Mia" } });
}, { scheds: twoFolders() }));

test("in the week a task with no time is dragged to an hour, and Undo takes it back", () => fixture(async (page, { control }) => {
  await seed(page, control, "plan");
  await page.locator(".sched-head").getByRole("button", { name: "Week" }).click();
  const card = page.locator(".plan-tray .task-card", { hasText: "Choose a name" });
  await card.waitFor();
  await shot(page, "plan-week-light");
  const column = page.locator(`.cal-hours .cal-date-group[data-date="${dayOf(0)}"]`);
  const a = await card.boundingBox(), hours = await page.locator(".cal-hours").boundingBox(), b = await column.boundingBox();
  await page.mouse.move(a.x + 20, a.y + 10);
  await page.mouse.down();
  await page.mouse.move(a.x - 20, a.y + 20, { steps: 3 });
  const y = hours.y + 100;
  await page.mouse.move(b.x + b.width / 2, y, { steps: 8 });
  await page.mouse.up();
  await page.locator("#toast button", { hasText: "Undo" }).waitFor();
  const minutes = Math.floor((y - b.y) / b.height * 48) * 30;
  assert.match(control.boardCalls.at(-1).input.change.due, new RegExp(`^${dayOf(0)}T${String(Math.floor(minutes / 60)).padStart(2, "0")}:${String(minutes % 60).padStart(2, "0")}\\[`));
  await page.locator("#toast button", { hasText: "Undo" }).click();
  await card.waitFor();
}, { scheds: twoFolders() }));

test("a note is a page with its tasks: written in place, with what an agent wrote meanwhile kept", () => fixture(async (page, { control }) => {
  await seed(page, control, "notes");
  await page.locator(".note-body", { hasText: "Ship on Friday" }).waitFor();
  assert.deepEqual(await page.locator(".note-item .note-name").allTextContents(), ["Launch"], "the project's own list is not a note");
  assert.deepEqual(await page.locator(".note-tasks .task-title").allTextContents(), ["Draft the post", "Choose a name", "Book the venue"]);
  await shot(page, "notes-light");
  control.boards.a.boards[1].body += "\n\nThe venue is booked.";
  await page.locator(".note-body [data-lines]").first().click();
  await page.keyboard.press("End");
  await page.keyboard.type(" At noon.");
  const deadline = Date.now() + 4000;
  while (Date.now() < deadline && !/At noon/.test(control.boards.a.boards[1].body)) await page.waitForTimeout(100);
  assert.match(control.boards.a.boards[1].body, /Ship on Friday\. At noon\.[\s\S]*The venue is booked\./);
  await page.locator(".note-add").fill("Print the menu");
  await page.keyboard.press("Enter");
  await page.locator(".note-tasks .task-title", { hasText: "Print the menu" }).waitFor();
  assert.equal(control.boardCalls.at(-1).input.board, "b-launch");
}, { scheds: {} }));

test("a note's task deleted elsewhere while words are typed goes on as a new one with them", () => fixture(async (page, { control, emit }) => {
  await seed(page, control, "notes");
  await page.locator(".note-tasks .task-open", { hasText: "Draft the post" }).click();
  await aboutBox(page).fill("Keep it short.");
  const { items } = control.boards.a;
  items.splice(items.findIndex((w) => w.title === "Draft the post"), 1);
  await emit({ kind: "attention", linked: true });
  await panel(page).locator(".btn", { hasText: /Add|Start/ }).waitFor();
  assert.equal(await titleBox(page).inputValue(), "Draft the post");
  assert.equal(await aboutBox(page).inputValue(), "Keep it short.");
}, { scheds: {} }));

test("on a phone the way back sits with the folder, and the title starts where the page does", () => fixture(async (page, { control }) => {
  control.boards = noteBoards();
  await page.locator('#rail [data-view="notes"]').click();
  await page.locator(".note-item", { hasText: "Acme" }).click();
  await page.setViewportSize({ width: 390, height: 800 });
  await page.waitForTimeout(100);
  const box = (at) => page.locator(at).boundingBox();
  await page.locator(".note-back").waitFor();
  const [back, crumb, title, body] = await Promise.all([box(".note-back"), box(".note-crumb"), box(".note-title"), box(".note-body")]);
  assert.equal(title.x, body.x);
  assert.ok(back.x + back.width <= crumb.x && Math.abs(back.y + back.height / 2 - crumb.y - crumb.height / 2) < 1 && back.y + back.height <= title.y, JSON.stringify({ back, crumb, title }));
  await page.getByRole("button", { name: "All notes" }).click();
  await page.locator(".note-list").waitFor();
}, { scheds: {} }));

const noteBoards = () => {
  const boards = boardsOf();
  boards.a.boards.push({ id: "b-acme", goal: "Acme", created_ms: 3, folder: "Clients", body: "They want the [[Launch]] moved. See [[Prices]]." }, { id: "b-bolt", goal: "Bolt", created_ms: 4, folder: "Clients", body: "" },
    { id: "b-ideas", goal: "Ideas", created_ms: 5, body: "" });
  return boards;
};
const noteNames = (page, inside) => page.locator(`${inside} .note-item .note-name`).allTextContents();
test("notes sit in folders: moved by hand or from the menu, folders close, get a name, and search finds inside", () => fixture(async (page, { control }) => {
  await seed(page, control, "notes");
  control.boards = noteBoards();
  await page.locator('#rail [data-view="plan"]').click();
  await page.locator('#rail [data-view="notes"]').click();
  const clients = '.note-folder[data-folder="Clients"]';
  await page.locator(clients).waitFor();
  assert.deepEqual(await noteNames(page, clients), ["Bolt", "Acme"]);
  assert.deepEqual(await noteNames(page, ".note-rows >"), ["Ideas", "Launch"]);
  await page.locator(".note-item", { hasText: "Acme" }).click();
  await page.locator(".note-crumb", { hasText: "Clients" }).waitFor();
  await shot(page, "notes-folders-light");
  // By hand: into the folder, and out of it.
  const calls = () => control.boardCalls.filter((c) => c.op === "board_change").map((c) => [c.input.board, c.input.change]);
  await (await drag(page, page.locator(".note-item", { hasText: "Ideas" }), page.locator(`${clients} .note-folder-btn`)))();
  await page.locator(`${clients} .note-item`, { hasText: "Ideas" }).waitFor();
  await (await drag(page, page.locator(".note-item", { hasText: "Bolt" }), page.locator(".note-rows > .note-item").first()))();
  await page.locator(".note-rows > .note-item", { hasText: "Bolt" }).waitFor();
  // The row can move before the change reaches the runtime: waited for.
  for (let i = 0; i < 100 && calls().length < 2; i++) await page.waitForTimeout(100);
  assert.deepEqual(calls(), [["b-ideas", { folder: "Clients" }], ["b-bolt", { folder: "" }]]);
  // From the note itself, into a folder that does not exist yet.
  await page.locator(".note-crumb").click();
  await page.getByRole("menuitem", { name: "New folder" }).click();
  await page.locator(".menu-input").fill("Sales");
  await page.locator(".menu-input").press("Enter");
  await page.locator('.note-folder[data-folder="Sales"] .note-item', { hasText: "Acme" }).waitFor();
  // A folder closes, and another name moves what is in it.
  const sales = page.locator('.note-folder[data-folder="Sales"] .note-folder-btn');
  await sales.click();
  assert.equal(await sales.getAttribute("aria-expanded"), "false");
  assert.equal(await page.locator('.note-folder[data-folder="Sales"] .note-item').count(), 0);
  await page.locator('.note-folder[data-folder="Sales"]').hover();
  await page.getByRole("button", { name: "Sales: options" }).click();
  // News that changes no note leaves the open menu where it is.
  await page.evaluate(() => document.dispatchEvent(new Event("ark:scope")));
  await page.waitForTimeout(50);
  assert.equal(await page.getByRole("menuitem", { name: "Rename" }).count(), 1);
  await page.getByRole("menuitem", { name: "Rename" }).click();
  await page.locator(".menu-input").fill("Accounts");
  await page.locator(".menu-input").press("Enter");
  await page.locator('.note-folder[data-folder="Accounts"] .note-item', { hasText: "Acme" }).waitFor();
  await page.getByRole("searchbox", { name: "Search notes" }).fill("moved");
  assert.deepEqual(await noteNames(page, ".note-rows"), ["Acme"]);
  assert.match(await page.locator(".note-found").textContent(), /moved/);
  await page.getByRole("searchbox", { name: "Search notes" }).fill("nothing like it");
  await page.locator(".note-none").waitFor();
}));

test("a note links others: [[ offers them, a click opens, the other says where it is mentioned, and a new name is followed", () => fixture(async (page, { control }) => {
  await seed(page, control, "notes");
  control.boards = noteBoards();
  await page.locator('#rail [data-view="plan"]').click();
  await page.locator('#rail [data-view="notes"]').click();
  await page.locator(".note-item", { hasText: "Acme" }).click();
  assert.deepEqual(await page.locator(".note-link").allTextContents(), ["Launch", "Prices"]);
  assert.equal(await page.locator(".note-link[data-new]").textContent(), "Prices", "no note of that name yet");
  await page.locator(".note-link", { hasText: "Launch" }).click();
  await page.locator(".note-mention", { hasText: "Acme" }).waitFor();
  await shot(page, "notes-mentions-light");
  await page.locator(".note-title").fill("Big launch");
  await page.locator(".note-title").press("Enter");
  await page.waitForFunction(() => document.querySelector(".note-mention")?.textContent === "Acme");
  assert.match(control.boards.a.boards.find((b) => b.id === "b-acme").body, /\[\[Big launch\]\] moved/);
  // The new name sorts the list again: click once the rows are in their new order.
  await page.locator(".note-item", { hasText: "Big launch" }).waitFor();
  await page.locator(".note-item", { hasText: "Ideas" }).click();
  await page.waitForFunction(() => document.querySelector(".note-title")?.value === "Ideas");
  await page.locator(".note-body").click();
  await page.keyboard.type("Ask [[bo");
  assert.deepEqual(await page.locator(".note-offer .menu-item").allTextContents(), ["Bolt"]);
  await shot(page, "notes-offer-light");
  await page.keyboard.press("Enter");
  assert.equal(await page.locator(".md-edit").inputValue(), "Ask [[Bolt]]");
  await page.keyboard.press("Escape");
  await page.locator(".note-link", { hasText: "Bolt" }).click();
  await page.waitForFunction(() => document.querySelector(".note-title")?.value === "Bolt");
  // A link to a note that is not there makes it.
  await page.locator(".note-item", { hasText: "Acme" }).click();
  await page.locator(".note-link[data-new]").click();
  await page.waitForFunction(() => document.querySelector(".note-title")?.value === "Prices");
  assert.equal(control.boards.a.boards.at(-1).folder, "Clients", "beside the note that named it");
}));

test("a new name is followed only by the links that led to that note, also when one is written meanwhile", () => fixture(async (page, { control }) => {
  await seed(page, control, "notes");
  control.boards = noteBoards();
  control.boards.b = { boards: [{ id: "b-far", goal: "Launch", created_ms: 9, body: "" }, { id: "b-x", goal: "Other", created_ms: 8, folder: "Clients", body: "See [[Launch]] and [[Fresh]]." }], items: [], tasks: {} };
  await page.locator('#rail [data-view="plan"]').click();
  await page.locator('#rail [data-view="notes"]').click();
  const body = (where, id) => control.boards[where].boards.find((b) => b.id === id).body;
  const rename = async (id, to) => { await page.locator(`.note-item[data-id="${id}"]`).click(); await page.locator(".note-title").fill(to); await page.locator(".note-title").press("Enter"); };
  // An agent writes on the page the link is on, after the window read it.
  await page.locator('.note-item[data-id="b-far"]').waitFor();
  control.boards.b.boards.find((b) => b.id === "b-x").body = "Agent line.\nSee [[Launch]] and [[Fresh]].";
  await rename("b-far", "Roadmap");
  for (let n = 0; n < 100 && !/Roadmap/.test(body("b", "b-x")); n++) await page.waitForTimeout(20);
  assert.equal(body("b", "b-x"), "Agent line.\nSee [[Roadmap]] and [[Fresh]].", "the agent's line stays");
  assert.match(body("a", "b-acme"), /\[\[Launch\]\]/, "the other project's link still leads to its own note");
  // A note made from a link sits in the project of the page it is on, not of its folder's first note.
  await page.locator('.note-item[data-id="b-x"]').click();
  await page.locator(".note-link", { hasText: "Fresh" }).click();
  await page.waitForFunction(() => document.querySelector(".note-title")?.value === "Fresh");
  assert.ok(control.boards.b.boards.some((b) => b.goal === "Fresh" && b.folder === "Clients"));
}));

test("words of a note that could not be saved are there on coming back, and saved then", () => fixture(async (page, { control }) => {
  await seed(page, control, "notes");
  const body = page.locator(".note-body");
  await body.locator("p").first().waitFor();
  control.refuseNotes = true;
  await body.locator("p").first().click();
  await page.keyboard.press("End");
  await page.keyboard.type(" KEEP ME");
  await page.locator(".note-list").getByRole("button", { name: "New", exact: true }).click();
  await page.locator(".note-item", { hasText: "Untitled" }).waitFor();
  await page.locator(".note-item", { hasText: "Launch" }).click();
  await body.getByText("KEEP ME").waitFor();
  assert.match(await page.evaluate(() => localStorage.getItem("ark.plan.drafts")), /KEEP ME/, "a reload keeps them too");
  control.refuseNotes = false;
  await page.locator('#rail [data-view="plan"]').click();
  await page.locator('#rail [data-view="notes"]').click();
  await page.waitForTimeout(400);
  assert.match(control.boardCalls.filter((c) => c.op === "board_change").at(-1).input.change.body, /KEEP ME/);
  assert.match(await body.innerText(), /KEEP ME/);
  assert.equal(await page.evaluate(() => localStorage.getItem("ark.plan.drafts")), "{}");
}, { scheds: {} }));

test("with no notes one button makes the first; it is named in place", () => fixture(async (page, { control }) => {
  await page.locator('#rail [data-view="notes"]').click();
  await page.locator(".note-page .empty").waitFor();
  await shot(page, "notes-empty-light");
  await page.getByRole("button", { name: "New note" }).click();
  await page.waitForFunction(() => document.activeElement?.matches(".note-title"));
  await page.keyboard.type("Wedding");
  await page.keyboard.press("Enter");
  await page.locator(".note-item", { hasText: "Wedding" }).waitFor();
  assert.deepEqual(control.boardCalls.at(-1).input.change, { goal: "Wedding" });
}, { scheds: {} }));

test("a long note title is read whole on a phone", () => fixture(async (page, { control }) => {
  await page.locator('#rail [data-view="notes"]').click();
  await page.getByRole("button", { name: "New note" }).click();
  await page.waitForFunction(() => document.activeElement?.matches(".note-title"));
  const title = page.locator(".note-title"), name = "Ship the new pricing page and everything around it";
  await title.fill(name);
  await page.setViewportSize({ width: 360, height: 780 });
  await page.waitForTimeout(100);
  const box = await title.evaluate((el) => ({ line: parseFloat(getComputedStyle(el).lineHeight), tall: el.clientHeight, hidden: el.scrollHeight - el.clientHeight }));
  assert.ok(box.tall > box.line * 1.9 && box.hidden <= 1, JSON.stringify(box));
  await page.keyboard.press("Enter");
  await page.locator(".note-item", { hasText: name }).waitFor({ state: "attached" });
  for (let i = 0; i < 100 && control.boardCalls.at(-1)?.input.change?.goal !== name; i++) await page.waitForTimeout(20);
  assert.deepEqual(control.boardCalls.at(-1).input.change, { goal: name });
}, { scheds: {} }));

test("Now shows what waits, answers it here, and the sidebar counts it", () => fixture(async (page, { control, emit }) => {
  await seed(page, control, "now");
  await page.getByText("Nothing needs you").waitFor();
  assert.equal(await page.locator(".now .now-row", { hasText: "Call the bank" }).count(), 0, "a task due today shows in Tasks only");
  await emit({ kind: "approval", id: 7, session: "", project: "a", line: "Send the invoice to Ada", request: { agent: "Mia", action: "mail.send" }, choices: [{ label: "Allow", decision: "allow_once" }, { label: "Not now", decision: "deny" }] });
  const ask = page.locator(".now-ask", { hasText: "Send the invoice to Ada" });
  await ask.waitFor();
  assert.equal(await page.locator(".now .empty").count(), 0);
  assert.equal(await page.locator('#rail [data-view="now"] .side-row-count').textContent(), "1");
  assert.equal(await page.locator("#asks .approval:visible").count(), 0, "asked once, not twice, while Now shows it");
  await shot(page, "now-light");
  await ask.getByRole("button", { name: "Allow" }).click();
  await page.waitForTimeout(100);
  assert.deepEqual(control.approved, { id: 7, decision: "allow_once" });
  await emit({ kind: "approval_closed", id: 7 });
  await ask.waitFor({ state: "detached" });
}, { scheds: {} }));

test("the search adds a task from one line, for an agent at a time, and finds it after", () => fixture(async (page, { control }) => {
  await seed(page, control, "plan");
  await page.locator(".task-row").first().waitFor();
  await page.keyboard.press("Meta+k");
  await page.locator(".palette-input").fill("Order flowers tomorrow 10:00 @mia");
  await page.locator(".palette-item", { hasText: "Order flowers" }).waitFor();
  await shot(page, "search-add-light");
  await page.keyboard.press("Enter");
  await page.locator("#toast", { hasText: "Task added" }).waitFor();
  const made = control.boardCalls.at(-1).input;
  assert.deepEqual([made.title, made.owner], ["Order flowers", "Mia"]);
  assert.match(made.due, new RegExp(`^${dayOf(1)}T10:00\\[`));
  await page.keyboard.press("Meta+k");
  await page.locator(".palette-input").fill("invoice");
  assert.equal(await page.locator(".palette-item").first().locator(".palette-item-main > span").first().textContent(), "Pay the invoice");
  await page.keyboard.press("Enter");
  await page.locator(".task-form").waitFor();
  assert.equal(await titleBox(page).inputValue(), "Pay the invoice");
}, { scheds: {} }));

for (const [theme, width] of [["dark", 1180], ["light", 420]]) test(`Now, Tasks and Notes in ${theme} at ${width} px fit the window`, () => fixture(async (page, { control }) => {
  control.boards = boardsOf();
  const go = async (view) => {
    if (width < 700) await page.locator("#reveal-sidebar").click();
    await page.locator(`#rail [data-view="${view}"]`).click();
  };
  for (const view of ["now", "plan", "notes"]) {
    await go(view);
    await page.waitForTimeout(400);
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `${view} does not scroll sideways`);
    await shot(page, `${view}-${theme}-${width}`);
  }
}, { scheds: twoFolders(), theme, width, coarse: width < 700 }));

// ---- defects a person met walking every screen ------------------------------------------------

test("Enter in the name of a new note goes on to its text", () => fixture(async (page, { control }) => {
  await page.evaluate(() => window.ark.openView("notes"));
  await page.locator(".empty-action", { hasText: "New note" }).click();
  await page.locator(".note-title").waitFor();
  await page.keyboard.type("Suppliers");
  await page.keyboard.press("Enter");
  await page.keyboard.type("Pay on Friday");
  await page.locator(".note-title").click();
  for (let i = 0; i < 60 && control.boards.a.boards[0]?.body?.trim() !== "Pay on Friday"; i++) await page.waitForTimeout(50);
  assert.deepEqual([control.boards.a.boards[0].goal, control.boards.a.boards[0].body.trim()], ["Suppliers", "Pay on Friday"]);
}));

test("a menu wider than the least width stays inside a phone's window", () => fixture(async (page) => {
  const box = await page.evaluate(() => {
    const at = document.createElement("button");
    at.style.cssText = "position: fixed; left: 200px; top: 100px";
    const wide = document.createElement("div");
    wide.style.width = "300px";
    document.body.append(at);
    window.ark.popover(at, wide);
    const { left, right } = document.querySelector(".popover").getBoundingClientRect();
    return { left, right };
  });
  assert.ok(box.left >= 0 && box.right <= 390, JSON.stringify(box));
}, { width: 390 }));

const clients = { id: "clients", title: "Clients", fields: [{ id: "f1", label: "Name", kind: "text" }, { id: "f2", label: "Email", kind: "text" }, { id: "f3", label: "City", kind: "text" }] };
const clientRow = { id: "row-1", section: "clients", rev: 1, values: { f1: { text: "Óptica Lúmina" }, f2: { text: "hi@lumina.test" }, f3: { text: "Rosario" } } };
const withClients = (control) => {
  control.sections = ({ project, op, input }) => {
    if (project !== "a") return { sections: [], offers: [] };
    if (op === "rows") return { rows: input.search === "lumina" || input.search === "rosario" || !input.search ? [clientRow] : [], names: {}, count: 1, totals: {}, counts: {}, more: false };
    if (op === "row") return { row: clientRow, names: {}, linking: [] };
    if (op === "preview") return new Promise(() => {});
    return { sections: [{ section: clients, rows: 1 }], offers: [], decimals: {} };
  };
};

test("Search finds a row of a list by any of its fields and a note by its text, and opens them", () => fixture(async (page, { control }) => {
  withClients(control);
  control.boards = { a: { boards: [{ id: "n1", goal: "Suppliers", body: "Pay Lúmina on Friday", created_ms: now }], items: [], tasks: {} } };
  await page.reload();
  await page.locator('#rail [data-view="section:clients"]').waitFor();
  await page.evaluate(() => window.ark.openView("notes"));
  await page.locator(".note-item", { hasText: "Suppliers" }).waitFor();
  await page.locator("#search-chats").click();
  const input = page.locator(".palette-input"), titles = () => page.locator(".palette-item .palette-item-main > span:first-child").allTextContents();
  await input.fill("lumina");
  await page.locator(".palette-item", { hasText: "Óptica Lúmina" }).waitFor();
  assert.ok((await titles()).includes("Suppliers"), `the note: ${await titles()}`);
  await input.fill("rosario");
  const row = page.locator(".palette-item", { hasText: "Óptica Lúmina" });
  await row.waitFor();
  assert.match(await row.innerText(), /Clients/);
  await row.click();
  // The row is open. The search box of the list is there before it.
  await page.waitForFunction(() => [...document.querySelectorAll(".sect input, .sect textarea")].some((e) => e.value === "Óptica Lúmina" && e.checkVisibility()));
}));

test("a list that does not answer holds up no other, and rows that arrive leave the choice where it is", () => fixture(async (page, { control }) => {
  const other = { ...clients, id: "far", title: "Far" };
  let answer;
  const late = new Promise((done) => { answer = done; });
  control.sections = async ({ project, op, input }) => {
    if (project !== "a") return { sections: [], offers: [] };
    const page = (row) => ({ rows: [row], names: {}, count: 1, totals: {}, counts: {}, more: false });
    if (op === "rows" && input.section === "far") { await late; return page({ ...clientRow, id: "row-2", section: "far", values: { f1: { text: "Lumina far" } } }); }
    return op === "rows" ? page(clientRow) : { sections: [clients, other].map((section) => ({ section, rows: 1 })), offers: [], decimals: {} };
  };
  await page.reload();
  await page.locator('#rail [data-view="section:far"]').waitFor();
  await page.locator("#search-chats").click();
  await page.locator(".palette-input").fill("lumina");
  await page.locator(".palette-item", { hasText: "Óptica Lúmina" }).waitFor();
  const on = () => page.locator('.palette-item[aria-selected="true"]').innerText();
  assert.match(await on(), /Óptica/, "the first row found, not a new task");
  answer();
  await page.locator(".palette-item", { hasText: "Lumina far" }).waitFor();
  assert.match(await on(), /Óptica/, "the row that came later goes before it and does not take the choice");
}));

test("an empty page has its picture at one height, and names nobody the person does not have", () => fixture(async (page) => {
  const tops = {};
  for (const view of ["now", "plan", "notes", "documents"]) {
    await page.evaluate((view) => window.ark.openView(view), view);
    const empty = page.locator(".empty").filter({ visible: true }).first();
    await empty.waitFor();
    await page.waitForTimeout(400);
    tops[view] = Math.round((await empty.boundingBox()).y);
    if (view === "documents") assert.doesNotMatch(await empty.innerText(), /ARK/);
  }
  const all = Object.values(tops);
  assert.ok(Math.max(...all) - Math.min(...all) <= 2, JSON.stringify(tops));
}));

test("with Settings open, no agent reads as chosen", () => fixture(async (page) => {
  const chosen = () => page.locator('.sidebar [aria-current="true"], .sidebar [aria-current="page"]').evaluateAll((all) => all.map((el) => el.id || el.dataset.key));
  assert.deepEqual(await chosen(), ["rail-chats", "ark"], "a place in the rail and an agent in the list");
  await page.locator("#open-settings").click();
  await page.waitForFunction(() => document.querySelector("#open-settings").getAttribute("aria-current") === "true");
  assert.deepEqual(await chosen(), ["open-settings"]);
}));

test("an import takes away the Undo of the change before it", () => fixture(async (page, { control }) => {
  withClients(control);
  await page.reload();
  await page.locator('#rail [data-view="section:clients"]').click();
  await page.locator(".sect-row").first().waitFor();
  await page.evaluate(() => window.ark.toast("Saved", { action: { label: "Undo", run() {} } }));
  await page.locator("#toast button").waitFor();
  await page.locator('.sect input[type="file"]').setInputFiles({ name: "more.csv", mimeType: "text/csv", buffer: Buffer.from("Name\nAda\n") });
  await page.waitForFunction(() => !document.querySelector("#toast button"), null, { timeout: 2000 });
}));

test("the name of a task keeps clear of the edge that shows it is chosen", () => fixture(async (page, { control }) => {
  await seed(page, control, "plan");
  const task = page.locator(".task-open").first();
  // Measured before it is shown, every edge is at 0.
  await task.waitFor();
  const gap = await task.evaluate((el) => el.querySelector(".task-title").getBoundingClientRect().left - el.getBoundingClientRect().left);
  assert.ok(gap >= 8, `${gap}px`);
}));

// ---- the rail -----------------------------------------------------------------------------------

const till = { id: "till", name: "Till", icon: "till", version: 1, tables: [], links: {} };
const railNames = (page) => page.locator("#rail button:visible").evaluateAll((all) => all.map((b) => b.getAttribute("aria-label") || b.title));

test("the rail holds the places, the sections and the plugins, and arrow keys walk it", () => fixture(async (page, { control }) => {
  withClients(control);
  control.plugins = ({ project }) => ({ plugins: project === "a" ? [till] : [] });
  await page.evaluate(() => window.ark.setting({ id: "account", title: "Account", render() {} }));
  await page.reload();
  await page.evaluate(() => window.ark.view({ id: "agent-chat", title: "Chat", agentConversation: true, render: () => ({}) }));
  await page.locator('#rail [data-view="section:clients"]').waitFor();
  await page.locator('#rail [data-view="plugin:a/till"]').waitFor();
  await page.locator('#rail [data-view="notes"]').waitFor();
  await page.evaluate(() => window.ark.setting({ id: "account", title: "Account", render(el) { el.textContent = "Account section"; } }));
  await page.locator("#open-settings").waitFor();
  const names = await railNames(page);
  assert.deepEqual(names.slice(0, 6), ["Chats", "Now", "Tasks", "Notes", "Clients", "Till"], `${names}`);
  assert.match(names.at(-1), /ettings/);
  assert.equal(await page.locator("#sidebar-rows button").count(), 0, "no row is listed twice");
  const current = () => page.locator('#rail [aria-current="page"], #rail [aria-current="true"]').evaluateAll((all) => all.map((el) => el.getAttribute("aria-label")));
  assert.deepEqual(await current(), ["Chats"]);
  assert.equal(await page.locator('#rail button[tabindex="0"]').count(), 1, "one tab stop");
  await page.locator("#rail-chats").focus();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  assert.equal(await page.evaluate(() => document.activeElement.dataset.view), "plan");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelector("#app").dataset.view === "plan");
  assert.deepEqual(await current(), ["Tasks"]);
  assert.ok(await page.locator("#agents .agent-btn").count() > 0, "the list keeps the agents beside Tasks");
  await page.keyboard.press("End");
  assert.equal(await page.evaluate(() => document.activeElement.id), "open-settings");
  await page.keyboard.press("ArrowDown");
  assert.equal(await page.evaluate(() => document.activeElement.id), "rail-chats", "it wraps");
  await page.locator("#rail-chats").click();
  await page.waitForFunction(() => !document.querySelector("#app").dataset.view);
  assert.deepEqual(await current(), ["Chats"]);
}, { scheds: {} }));

test("a hidden sidebar keeps the rail, and Chats brings the list back", () => fixture(async (page) => {
  const box = (selector) => page.locator(selector).evaluate((el) => { const r = el.getBoundingClientRect(); return [Math.round(r.left), Math.round(r.width)]; });
  await page.keyboard.press("Meta+b");
  await page.waitForTimeout(400);
  assert.deepEqual(await box(".rail"), [0, 52]);
  assert.deepEqual(await box(".sidebar"), [0, 52]);
  assert.equal(await page.locator(".side-panel").isVisible(), false);
  assert.equal((await box(".main"))[0], 52);
  await page.locator('#rail [data-view="now"]').click();
  await page.waitForFunction(() => document.querySelector("#app").dataset.view === "now");
  await page.locator("#rail-chats").click();
  await page.waitForFunction(() => document.querySelector("#app").dataset.sidebar === "open" && !document.querySelector("#app").dataset.view);
}, { scheds: {} }));

test("on a narrow window the drawer holds the rail, and Chats keeps it open", () => fixture(async (page) => {
  assert.equal(await page.locator(".rail").isVisible(), false);
  await page.locator("#reveal-sidebar").click();
  await page.locator(".rail").waitFor();
  await page.locator("#rail-chats").click();
  assert.equal(await page.evaluate(() => document.querySelector("#app").dataset.drawer), "open");
  await page.locator('#rail [data-view="now"]').click();
  await page.waitForFunction(() => document.querySelector("#app").dataset.drawer === "closed" && document.querySelector("#app").dataset.view === "now");
}, { width: 390, scheds: {} }));

/// Every control that shows inside the area of the macOS window buttons: 84 px by the header.
const underWindowButtons = (page) => page.evaluate(() => [...document.querySelectorAll('button, a, input, textarea, select, [role="separator"], [tabindex="0"]')].flatMap((el) => {
  if (!el.checkVisibility({ visibilityProperty: true, opacityProperty: true })) return [];
  const r = el.getBoundingClientRect();
  return r.width && r.height && r.left < 84 && r.top < 52 && r.right > 0 && r.bottom > 0 ? [el.id || el.className] : [];
}));

test("no control sits where macOS draws its window buttons: open, hidden and compact", () => fixture(async (page) => {
  await page.evaluate(() => { document.querySelector("#app").dataset.os = "macos"; });
  assert.equal(await page.evaluate(() => document.querySelector("#app").dataset.shell), "desktop");
  const check = async (state) => {
    await page.waitForTimeout(400);
    assert.deepEqual(await underWindowButtons(page), [], state);
  };
  await check("open");
  await page.locator("#sidebar-grip").focus();
  await page.keyboard.press("Home");
  await check("open at its narrowest");
  await page.keyboard.press("Meta+b");
  await check("hidden");
  await page.keyboard.press("Meta+b");
  await page.setViewportSize({ width: 700, height: 800 });
  await check("compact, drawer closed");
  await page.locator("#reveal-sidebar").click();
  await check("compact, drawer open");
}, { desktop: true }));

test("in a short window More takes the sections first, and the app's views and the person stay", () => fixture(async (page, { control, emit }) => {
  const many = Array.from({ length: 14 }, (_, i) => ({ ...clients, id: `s${i}`, title: `List ${i}` }));
  control.sections = ({ project, op }) => (project === "a" && op !== "rows" ? { sections: many.map((section) => ({ section, rows: 0 })), offers: [], decimals: {} } : { sections: [], offers: [], rows: [], names: {}, count: 0, totals: {}, counts: {}, more: false });
  await page.reload();
  await page.evaluate(() => {
    window.ark.view({ id: "agent-chat", title: "Chat", agentConversation: true, render: () => ({}) });
    window.ark.view({ id: "marketplace", title: "Plugins", icon: "workspace", nav: "Plugins", render() {} });
    window.ark.setting({ id: "account", title: "Account", render() {} });
  });
  await page.locator('#rail [data-view="section:s0"]').waitFor();
  const outside = () => page.evaluate(() => ['#rail-chats', '#sidebar-views [data-view="marketplace"]', '#open-settings'].filter((selector) => {
    const r = document.querySelector(selector).getBoundingClientRect();
    return !r.height || r.top < 0 || r.bottom > innerHeight;
  }));
  const shown = () => page.locator("#rail-kept .rail-btn:visible").evaluateAll((all) => all.map((b) => b.title));
  await page.setViewportSize({ width: 1180, height: 520 });
  await page.locator("#rail-more").waitFor();
  assert.deepEqual(await outside(), []);
  assert.deepEqual((await shown()).slice(0, 4), ["Now", "Tasks", "Notes", "List 0"], "sections go first");
  await page.locator("#rail-more").click();
  await page.locator(".popover button", { hasText: "List 13" }).click();
  await page.waitForFunction(() => document.querySelector("#app").dataset.view === "section:s13");
  assert.equal(await page.locator("#rail-more").getAttribute("aria-current"), "page");
  await page.setViewportSize({ width: 1180, height: 200 });
  await page.waitForTimeout(200);
  assert.deepEqual(await outside(), [], "nothing outside the list of places is ever cut");
  assert.ok((await shown()).length < 5, `${await shown()}`);
  await emit({ kind: "approval", id: 7, session: "", project: "a", line: "Send the invoice", request: { agent: "Mia", action: "mail.send" }, choices: [{ label: "Allow", decision: "allow_once" }] });
  await page.waitForFunction(() => document.querySelector("#rail-more").getAttribute("aria-label") === "More, 1 waiting for you");
  assert.equal(await page.locator("#rail-more").getAttribute("title"), "More, 1 waiting for you");
  await page.setViewportSize({ width: 1180, height: 1400 });
  await page.locator("#rail-more").waitFor({ state: "hidden" });
}, { scheds: {} }));

const waiting = (action, ago = 10_000) => {
  const agents = agentRows(4, { twin: false });
  agents[1].move = { on: "vps", action, since_ms: Date.now() - ago };
  return agents;
};

test("a move is said only after a few seconds, with Cancel on the agent's row", async () => {
  const agents = waiting("cancel", 1500);
  await fixture(async (page, { control }) => {
    await agent(page, "b", "Writer").waitFor();
    assert.equal(await page.getByText("Waiting for vps").count(), 0, "not at once");
    await page.getByText("Waiting for vps").waitFor();
    assert.match(await agent(page, "b", "Writer").getAttribute("aria-label"), /Waiting for vps/);
    await page.getByRole("button", { name: "Cancel", exact: true }).focus();
    await page.keyboard.press("Enter");
    await page.getByText("Waiting for vps").waitFor({ state: "detached" });
    assert.deepEqual(control.moved, { agent: "Writer", project: "b", cancel: true });
  }, { agents });
});

test("Use it here says what it risks and is not sent by Escape", async () => {
  await fixture(async (page, { control }) => {
    const use = page.getByRole("button", { name: "Use it here", exact: true });
    await use.press("Enter");
    await page.getByText("It may also run on vps").waitFor();
    await page.keyboard.press("Escape");
    await page.getByRole("menu").waitFor({ state: "detached" });
    assert.equal(control.moved, undefined);
    await use.click();
    await page.getByRole("menuitem", { name: "Use it here", exact: true }).click();
    await page.getByText("Waiting for vps").waitFor({ state: "detached" });
    assert.deepEqual(control.moved, { agent: "Writer", project: "b", use_here: true });
  }, { agents: waiting("use_here") });
});

test("a computer that may still run it is said until it is dismissed", async () => {
  const agents = agentRows(4, { twin: false });
  agents[1].also_on = "vps";
  await fixture(async (page, { control }) => {
    await page.getByText("May also run on vps").waitFor();
    await page.getByRole("button", { name: "Dismiss", exact: true }).click();
    await page.getByText("May also run on vps").waitFor({ state: "detached" });
    assert.deepEqual(control.moved, { agent: "Writer", project: "b", dismiss: true });
  }, { agents });
});

test("why a move cannot start is said at once, in place of what it waits for", async () => {
  const agents = waiting("use_here", 0);
  agents[1].move.why = "On vps: the disk there is full";
  await fixture(async (page) => {
    await page.getByText("On vps: the disk there is full").waitFor({ timeout: 2000 });
    assert.equal(await page.getByText("Waiting for vps").count(), 0);
    await page.getByRole("button", { name: "Use it here", exact: true }).waitFor();
  }, { agents });
});

for (const [theme, width] of [["light", 1180], ["dark", 1180], ["light", 390], ["dark", 390]]) test(`pictures of a move that waits (${theme}, ${width})`, async () => {
  await fixture(async (page) => {
    if (width < 700) await page.locator("#reveal-sidebar").click();
    await page.getByText("Waiting for vps").waitFor();
    await page.waitForTimeout(400);
    await shot(page, width < 700 ? `move-wait-390-${theme}` : `move-wait-${theme}`);
  }, { agents: waiting("cancel"), theme, width });
});

test("an agent on a computer that does not answer can be taken off the list", async () => {
  const agents = agentRows(4, { twin: false });
  agents[1].place = "vps";
  agents[1].online = false;
  await fixture(async (page, { calls }) => {
    await agent(page, "b", "Writer").click({ button: "right" });
    await page.getByRole("menuitem", { name: "Remove from list" }).click();
    await page.getByText("It stays on vps").waitFor();
    await page.getByRole("menuitem", { name: "Remove from list" }).click();
    await page.waitForTimeout(100);
    assert.deepEqual(calls.filter((call) => call.method === "agent_end").map((call) => call.params), [{ agent: "Writer", project: "b", forget: true }]);
  }, { agents });
});

test("a list a plugin works with is not in the rail beside the plugin", () => fixture(async (page, { control }) => {
  withClients(control);
  control.plugins = ({ project }) => ({ plugins: project === "a" ? [{ ...till, links: { client: { section: "clients" } } }] : [] });
  await page.reload();
  await page.locator('#rail [data-view="plugin:a/till"]').waitFor();
  assert.equal(await page.locator('#rail [data-view="section:clients"]').count(), 0);
}));

for (const coarse of [false, true]) test(`Search names commands with no type words and ${coarse ? "no keys on touch" : "keys for a keyboard"}`, () => fixture(async (page) => {
  await page.evaluate(() => window.ark.view({ id: "one-file", title: "One file", resourceScoped: true, render: () => ({}) }));
  if (coarse) await page.locator("#reveal-sidebar").click();
  await page.locator("#search-chats").click();
  await page.locator('#chat-search-results[aria-busy="false"]').waitFor();
  const rows = await page.locator(".palette-item").allInnerTexts();
  assert.ok(!rows.some((row) => /(^|\n)(view|folder|panel|action)($|\n)/.test(row) || row.includes("One file")), rows.join(" | "));
  assert.equal(rows.some((row) => row.includes("⌘") || row.includes("Ctrl")), !coarse);
}, { coarse, width: coarse ? 390 : 1180 }));

test("on a phone the chosen Settings page is in view", () => fixture(async (page) => {
  await page.evaluate(() => {
    for (const id of ["account", "models", "computers", "appearance", "updates"]) window.ark.setting({ id, title: `The ${id} page`, render(el) { el.textContent = id; } });
    window.ark.openSettings("skills");
  });
  const inView = () => page.waitForFunction(() => {
    const list = document.querySelector(".settings-list"), on = list?.querySelector('[aria-current="true"]');
    if (!on) return false;
    const row = list.getBoundingClientRect(), at = on.getBoundingClientRect();
    return at.left >= row.left - 1 && at.right <= row.right + 1;
  });
  await inView();
  // Opening it again, or news from the runtime, draws the row of pages again.
  await page.evaluate(() => { window.ark.setting({ id: "late", title: "A page added late", render() {} }); window.ark.openSettings("skills"); });
  await page.locator('.settings-list [data-page="late"]').waitFor({ state: "attached" });
  await page.waitForTimeout(200);
  await inView();
}, { width: 390, coarse: true }));

for (const inDialog of [false, true]) test(`a shared list picks by keyboard${inDialog ? " inside a dialog" : ""}`, () => fixture(async (page) => {
  await page.evaluate(async (inDialog) => {
    const { pick } = await import("/js/pick.js");
    const host = document.body.appendChild(document.createElement(inDialog ? "dialog" : "div"));
    host.style.cssText = "position:fixed;inset:40px;z-index:99";
    const made = pick("Repeat", [["d", "Daily"], ["w", "Weekly"], ["m", "Monthly"]], "w", { onchange: () => { window.changed = made.value; } });
    host.append(made);
    if (inDialog) host.showModal();
  }, inDialog);
  const button = page.getByRole("button", { name: "Repeat: Weekly" });
  await button.focus();
  await page.keyboard.press("Enter");
  assert.equal(await page.evaluate(() => document.activeElement.textContent.trim()), "Weekly", "starts on the one chosen");
  await page.keyboard.press("m");
  await page.keyboard.press("Enter");
  await page.getByRole("button", { name: "Repeat: Monthly" }).waitFor();
  assert.equal(await page.evaluate(() => window.changed), "m");
}));

test("a question before a change is the window's dialog, and starts on Cancel", () => fixture(async (page) => {
  const open = () => page.evaluate(async () => {
    const { ask } = await import("/js/ask.js");
    window.answer = undefined;
    void ask({ title: "Copy?", line: "It takes a while.", ok: "Copy" }).then((yes) => { window.answer = yes; });
  });
  for (const [press, expected] of [["Enter", false], ["Escape", false]]) {
    await open();
    await page.getByRole("dialog", { name: "Copy?" }).waitFor();
    await page.keyboard.press(press);
    await page.waitForFunction((expected) => window.answer === expected, expected);
  }
  await open();
  await page.getByRole("button", { name: "Copy", exact: true }).click();
  await page.waitForFunction(() => window.answer === true);
}));

test("a click on work that has a chat opens that chat, and none of the details", () => fixture(async (page) => {
  await page.evaluate(() => window.ark.openPanel("board", { board: "bd" }));
  await page.locator(".bd-card", { hasText: "Write the post" }).click();
  await page.waitForFunction(() => window.opened.at(-1)?.conversation === "chat-post");
  assert.equal(await page.evaluate(() => window.opened.at(-1).name), "Writer");
  assert.equal(await page.locator(".bd-detail .bd-panel").count(), 0);
}, { agents: agentRows(8), board: { boards: [{ id: "bd", goal: "Launch" }], items: [{ id: "w1", board: "bd", project: "a", title: "Write the post", state: "doing", owner: "Writer", tasks: ["t1"], conversation: "own", log: [] }], tasks: { t1: { id: "t1", owner: "Writer", state: "running", thread: "chat-post" } }, agents: [{ name: "Writer", role: "writing" }] } }));

const renamed = [{ id: "chat-a", title: "First draft", turns: 2, updated_at: iso(0), project: "a", project_name: "Notes" }];
test("a chat renamed elsewhere shows at once; what agents do does not read ARK's chats again", () => fixture(async (page, { calls, emit }) => {
  const list = page.locator("#agents");
  await list.getByText("First draft").waitFor();
  renamed[0].title = "Weekly plan";
  await emit({ kind: "sessions", session: "chat-a" });
  await list.getByText("Weekly plan").waitFor();
  await page.waitForTimeout(400);
  const reads = () => calls.filter((call) => call.method === "sessions" && call.params.general).length;
  const before = reads();
  for (let i = 0; i < 5; i++) {
    await emit({ kind: "sessions", session: "agent:a:mia" });
    await emit({ kind: "orch", event: { type: "task_progress" } });
    await page.waitForTimeout(300);
  }
  assert.equal(reads() - before, 0);
  await emit({ kind: "approval", id: "q-a", session: "chat-a", request: { action: "send_mail", summary: "Send the plan", risk: "external_effect", input: {}, class: "mail", preview: "" } });
  await list.locator('.agent-live-state[data-state="asking"]').waitFor();
  await emit({ kind: "approval_closed", id: "q-a" });
  await list.locator('.agent-live-state[data-state="asking"]').waitFor({ state: "detached" });
}, { general: renamed }));

// One delete and one change for a ticket, wherever it is shown.
const ticket = (owner = "user") => boardOf([{ id: "w-1", title: "Call the bank", owner }]);
const openBoard = async (page) => {
  await page.evaluate(() => window.ark.openPanel("board", { board: "list" }));
  await page.locator(".bd-card", { hasText: "Call the bank" }).waitFor();
};
const DELETES = {
  "its card": async (page) => {
    await openBoard(page);
    await page.locator(".bd-card", { hasText: "Call the bank" }).focus();
    await page.keyboard.press("Backspace");
  },
  "its panel on the board": async (page) => {
    await openBoard(page);
    await page.locator(".bd-card", { hasText: "Call the bank" }).click();
    await page.getByRole("button", { name: "More work actions" }).click();
    await page.locator(".bd-p-delete").click();
  },
  "its panel in Tasks": async (page) => {
    await openSchedules(page);
    await openTask(page, "Call the bank");
    await more(page, "Delete");
  },
};
for (const [from, remove] of Object.entries(DELETES)) {
  const data = ticket();
  test(`a task deleted from ${from} can be undone`, () => fixture(async (page, { control }) => {
    control.boards = data;
    await remove(page);
    await page.locator("#toast button", { hasText: "Undo" }).click();
    await page.waitForTimeout(300);
    assert.deepEqual((control.boardCalls || []).filter((c) => c.op === "remove"), []);
  }, { board: data.a, scheds: {} }));
  const closed = ticket();
  test(`a task deleted from ${from} stays deleted when the page closes during the Undo`, () => fixture(async (page, { control }) => {
    control.boards = closed;
    await remove(page);
    await page.locator("#toast button", { hasText: "Undo" }).waitFor({ timeout: 1000 }).catch(() => {});
    await page.reload();
    assert.ok(await boardCall(page, control, (c) => c.op === "remove"), "the delete was sent");
  }, { board: closed.a, scheds: {} }));
}

test("a task on the board of a chat's computer, with no agent of this folder there, is changed and deleted there", () => {
  const far = ticket().a;
  return fixture(async (page, { control }) => {
    control.boards = { a: { boards: [], items: [], tasks: {} }, "laptop/a": far };
    await page.evaluate(() => window.ark.call("open_session", { id: "held-1" }));
    await page.waitForFunction(() => window.ark.summary().session.id === "held-1");
    await openBoard(page);
    await page.locator(".bd-card", { hasText: "Call the bank" }).click();
    await page.getByRole("button", { name: /^Status:/ }).click();
    await page.locator(".popover.open [role=menuitemradio]", { hasText: "In progress" }).click();
    const changed = await boardCall(page, control, (c) => c.op === "change");
    assert.deepEqual([changed?.project, changed?.input.change.state], ["laptop/a", "doing"]);
    await page.getByRole("button", { name: "More work actions" }).click();
    await page.locator(".bd-p-delete").click();
    await page.locator("#toast button", { hasText: "Undo" }).waitFor();
    await page.reload();
    assert.equal((await boardCall(page, control, (c) => c.op === "remove"))?.project, "laptop/a");
  }, { board: far, held: { "held-1": { runtime: "laptop", project: "a" } } });
});

test("a task given to You on another computer's board comes to this computer", () => {
  const far = ticket("Scout").a;
  return fixture(async (page, { control }) => {
    control.boards = { a: { boards: [], items: [], tasks: {} }, "laptop/a": far };
    await page.evaluate(() => window.ark.call("open_session", { id: "held-1" }));
    await page.waitForFunction(() => window.ark.summary().session.id === "held-1");
    await openBoard(page);
    await page.locator(".bd-card", { hasText: "Call the bank" }).click();
    await page.getByRole("button", { name: /^Assigned to:/ }).click();
    await page.locator(".popover.open [role=menuitemradio]", { hasText: "You" }).click();
    assert.ok(await boardCall(page, control, (c) => c.op === "add" && c.project === "a"), "made here");
    assert.ok(await boardCall(page, control, (c) => c.op === "remove" && c.project === "laptop/a"), "gone there");
  }, { board: far, held: { "held-1": { runtime: "laptop", project: "a" } }, agents: [...agentRows(3), { project: "a", project_name: "Folder A", name: "Scout", title: "", role: "", state: "idle", asking: false, running: [], updated_ms: now, preview: "", program: false, place: "laptop", online: true, session: "held-1" }] });
});

for (const width of [1180, 390]) test(`a row says its agent waits for a command, and for how long, at ${width}`, async () => {
  const waiting = { words: "Waiting for a command", since_ms: Date.now() - 4 * 60_000 - 5000 };
  const team = agentRows(12, { working: ["Ops"] }).map((row) => (row.name === "Ops" ? { ...row, waiting } : row));
  await fixture(async (page) => {
    if (width === 390) {
      await page.locator("#reveal-sidebar").click();
      await page.locator('.app[data-drawer="open"]').waitFor();
    }
    const row = page.locator('#agents .agent-item[data-kind="row"]', { hasText: "Ops" });
    await row.scrollIntoViewIfNeeded();
    if (shots) {
      await mkdir(shots, { recursive: true });
      await page.mouse.move(0, 0);
      for (const theme of ["dark", "light"]) {
        await page.evaluate((mode) => window.arkTheme.setMode(mode), theme);
        await page.waitForTimeout(300);
        await page.screenshot({ path: resolve(shots, `sidebar-waiting-${width}-${theme}.png`), animations: "disabled" });
      }
    }
    assert.equal(await row.locator(".agent-sub").textContent(), "Waiting for a command, 4 min");
    assert.equal(await row.locator(".agent-sub").evaluate((el) => el.scrollWidth - el.clientWidth), 0, "the minutes are not cut off");
    // The minutes move in place: the same element, and no new list.
    await row.locator("[data-wait-since]").evaluate((el) => { window.kept = el; el.dataset.waitSince -= 60_000; });
    await page.waitForFunction(() => window.kept.isConnected && window.kept.textContent === "Waiting for a command, 5 min", null, { timeout: 8000 });
  }, { width, coarse: width === 390, agents: team });
});

// A card whose run has no chat to go to opens in the board's place.
test("a ticket on a chat's board says until when a limited task waits", () => fixture(async (page) => {
  await page.evaluate(() => window.ark.openPanel("board", { board: "bd" }));
  await page.locator(".bd-card", { hasText: "Sort the orders" }).click();
  const said = page.locator(".bd-detail .bd-panel .bd-p-busy");
  await said.waitFor();
  assert.equal(await said.textContent(), "Waiting for Claude, until 03:20");
}, { board: { boards: [{ id: "bd", goal: "Week" }], items: [{ id: "w1", board: "bd", title: "Sort the orders", state: "doing", tasks: ["t1"] }], tasks: { t1: { state: "queued", waits: "Waiting for Claude, until 03:20", view: { ended: false, working: false }, outputs: [] } }, agents: [] } }));

test("the recent chats are read ahead when idle, and a row's under the pointer or the keyboard; none on another computer", () => {
  const agents = agentRows(4);
  agents.find((row) => row.name === "Scout").place = "studio";
  return fixture(async (page) => {
    await page.evaluate(async () => {
      const { registry } = await import("/js/ext.js");
      window.ahead = [];
      [...registry.views.values()].find((view) => view.agentConversation).readAhead = async ({ location, name, conversation }) => { window.ahead.push(`${location.project}:${name}:${conversation || ""}`); };
    });
    const asked = () => page.evaluate(() => window.ahead.splice(0));
    await page.waitForFunction(() => window.ahead.length === 2, null, { timeout: 5000 });
    assert.deepEqual(await asked(), ["a:Mia:", "b:Writer:"]);
    await agent(page, "c", "Editor").hover();
    await page.waitForTimeout(400);
    assert.deepEqual(await asked(), ["c:Editor:"]);
    await agent(page, "b", "Writer").focus();
    await page.waitForTimeout(400);
    assert.deepEqual(await asked(), ["b:Writer:"]);
    await agent(page, "d", "Scout").hover();
    await page.waitForTimeout(400);
    assert.deepEqual(await asked(), []);
    assert.deepEqual(await page.evaluate(() => window.opened), [], "nothing was opened");
  }, { agents });
});
