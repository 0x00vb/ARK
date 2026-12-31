// The shared approval card when a call lists what it changes (ADR 0175): one row per agent, no
// key default but Not now, Escape answered only from inside the card, and the quiet line with
// Undo that the change leaves. Light and dark pictures of the card go to `ARK_UI_SHOTS`.
import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";

import { webkit } from "./browser.mjs";
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
const types = { ".js": "text/javascript", ".css": "text/css", ".html": "text/html" };
let browser;
let server;
let base;

// The answers as ark-interact gives them for a request that lists what it changes.
const CHOICES = [
  { label: "Allow", decision: "allow_once" },
  { label: "Not now", decision: "deny", safe_default: true },
];
const PLAIN = [
  { label: "Allow", decision: "allow_once" },
  { label: "Not now", decision: "deny" },
  { label: "Always allow this", decision: "allow_always" },
];
const row = (agent, chats, extra = {}) => ({ agent, look: "", chats, ...extra });
const change = (title, before = "Ask first", after = "Auto") => ({ title, before, after });
const FIVE = ["redagro-cmo", "redagro-ceo", "redagro-sales", "redagro-marketing", "redagro-engineer"]
  .map((name, n) => row(name, n === 1 ? [change("General"), change("Weekly plan"), change("Launch")] : [change("General")]));
const MANY = Array.from({ length: 12 }, (_, n) => row(`redagro-bot-with-a-rather-long-name-${n}`, [change("General")]));

const page_html = `<!doctype html><link rel="stylesheet" href="/app.css">
<style>html, body { height: 100%; margin: 0; } .app { position: relative; height: 100%; display: flex; flex-direction: column; } .chat-surface { flex: 1; display: flex; flex-direction: column; min-height: 0; } .scroller { flex: 1; overflow: auto; }</style>
<div class="app" id="app"><div id="leaf" style="flex:1;display:flex;flex-direction:column;min-height:0"></div></div>
<script type="module">
import { createChatSurface } from "/js/chat-surface.js";
import { Thread, approvalCard } from "/js/conversation.js";
import { agentChangeLine } from "/js/agent-change.js";
import { registry } from "/js/ext.js";
// A window fixture answers what the page asks at open, sections and agents included.
const calls = [];
const api = {
  call: async (method, params) => {
    calls.push({ method, params });
    if (method === "folder_sections") return { sections: [], offers: [] };
    if (method === "agents") return [];
    if (method === "agent_change_undo") return window.undoAnswer(params);
    if (method === "agent_change_state") return window.stateAnswer(params);
    return {};
  },
  toast: (text) => window.toasts.push(text), on() { return () => {}; }, openFile() {}, popover() {}, ready() {},
  summary: () => ({ session: { id: "s" }, location: { runtime: "fixture", project: "p", session: "s" } }),
};
window.calls = calls;
window.toasts = [];
window.decided = [];
window.undoAnswer = () => ({ agents: ["redagro-cmo"], left: [] });
window.stateAnswer = () => ({ changed: [], back: [] });
const s = createChatSurface({ kind: "primary" });
document.getElementById("leaf").append(s.surface);
const thread = new Thread(s.threadEl, s.scroller, api);
thread.begin("zzchange");
let next = 0;
window.ask = ({ items, choices, line = "Put 5 agents in Auto", agent = "Alfred" }) => {
  const id = "q" + ++next;
  thread.approval({ id, request: { action: "agents.permissions", agent, items }, title: agent + " wants to:", line, choices },
    (id, d) => window.decided.push([id, d]));
  return id;
};
window.line = (output) => { const box = document.createElement("div"); s.threadEl.append(box); box.append(agentChangeLine(output, api)); return box; };
// A stored turn whose one call has a renderer that throws.
window.boom = () => {
  registry.toolRenderers.push({ match: (action) => action === "x.boom", renderInline() { throw new Error("boom detail"); } });
  const turn = thread.storedTurnView({ key: "k", input: "hi", activity: [
    { kind: "tool", label: "Boom", call: "c1", action: "x.boom" },
    { kind: "result", label: "done", call: "c1", action: "x.boom", tone: "muted" },
  ] });
  s.threadEl.append(turn.el);
};
// A stored turn drawn the way an app's view draws one: its call is read through inspect, which
// is given the turn, and the line comes of what that returns.
window.keyed = () => {
  window.inspected = [];
  const view = new Thread(s.threadEl, s.scroller, api, { inspect: async (turn) => {
    window.inspected.push(turn.key);
    return { invocation: { output: { change: "ac-1", agents: ["Dog Bot"], left: [] } } };
  } });
  const turn = view.storedTurnView({ key: "k1", input: "hi", activity: [
    { kind: "tool", label: "Change", call: "c1", action: "agents.permissions" },
    { kind: "result", label: "done", call: "c1", action: "agents.permissions", tone: "muted" },
  ] });
  s.threadEl.append(turn.el);
};
window.theme = (name) => { document.documentElement.dataset.theme = name; };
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

async function open(viewport = { width: 900, height: 700 }) {
  const context = await browser.newContext({ viewport });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  return { context, page, errors };
}

const ask = (page, args) => page.evaluate((a) => window.ask(a), args);
const active = (page) => page.evaluate(() => document.activeElement?.closest("button")?.textContent?.replace(/\s+/g, " ").trim() || document.activeElement?.className || document.activeElement?.tagName);

async function shot(page, name) {
  const dir = process.env.ARK_UI_SHOTS;
  if (dir) await page.locator(".approval").first().screenshot({ path: `${dir}/${name}.png` });
}

test("a card that lists what it changes puts focus on Not now and gives Allow no key default", async () => {
  const { context, page, errors } = await open();
  await ask(page, { items: FIVE, choices: CHOICES });
  await page.waitForFunction(() => document.activeElement?.dataset?.decision === "deny");
  assert.equal(await active(page), "Not now");
  assert.equal(await page.locator(".approval .approval-always").count(), 0, "no Always");
  assert.equal(await page.locator(".approval .approval-item").count(), 5);
  assert.equal(await page.locator(".approval").getAttribute("role"), "group");
  // Enter acts on the focused button: Not now.
  await page.keyboard.press("Enter");
  assert.deepEqual(await page.evaluate(() => window.decided), [["q1", "deny"]]);
  assert.deepEqual(errors, []);
  await context.close();
});

test("the person's own card with a safe default hints Not now and not Allow, and today's hints stay", async () => {
  const { context, page, errors } = await open();
  await ask(page, { items: FIVE, choices: CHOICES, agent: null });
  const hints = (id, decision) => page.locator(`.approval[data-id="${id}"] [data-decision="${decision}"] kbd`).allInnerTexts();
  assert.deepEqual(await hints("q1", "allow_once"), [], "no return key on Allow");
  assert.deepEqual(await hints("q1", "deny"), ["esc"]);
  await ask(page, { items: [], choices: PLAIN, agent: null, line: "Save it" });
  assert.deepEqual(await hints("q2", "allow_once"), ["↩"]);
  assert.deepEqual(errors, []);
  await context.close();
});

test("a card without a safe default keeps today's focus on Allow", async () => {
  const { context, page, errors } = await open();
  await ask(page, { items: [], choices: PLAIN, line: "Save spanish.docx" });
  await page.waitForFunction(() => document.activeElement?.classList.contains("btn"));
  assert.match(await active(page), /^Allow/);
  assert.equal(await page.locator('.approval [data-decision="allow_once"] kbd').count(), 0, "an agent's card has no hint");
  assert.equal(await page.locator(".approval .approval-list").count(), 0);
  assert.deepEqual(errors, []);
  await context.close();
});

test("Escape in the composer leaves the card waiting", async () => {
  const { context, page, errors } = await open();
  await ask(page, { items: FIVE, choices: CHOICES });
  // A new card takes the keys in the frame after it came; the person clicks the box after that.
  await page.waitForFunction(() => document.activeElement?.dataset?.decision === "deny");
  await page.locator("form.composer textarea").focus();
  await page.keyboard.press("Escape");
  await page.waitForTimeout(250);
  assert.deepEqual(await page.evaluate(() => window.decided), []);
  assert.equal(await page.locator(".approval.decided").count(), 0);
  assert.deepEqual(errors, []);
  await context.close();
});

test("with two cards, Escape answers only the one that holds the focus", async () => {
  const { context, page, errors } = await open();
  await ask(page, { items: FIVE, choices: CHOICES });
  await ask(page, { items: [FIVE[0]], choices: CHOICES, line: "Put redagro-cmo in Auto" });
  await page.locator('.approval[data-id="q1"] .approval-list').focus();
  await page.keyboard.press("Escape");
  assert.deepEqual(await page.evaluate(() => window.decided), [["q1", "deny"]]);
  assert.equal(await page.locator('.approval[data-id="q2"].decided').count(), 0, "the other waits");
  // From a button of the second card too.
  await page.locator('.approval[data-id="q2"] [data-decision="allow_once"]').focus();
  await page.keyboard.press("Escape");
  assert.deepEqual(await page.evaluate(() => window.decided), [["q1", "deny"], ["q2", "deny"]]);
  assert.deepEqual(errors, []);
  await context.close();
});

test("a question that arrives never takes the keys from a card that has them", async () => {
  const { context, page, errors } = await open();
  // The frames in which cards take the keys are held, so they run after the person is in the first.
  await page.evaluate(() => {
    const frame = window.requestAnimationFrame.bind(window);
    const held = [];
    window.requestAnimationFrame = (run) => held.push(run);
    window.release = () => { window.requestAnimationFrame = frame; for (const run of held.splice(0)) run(); };
  });
  await ask(page, { items: FIVE, choices: CHOICES });
  await ask(page, { items: [FIVE[0]], choices: CHOICES, line: "Put redagro-cmo in Auto" });
  await page.locator('.approval[data-id="q1"] .approval-list').focus();
  await page.evaluate(() => window.release());
  await page.keyboard.press("Escape");
  assert.deepEqual(await page.evaluate(() => window.decided), [["q1", "deny"]]);
  assert.deepEqual(errors, []);
  await context.close();
});

test("Not now leaves one quiet line and the keys go back to the composer", async () => {
  const { context, page, errors } = await open();
  await ask(page, { items: FIVE, choices: CHOICES });
  await page.locator('.approval [data-decision="deny"]').click();
  assert.equal(await page.locator(".not-changed").innerText(), "Not changed");
  assert.equal(await page.evaluate(() => document.activeElement?.tagName), "TEXTAREA");
  await ask(page, { items: [], choices: PLAIN, line: "Save it" });
  await page.locator('.approval[data-id="q2"] [data-decision="deny"]').click();
  assert.equal(await page.locator(".not-changed").count(), 1, "an ordinary card leaves no line");
  assert.deepEqual(errors, []);
  await context.close();
});

test("an answer that did not reach the runtime gives the card back with one line", async () => {
  const { context, page, errors } = await open();
  await ask(page, { items: FIVE, choices: CHOICES });
  await page.locator('.approval [data-decision="allow_once"]').click();
  assert.equal(await page.locator(".approval.decided").count(), 1);
  await page.evaluate(() => document.querySelector(".approval").restore());
  assert.equal(await page.locator(".approval.decided").count(), 0);
  assert.equal(await page.locator(".approval-unsent").innerText(), "Not sent. Try again.");
  assert.equal(await page.locator('.approval [data-decision="allow_once"]').isEnabled(), true);
  assert.deepEqual(errors, []);
  await context.close();
});

test("rows name the agent, the computer and each chat that changes, and say why a row cannot", async () => {
  const { context, page, errors } = await open();
  await ask(page, {
    items: [
      row("redagro-cmo", [change("General"), change("Weekly plan", "Auto", "Plan")]),
      row("redagro-ceo", [change("Permissions", "Ask first", "Auto")], { place: "macbook" }),
      row("redagro-sales", [], { place: "macbook", note: "Ask from a chat on macbook" }),
      row("redagro-ops", [change("General")], { more: 12 }),
    ],
    choices: CHOICES,
  });
  const rows = page.locator(".approval-item");
  assert.equal(await rows.count(), 4);
  assert.match(await rows.nth(0).innerText(), /General\s*Ask first → Auto[\s\S]*Weekly plan\s*Auto → Plan/);
  assert.match(await rows.nth(1).innerText(), /redagro-ceo\s*· macbook\s*Permissions\s*Ask first → Auto/);
  assert.equal(await rows.nth(2).getAttribute("data-unsendable"), "");
  assert.match(await rows.nth(2).innerText(), /Ask from a chat on macbook/);
  assert.match(await rows.nth(3).innerText(), /and 12 more chats/);
  assert.equal(await rows.nth(0).getAttribute("aria-label"), "redagro-cmo, General, Ask first to Auto, Weekly plan, Auto to Plan");
  assert.deepEqual(errors, []);
  await context.close();
});

test("an agent on another computer lists its chats with only the new mode, and a row that cannot be sent says why", async () => {
  const { context, page, errors } = await open({ width: 520, height: 700 });
  const far = (title) => ({ title, before: "", after: "Ask first" });
  await ask(page, {
    items: [
      row("redagro-ceo", [far("General"), far("Weekly plan")], { place: "macbook" }),
      row("redagro-ops", Array.from({ length: 20 }, (_, n) => far(`Chat ${n}`)), { place: "macbook", more: 7 }),
      row("redagro-sales", [], { place: "macbook", note: "macbook is away" }),
      row("redagro-bot", [], { place: "macbook", note: "macbook needs an update" }),
      row("redagro-cmo", [], { place: "macbook", note: "Open it once to see its chats" }),
      row("redagro-data", [], { place: "macbook", note: "Ask from a chat on macbook" }),
    ],
    choices: CHOICES,
    line: "Put 2 agents in Ask first",
  });
  const rows = page.locator(".approval-item");
  assert.equal(await rows.count(), 6);
  assert.match(await rows.nth(0).innerText(), /redagro-ceo\s*· macbook[\s\S]*General\s*→ Ask first[\s\S]*Weekly plan\s*→ Ask first/);
  assert.equal(await rows.nth(0).getAttribute("aria-label"), "redagro-ceo · macbook, General, to Ask first, Weekly plan, to Ask first");
  assert.match(await rows.nth(1).innerText(), /and 7 more chats/);
  assert.equal(await rows.nth(0).getAttribute("data-unsendable"), null);
  for (const [n, reason] of [[2, "macbook is away"], [3, "macbook needs an update"], [4, "Open it once to see its chats"], [5, "Ask from a chat on macbook"]]) {
    assert.equal(await rows.nth(n).getAttribute("data-unsendable"), "", reason);
    assert.match(await rows.nth(n).innerText(), new RegExp(reason));
  }
  assert.deepEqual(errors, []);
  await context.close();
});

test("the line for agents on another computer says what was set there, has no Undo, and names what failed in words to act on", async () => {
  const { context, page, errors } = await open();
  const far = [{ agent: "redagro-ceo", place: "macbook", chats: ["General", "Weekly plan"], not_changed: [] }];
  const text = async (output) => {
    const n = await page.evaluate((o) => document.querySelectorAll(".agent-change").length + (window.line(o), 0), output);
    const line = page.locator(".agent-change").nth(n);
    return { words: await line.innerText(), undo: await line.locator("button:visible").count() };
  };
  assert.deepEqual(await text({ change: null, agents: [], far, left: [] }), { words: "Set redagro-ceo to Ask first on macbook: redagro-ceo (General, Weekly plan).", undo: 0 });
  assert.deepEqual(
    await text({ change: null, agents: [], far: [{ ...far[0], chats: ["General"], not_changed: ["Billing"] }], left: [] }),
    { words: "Set redagro-ceo to Ask first on macbook: redagro-ceo (General). Not changed on macbook: redagro-ceo (Billing).", undo: 0 },
  );
  assert.deepEqual(
    await text({ change: "ac-1", agents: ["a", "b", "c", "d"], far: [], left: [{ agent: "redagro-ceo", kind: "no_answer", place: "macbook" }] }),
    { words: "Changed 4 agents. Undo macbook did not answer, redagro-ceo not changed.", undo: 1 },
  );
  assert.deepEqual(
    await text({ change: null, agents: [], far: [], left: [{ agent: "redagro-ceo", kind: "clock", place: "macbook" }] }),
    { words: "Not changed. macbook's clock is off, redagro-ceo not changed. Set the time on both computers.", undo: 0 },
  );
  assert.deepEqual(
    await text({ change: null, agents: [], far: [], left: [{ agent: "redagro-ceo", kind: "not_changed", place: "macbook" }] }),
    { words: "Not changed. redagro-ceo not changed on macbook.", undo: 0 },
  );
  assert.deepEqual(
    await text({ change: null, agents: [], far: [], left: [{ agent: "redagro-ceo", kind: "unknown", place: "macbook" }] }),
    { words: "Not changed. macbook did not answer, redagro-ceo may not have changed.", undo: 0 },
  );
  const two = [{ agent: "a", place: "macbook", chats: ["General"], not_changed: [] }, { agent: "b", place: "macbook", chats: ["Chat"], not_changed: [] }];
  assert.deepEqual(
    await text({ change: "ac-2", agents: ["pal"], far: two, left: [] }),
    { words: "Changed pal. Undo Set 2 agents to Ask first on macbook: a (General), b (Chat).", undo: 1 },
    "Undo comes after what this computer changed and before the far sentence",
  );
  assert.deepEqual(errors, []);
  await context.close();
});

test("four agents show in full before the list scrolls", async () => {
  const { context, page, errors } = await open({ width: 900, height: 800 });
  await ask(page, { items: FIVE.map((r) => ({ ...r, chats: [change("Hola, respondé solo: hola")] })), choices: CHOICES });
  await page.waitForFunction(() => document.querySelector(".approval-list")?.hasAttribute("data-more"));
  const m = await page.evaluate(() => {
    const list = document.querySelector(".approval-list").getBoundingClientRect();
    const rows = [...document.querySelectorAll(".approval-item")].map((r) => r.getBoundingClientRect());
    return { fourth: rows[3].bottom <= list.bottom + 1, fifth: rows[4].bottom > list.bottom };
  });
  assert.deepEqual(m, { fourth: true, fifth: true });
  assert.deepEqual(errors, []);
  await context.close();
});

test("a row says the title the person gave and draws the face of the agent's name, as the sidebar does", async () => {
  const { context, page, errors } = await open();
  await ask(page, { items: [{ ...row("zeta-bot", [change("General")]), title: "Alpha Bot" }], choices: CHOICES });
  assert.match(await page.locator(".approval-item-name").innerText(), /^Alpha Bot/);
  assert.equal(await page.locator(".approval-item .agent-face").first().innerText(), "Z");
  assert.match(await page.locator(".approval-item").getAttribute("aria-label"), /^Alpha Bot, /);
  assert.deepEqual(errors, []);
  await context.close();
});

test("a stored turn reads its call with its own key, so the Undo line is drawn", async () => {
  const { context, page, errors } = await open();
  await page.evaluate(() => window.keyed());
  await page.locator(".agent-change").waitFor();
  assert.equal(await page.locator(".agent-change").innerText(), "Changed Dog Bot. Undo");
  assert.deepEqual(await page.evaluate(() => window.inspected), ["k1"]);
  assert.deepEqual(errors, []);
  await context.close();
});

test("a renderer that fails draws one plain line with Retry, and the cause goes to the console", async () => {
  const { context, page, errors } = await open();
  const logged = [];
  page.on("console", (m) => { if (m.type() === "error") logged.push(m.text()); });
  await page.evaluate(() => window.boom());
  const box = page.locator(".turn-result");
  await box.getByRole("button", { name: "Retry" }).waitFor();
  assert.match(await box.innerText(), /^Could not show this\.\s*Retry$/);
  assert.equal(logged.length, 1, logged.join("\n"));
  assert.match(logged[0], /ark: could not draw/);
  assert.match(logged[0], /x\.boom/);
  await box.getByRole("button", { name: "Retry" }).click();
  await page.waitForFunction(() => document.querySelector(".turn-result")?.innerText.startsWith("Could not show this."));
  assert.match(await box.innerText(), /^Could not show this\.\s*Retry$/);
  assert.ok(!/boom/.test(await box.innerText()), "no error text for the person");
  assert.deepEqual(errors, []);
  await context.close();
});

test("twelve agents scroll inside the card, never the window, and long names stay on one line", async () => {
  const { context, page, errors } = await open({ width: 360, height: 640 });
  await ask(page, { items: MANY, choices: CHOICES, line: "Put 12 agents in Auto" });
  await page.waitForFunction(() => document.querySelector(".approval-list")?.hasAttribute("data-more"));
  const m = await page.evaluate(() => {
    const list = document.querySelector(".approval-list");
    const card = document.querySelector(".approval");
    const name = document.querySelector(".approval-item-name");
    return {
      scrolls: list.scrollHeight > list.clientHeight, height: list.clientHeight, more: list.hasAttribute("data-more"),
      page: document.scrollingElement.scrollHeight <= document.scrollingElement.clientHeight,
      wide: card.scrollWidth <= card.clientWidth, one: name.getBoundingClientRect().height < 24,
      title: document.querySelector(".approval-item").title,
    };
  });
  assert.ok(m.scrolls && m.height <= 252 && m.more, JSON.stringify(m));
  assert.ok(m.page && m.wide && m.one, JSON.stringify(m));
  assert.match(m.title, /redagro-bot-with-a-rather-long-name-0/);
  // The list takes the keys that scroll it.
  await page.locator(".approval-list").focus();
  await page.keyboard.press("PageDown");
  await page.waitForFunction(() => document.querySelector(".approval-list").scrollTop > 0);
  assert.deepEqual(errors, []);
  await context.close();
});

test("the card in light and in dark", async () => {
  const { context, page, errors } = await open({ width: 520, height: 700 });
  await ask(page, { items: FIVE, choices: CHOICES });
  await page.waitForTimeout(350);
  await shot(page, "approval-agents-light");
  const light = await page.evaluate(() => getComputedStyle(document.querySelector(".approval-list")).backgroundColor);
  await page.evaluate(() => window.theme("dark"));
  await page.waitForTimeout(100);
  await shot(page, "approval-agents-dark");
  const dark = await page.evaluate(() => getComputedStyle(document.querySelector(".approval-list")).backgroundColor);
  assert.notEqual(light, dark, "the list follows the theme");
  assert.deepEqual(errors, []);
  await context.close();
});

// The choices ark-interact gives a short command, and one written for one time.
test("a one-off command's card has two answers, in light and in dark", async () => {
  const short = "npm run dev";
  const long = "cd web && npm install\nnode -e 'console.log(require(\"./package.json\").version)'\ngit status --short | head -20";
  const always = { label: "Always allow this command", decision: "allow_always" };
  for (const theme of ["light", "dark"]) {
    for (const [name, line, choices] of [["short", short, [...CHOICES, always]], ["long", long, CHOICES]]) {
      const { context, page, errors } = await open({ width: 520, height: 700 });
      await page.evaluate((t) => window.theme(t), theme);
      await ask(page, { items: [], choices, line });
      await page.waitForTimeout(350);
      assert.equal(await page.locator(".approval [data-decision]").count(), choices.length);
      assert.equal(await page.locator(".approval .approval-always").count(), choices.length - 2, name);
      await shot(page, `command-${name}-${theme}`);
      assert.deepEqual(errors, []);
      await context.close();
    }
  }
});

test("the line the change leaves has Undo, then Redo for a few seconds, and names what was left", async () => {
  const { context, page, errors } = await open();
  const output = { change: "ac-1", agents: ["redagro-cmo", "redagro-ceo"], left: [{ agent: "redagro-sales", kind: "changed", why: "x" }] };
  await page.evaluate((o) => window.line(o), output);
  const line = page.locator(".agent-change");
  assert.equal(await line.innerText(), "Changed 2 agents. Undo redagro-sales was changed since.");
  await line.getByRole("button", { name: "Undo" }).click();
  await page.waitForFunction(() => document.querySelector(".agent-change button").textContent === "Redo");
  assert.equal(await line.innerText(), "Put back redagro-cmo. Redo");
  assert.deepEqual(await page.evaluate(() => window.calls.filter((c) => c.method === "agent_change_undo").map((c) => c.params)), [{ change: "ac-1", redo: false }]);
  await line.getByRole("button", { name: "Redo" }).click();
  await page.waitForFunction(() => document.querySelector(".agent-change button").textContent === "Undo");
  // A value changed again since: left and named.
  await page.evaluate(() => { window.undoAnswer = () => ({ agents: [], left: [{ agent: "redagro-cmo", kind: "changed" }, { agent: "redagro-ceo", kind: "moved", place: "macbook" }] }); });
  await line.getByRole("button", { name: "Undo" }).click();
  await page.waitForFunction(() => /Nothing was put back/.test(document.querySelector(".agent-change").innerText));
  assert.equal(await line.innerText(), "Nothing was put back. redagro-cmo was changed since, left as is. redagro-ceo is on macbook now.");
  assert.deepEqual(errors, []);
  await context.close();
});

test("a line drawn again after Undo says what was put back, and Undo reads as something to press", async () => {
  const { context, page, errors } = await open();
  await page.evaluate(() => window.line({ change: "ac-1", agents: ["redagro-cmo"], left: [] }));
  const undo = page.locator(".agent-change button");
  const look = (el) => { const s = getComputedStyle(el); return { line: s.textDecorationLine, color: s.color }; };
  const button = await undo.evaluate(look);
  const words = await page.locator(".agent-change span").first().evaluate(look);
  assert.equal(button.line, "underline", "Undo is underlined, as the toast's Undo");
  assert.notEqual(button.color, words.color, "Undo is not the grey of the words beside it");
  // The same call drawn again, after it was put back (a reload): the kept change says so.
  await page.evaluate(() => { window.stateAnswer = () => ({ changed: [], back: ["Redagro CMO", "Redagro CEO"] }); });
  await page.evaluate(() => window.line({ change: "ac-1", agents: ["Redagro CMO", "Redagro CEO"], left: [] }));
  const again = page.locator(".agent-change").last();
  await page.waitForFunction(() => document.querySelectorAll(".agent-change")[1]?.innerText === "Put back 2 agents.");
  assert.equal(await again.locator("button:visible").count(), 0, "nothing to undo once it was put back");
  assert.ok((await page.evaluate(() => window.calls)).some((c) => c.method === "agent_change_state" && c.params.change === "ac-1"));
  assert.deepEqual(errors, []);
  await context.close();
});

test("Undo that fails says so in a toast and keeps Undo", async () => {
  const { context, page, errors } = await open();
  await page.evaluate(() => { window.undoAnswer = () => { throw new Error("gone"); }; });
  await page.evaluate(() => window.line({ change: "ac-1", agents: ["redagro-cmo"], left: [] }));
  await page.locator(".agent-change").getByRole("button", { name: "Undo" }).click();
  await page.waitForFunction(() => window.toasts.length === 1);
  assert.deepEqual(await page.evaluate(() => window.toasts), ["Could not put back the agents"]);
  assert.equal(await page.locator(".agent-change button").innerText(), "Undo");
  assert.equal(await page.locator(".agent-change button").isEnabled(), true);
  assert.deepEqual(errors, []);
  await context.close();
});

test("a change that could not be kept says it cannot be put back, and has no Undo", async () => {
  const { context, page, errors } = await open();
  await page.evaluate(() => window.line({ change: null, agents: ["redagro-cmo"], left: [] }));
  const line = page.locator(".agent-change");
  assert.equal(await line.innerText(), "Changed redagro-cmo. It cannot be put back from here.");
  assert.equal(await line.locator("button:visible").count(), 0);
  assert.deepEqual(errors, []);
  await context.close();
});

test("a Vault card sends what it shows, asks before it replaces, and Cancel only ends the question", async () => {
  const { context, page, errors } = await open();
  await page.evaluate(() => {
    window.ark = { call: async (method, params) => {
      window.calls.push({ method, params });
      if (method === "vault_save") return params.replace ? { id: "vault:1", name: "Shop" } : { replaces: "Shop" };
      return {};
    } };
    const msg = (id) => ({ id, request: { action: "vault.ask", input: { site: "example.com", kind: "login", why: "To post", asked_ms: 1 } } });
    window.vault = async (id) => {
      const { approvalCard } = await import("/js/conversation.js");
      document.getElementById("app").prepend(approvalCard(msg(id), (i, d) => window.decided.push([i, d])));
    };
  });
  await page.evaluate(() => window.vault("v1"));
  const card = page.locator('.vault-card[data-id="v1"]');
  await card.locator('input[aria-label="Password"]').fill("sample");
  await card.getByRole("button", { name: "Save to Vault" }).click();
  await card.getByText("Replaces Shop").waitFor();
  assert.deepEqual(await page.evaluate(() => window.decided), [], "nothing was saved, the question waits");
  await card.getByRole("button", { name: "Replace", exact: true }).click();
  await card.getByText("Saved Shop").waitFor();
  const sent = await page.evaluate(() => window.calls.filter((c) => c.method === "vault_save").map((c) => [c.params.site, c.params.kind, c.params.replace]));
  assert.deepEqual(sent, [["example.com", "login", false], ["example.com", "login", true]]);
  await page.evaluate(() => window.vault("v2"));
  await page.locator('.vault-card[data-id="v2"]').getByRole("button", { name: "Cancel" }).click();
  assert.deepEqual(await page.evaluate(() => window.decided), [["v1", "allow_once"], ["v2", "allow_once"]]);
  assert.deepEqual(errors, []);
  await context.close();
});

test("a yes that started an install says so, then how it ended", async () => {
  const { context, page, errors } = await open();
  const asked = await page.evaluate(async () => {
    const { followInstall } = await import("/js/conversation.js");
    const ends = [{ running: true }, { ok: true, said: "Bun is installed on Mac." }];
    const asked = [];
    const call = async (method, params) => { asked.push([method, params.watch, params.runtime]); return ends.shift(); };
    await followInstall(call, (said) => window.toasts.push(said), {}, "Mac");
    await followInstall(call, (said) => window.toasts.push(said), { installing: "Installing Bun on Mac.", watch: 7 }, "Mac");
    return asked;
  });
  assert.deepEqual(await page.evaluate(() => window.toasts), ["Installing Bun on Mac.", "Bun is installed on Mac."]);
  assert.deepEqual(asked, [["install_outcome", 7, "Mac"], ["install_outcome", 7, "Mac"]]);
  assert.deepEqual(errors, []);
  await context.close();
});
