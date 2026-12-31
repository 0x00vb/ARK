// Now says what each agent did (ADR 0183): what was asked, the start of the answer, its files; reading
// keeps a row and Clear takes it out.

import assert from "node:assert/strict";
import { mkdir, readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { resolve, sep } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { watchErrors } from "./page-errors.mjs";

import { engine } from "./browser.mjs";
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
let browser;
before(async () => { browser = await engine.launch(process.env.ARK_UI_BROWSER ? { channel: "chrome" } : {}); });
after(() => browser?.close());

// Noon today: the rows of "today" stay today whenever the test runs.
const noon = new Date(); noon.setHours(12, 0, 0, 0);
const MIN = 60_000, DAY = 24 * 60 * MIN, at = (min, days = 0) => noon.getTime() - min * MIN - days * DAY;
const agent = (name, title, extra = {}) => ({ project: "a", project_name: "Shop", name, title, role: "", state: "idle", asking: false, running: [], updated_ms: at(0), session: `s-${name}`, preview: "", ...extra });
const agents = [
  agent("mia", "Mia"), agent("leo", "Leo"), agent("ana", "Ana"),
  agent("rex", "Rex", { project: "far", place: "studio", online: true, session: "held-rex", location: { runtime: "fixture", project: "far", session: "held-rex" } }),
];
const REPORT = "## Week 52\n\nSales went **up 12%** against last week. Croissants led, and Saturday was the best day of the month.\n\n| Day | Sales |\n|---|---|\n| Friday | $ 1,204 |\n| Saturday | $ 1,890 |\n\nTwo things need you:\n\n1. Approve the flour order before Thursday.\n2. Say if the shop opens on January 1.";
const item = (id, who, min, title, said, extra = {}, days = 0) => ({
  id: `finished/${id}/1`, kind: "finished", project: "a", task: id, agent: who, who, title, place: "Shop", line: `Done: ${title}`, at_ms: at(min, days),
  ...extra, done: { said, files: [], chat: `c-${id}`, ran_ms: 250_000, seen: false, ...extra.done },
});
const items = () => [
  item("sales", "mia", 5, "Close the week and tell me how sales went", REPORT.slice(0, 180), { done: { files: ["src/totals.py", "reports/week-52.xlsx", "reports/week-52.md"] } }),
  item("bank", "ana", 20, "Match the bank with the sales of December", "missing credential for anthropic", { id: "failed/bank/1", kind: "failed", line: "Did not finish: Match the bank" }),
  item("menu", "leo", 40, "Put the new prices on the website", "The new prices are live. I changed 14 products and left the seasonal ones as they were.", { done: { files: Array.from({ length: 6 }, (_, i) => `site/p${i}.ts`), seen: true, chat: "c-site" } }),
  item("menu0", "leo", 90, "Which products changed price?", "Fourteen: all the breads and the coffee.", { done: { seen: true, chat: "c-site" } }),
  item("ads", "rex", 60, "Three posts for New Year", "I wrote three posts and made a picture for each one.", { runtime: "studio", place: "studio · Shop", project: "p-far", done: { files: ["posts/new-year.png", "posts/posts.md"] } }),
  item("old", "mia", 30, "Answer the supplier", "I wrote to the mill: 200 kg on Monday, same price.", { done: { seen: true } }, 1),
];

async function fixture(run, { width = 1180, coarse = false, list = items(), team = agents, board = () => ({ boards: [], items: [] }), chats = [] } = {}) {
  const calls = [], errors = [], control = { items: list, away: [] };
  let stream;
  const summary = { name: "ARK", tagline: "", model: "mock", grants: [], project: { id: "a", name: "Shop", current: true }, session: { id: "s0", title: "Chat", turns: 1 }, location: { runtime: "fixture", project: "a", session: "s0" }, execution_mode: "auto", execution_mode_revision: 0 };
  const find = (id) => control.items.find((i) => i.id === id);
  const rpc = {
    hello: () => ({ summary, ui: {}, commands: [], seq: 0, working: [], approvals: [], runtime: "fixture", file_kinds: { md: "markdown", xlsx: "sheet", png: "image" } }),
    summary: () => summary, projects: () => [summary.project], sessions: () => chats, agents: () => team, transcript: () => [], groups: () => [],
    places: () => ({ here: "This computer", places: [] }), plugins: () => [], computers: () => [], context: () => ({ total: 0, budget: 64000 }), dictation_status: () => ({ status: "unavailable" }),
    folder_sections: () => ({ sections: [], offers: [] }), folder_plugins: () => ({ plugins: [] }), folder_documents: () => ({ documents: [], more: 0 }), folder_board: board, folder_schedule: () => [],
    attention_all: async (p) => { assert.equal(p.done, true); const listed = structuredClone(control.items.filter((i) => !i.cleared)); if (control.hold) { const hold = control.hold; control.hold = null; control.held = true; await hold; } return { items: listed, notes: [], away: control.away }; },
    attention_open: ({ id }) => { const i = find(id); if (i.done) i.done.seen = true; return { ...i, text: control.text?.[id] ?? (id.includes("sales") ? REPORT : i.done?.said) }; },
    attention_clear: ({ id }) => { find(id).cleared = true; return {}; },
    attention_restore: ({ id }) => { find(id).cleared = false; find(id).done.seen = true; return {}; },
    attention_seen: () => 0, open_session: () => null,
    resource: ({ ref, operation }) => ({ "project:focus": {}, "project:retry_task": {}, "project:grants": [], "project:skills": [], "project:schedules": [], "project:agents": [], "process:processes": [] }[`${ref.kind}:${operation.kind}`] ?? null),
  };
  const server = createServer(async (req, res) => {
    const json = (v) => { res.setHeader("content-type", "application/json"); res.end(JSON.stringify(v)); };
    const path = new URL(req.url, "http://x").pathname;
    if (path === "/manifest.webmanifest") return json({ name: "ARK", start_url: "/" });
    if (path === "/session") return json({ signed_in: true, pairing: false });
    if (path === "/events") { res.writeHead(200, { "content-type": "text/event-stream" }); res.write(": ready\n\n"); stream = res; return; }
    if (path === "/rpc") {
      let body = "";
      // The page may close while it asks.
      try { for await (const chunk of req) body += chunk; } catch { return; }
      const { method, params } = JSON.parse(body);
      calls.push({ method, params });
      try { return json({ ok: true, result: rpc[method] ? await rpc[method](params) : null }); } catch (error) { return json({ ok: false, error: error.message }); }
    }
    const file = resolve(root, `.${path === "/" ? "/index.html" : path}`);
    if (!file.startsWith(root + sep)) return res.writeHead(404).end();
    const body = await readFile(file).catch(() => null);
    if (!body) return res.writeHead(404).end();
    res.setHeader("content-type", { js: "text/javascript", css: "text/css", html: "text/html", svg: "image/svg+xml" }[file.split(".").pop()] || "application/octet-stream");
    res.end(body);
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const context = await browser.newContext({ viewport: { width, height: 860 }, hasTouch: coarse, isMobile: coarse && !!process.env.ARK_UI_BROWSER, deviceScaleFactor: 2, locale: "en-US" });
  const page = await context.newPage();
  page.setDefaultTimeout(7000);
  watchErrors(page, errors);
  // An app that draws agents' chats, as Desktop does: with it, Now is there.
  await page.addInitScript(() => { window.opened = []; window.addEventListener("ark:ready", () => {}); });
  try {
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ark?.summary?.()?.project);
    await page.evaluate(() => {
      window.ark.view({ id: "agent-chat", title: "Chat", agentConversation: true, render(el, params) { el.textContent = `Chat with ${params.name}`; return {}; } });
      const { openSession, at } = window.ark;
      window.ark.openSession = (id) => window.opened.push(["chat", id]);
      window.ark.openAgentChat = (name, options) => window.opened.push(["agent", name, options.session ?? options.conversation]);
      window.ark.at = (where) => ({ ...at(where), openFile: (path) => window.opened.push(["file", path, where.project, where.session]) });
      return window.ark.openView("now");
    });
    await page.locator(".now-item, .now-calm, .now-row").first().waitFor();
    await run(page, { calls, control, emit: (m) => stream.write(`data: ${JSON.stringify(m)}\n\n`), opened: () => page.evaluate(() => window.opened) });
    assert.deepEqual(errors, []);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth), 0, "nothing is wider than the window");
  } finally {
    await context.close(); stream?.end(); server.closeAllConnections();
    await new Promise((ok) => server.close(ok));
  }
}

async function shoot(page, name) {
  if (!process.env.ARK_UI_SHOTS) return;
  await mkdir(process.env.ARK_UI_SHOTS, { recursive: true });
  await page.mouse.move(0, 0);
  for (const theme of ["dark", "light"]) {
    await page.evaluate((mode) => window.arkTheme.setMode(mode), theme);
    await page.waitForTimeout(300);
    await page.screenshot({ path: resolve(process.env.ARK_UI_SHOTS, `${name}-${theme}.png`), animations: "disabled" });
  }
}

const row = (page, title) => page.locator(".now-item", { has: page.locator(".now-title", { hasText: title }) }).first();

const priced = () => [...items(),
  item("prices", "mia", 50, "Price list for the wholesale clients, with the new flour costs", "Done.", { done: { files: ["notes.md"] } }, 6),
  item("list", "leo", 70, "Update what we send to hotels", "Done.", { done: { files: ["notes.md", "price-list.xlsx"] } }),
  item("asked", "mia", 80, "Send the new price list", "Sent.", {}, 1),
];
async function find(page, words) {
  if (!(await page.locator(".palette-input").isVisible())) await page.keyboard.press("Meta+k");
  await page.locator('#chat-search-results[aria-busy="false"]').waitFor();
  await page.locator(".palette-input").fill(words);
  return page.locator(".palette-item .palette-item-main > span:first-child").allTextContents();
}
const hit = (page, title) => page.locator(".palette-item", { hasText: title });

test("search finds a result by a file it left, with - as a space, and opens its chat", () => fixture(async (page, { opened }) => {
  assert.equal((await find(page, "totals"))[0], "Close the week and tell me how sales went", "a word only in a file name");
  assert.equal(await hit(page, "Close the week").locator(".palette-item-main .palette-hint").textContent(), "Mia · Shop · totals.py", "the file that matched");
  assert.equal(await hit(page, "Close the week").locator(":scope > .palette-hint").textContent(), "Today");
  await page.keyboard.press("Enter");
  assert.deepEqual(await opened(), [["agent", "mia", "c-sales"]]);
}, { list: priced() }));

test("search orders what starts with the words, then what was asked, then the answer or a file", () => fixture(async (page) => {
  assert.deepEqual((await find(page, "price list")).slice(0, 3), ["Price list for the wholesale clients, with the new flour costs", "Send the new price list", "Update what we send to hotels"]);
  assert.match(await hit(page, "Update what we send").textContent(), /price-list\.xlsx/);
  await shoot(page, "search-1180");
}, { list: priced() }));

const chats = [{ id: "c-site", title: "Website prices", turns: 2, updated_at: new Date().toISOString() }];
test("search shows a chat with results once, still found by its title and by words of two fields", () => fixture(async (page) => {
  // The last row adds the words as a task.
  assert.deepEqual(await find(page, "website prices"), ["Put the new prices on the website", "website prices"]);
  assert.equal((await find(page, "leo bread"))[0], "Which products changed price?", "an agent and a word of the answer");
}, { chats }));

test("search says a result did not finish", () => fixture(async (page) => {
  await find(page, "match bank");
  assert.match(await hit(page, "Match the bank").locator(".palette-item-main .palette-hint").textContent(), /^Did not finish · Ana/);
}));

test("a key press in the search stays under 16 ms with 200 results and 200 chats", () => {
  const list = Array.from({ length: 200 }, (_, i) => item(`n${i}`, "mia", i + 1, `Weekly report ${i}`, "Sales went up against last week. ".repeat(15), { done: { files: [`reports/week-${i}.xlsx`, "notes.md"] } }));
  const many = Array.from({ length: 200 }, (_, i) => ({ id: `s${i}`, title: `Chat about report ${i}`, turns: 1, updated_at: new Date().toISOString() }));
  return fixture(async (page) => {
    await find(page, "report");
    const ms = await page.evaluate(() => {
      const input = document.querySelector(".palette-input");
      const times = ["w", "we", "wee", "week", "week s", "week sa", "report", "report 1", "r"].map((words) => {
        input.value = words;
        const from = performance.now();
        input.dispatchEvent(new Event("input"));
        document.querySelector("#chat-search-results").getBoundingClientRect();
        return performance.now() - from;
      });
      return times.sort((a, b) => a - b)[Math.floor(times.length / 2)];
    });
    console.log(`key press: ${ms} ms`);
    assert.ok(ms < 16, `${ms} ms`);
  }, { list, chats: many });
});

test("on a narrow screen a result's title takes up to two lines", () => fixture(async (page) => {
  await find(page, "price list");
  const title = hit(page, "Price list for").locator(".palette-item-main > span:first-child");
  assert.equal(await title.evaluate((el) => getComputedStyle(el).webkitLineClamp), "2");
  await shoot(page, "search-390");
}, { width: 390, coarse: true, list: priced() }));

test("a row says what was asked, what the agent answered, its files and when, with no click", () => fixture(async (page, { opened }) => {
  const sales = row(page, "Close the week");
  assert.match(await sales.locator(".now-said").textContent(), /^Sales went up 12% against last week\.[^|$]+$/, "its sentences, not its marks, titles or tables");
  assert.deepEqual(await sales.locator(".now-file").allTextContents(), ["week-52.xlsx", "week-52.md"], "one name twice is told apart");
  assert.equal(await sales.locator(".now-more-files").textContent(), "1 more file", "code it changed is a number");
  assert.match(await sales.locator(".now-meta").textContent(), /^Mia11:55/);
  assert.equal(await row(page, "Put the new prices").locator(".now-more-files").textContent(), "6 files");
  assert.deepEqual(await page.locator(".now-group h2").allTextContents(), ["Needs you", "Done today", "Done yesterday"]);
  await shoot(page, "now");
  await sales.locator(".now-file").first().click();
  assert.deepEqual(await opened(), [["file", "reports/week-52.xlsx", "a", "c-sales"]], "read in its agent's folder");
}));

test("reading opens the whole answer beside Now, keeps the row and takes its dot", () => fixture(async (page, { calls, opened }) => {
  const sales = row(page, "Close the week"), pane = page.locator("#pane");
  assert.equal(await sales.locator(".now-dot").count(), 1);
  await sales.locator(".now-open").focus();
  await page.keyboard.press("Enter");
  await pane.locator(".now-full table").waitFor();
  await sales.locator(".now-dot").waitFor({ state: "detached" });
  assert.equal(await sales.getAttribute("aria-current"), "true");
  assert.equal(await pane.locator(".task-panel-title").textContent(), "Close the week and tell me how sales went");
  assert.equal(await pane.locator(".now-file").count(), 3);
  assert.equal(await pane.locator(".now-took").textContent(), "Took 4m 10s");
  assert.equal(await sales.locator(".now-full").count(), 0, "the answer has one place");
  await shoot(page, "now-finished");
  await pane.getByRole("button", { name: "Open chat" }).click();
  assert.deepEqual(await opened(), [["agent", "mia", "c-sales"]]);
  await pane.locator(".task-panel").focus();
  await page.keyboard.press("Escape");
  await pane.locator(".task-panel").waitFor({ state: "detached" });
  assert.equal(await sales.locator(".now-open").evaluate((el) => el === document.activeElement), true, "the focus goes back to the row");
  assert.equal(await sales.getAttribute("aria-current"), null);
  assert.equal(calls.filter((c) => c.method === "attention_clear").length, 0);
  assert.equal(await sales.count(), 1);
}));

test("a number of files opens the panel with all of them", () => fixture(async (page) => {
  await row(page, "Put the new prices").getByRole("button", { name: "6 files" }).click();
  await page.locator("#pane .now-full").waitFor();
  assert.equal(await page.locator("#pane .now-file").count(), 6);
}));

test("Clear takes a chat's row out with its earlier ones, and Undo puts them back", () => fixture(async (page, { calls }) => {
  const site = row(page, "Put the new prices");
  await site.getByRole("button", { name: "1 earlier" }).click();
  await site.locator(".now-earlier .now-title", { hasText: "Which products" }).waitFor();
  await site.locator(":scope > .now-clear").focus();
  await page.keyboard.press("Enter");
  await site.waitFor({ state: "detached" });
  assert.equal(await page.evaluate(() => document.activeElement.getAttribute("aria-label")), "Clear: Three posts for New Year", "the keyboard goes on to the next");
  assert.deepEqual(calls.filter((c) => c.method === "attention_clear").map((c) => c.params.id).sort(), ["finished/menu/1", "finished/menu0/1"]);
  await shoot(page, "now-undo");
  await page.locator("#toast").getByRole("button", { name: "Undo" }).click();
  await row(page, "Put the new prices").waitFor();
}));

test("a list asked for before a clear does not bring the row back", () => fixture(async (page, { control, emit }) => {
  let release;
  control.hold = new Promise((ok) => { release = ok; });
  emit({ kind: "attention" });
  while (!control.held) await page.waitForTimeout(20);
  const old = row(page, "Answer the supplier");
  await old.locator(".now-clear").focus();
  await page.keyboard.press("Enter");
  await old.waitFor({ state: "detached" });
  release();
  await page.waitForTimeout(150);
  assert.equal(await old.count(), 0);
}));

test("work that did not finish is under Needs you, in plain words, with the way on", () => fixture(async (page, { calls }) => {
  const bank = page.getByRole("region", { name: "Needs you" }).locator(".now-item");
  assert.equal(await bank.locator(".now-title").textContent(), "Match the bank with the sales of December");
  assert.doesNotMatch(await bank.locator(".now-said").textContent(), /credential|anthropic/);
  await bank.getByRole("button", { name: "Try again" }).click();
  await page.waitForFunction(() => true);
  const sent = calls.find((c) => c.params?.operation?.kind === "retry_task");
  assert.equal(sent.params.operation.input.task, "bank");
  assert.equal(sent.params.ref.location.project, "a");
}));

test("work on another computer opens the agent's chat and files here", () => fixture(async (page, { control, opened, emit }) => {
  const ads = row(page, "Three posts");
  await ads.locator(".now-file").first().click();
  await ads.locator(".now-open").click();
  await page.locator("#pane").getByRole("button", { name: "Open chat" }).click();
  assert.deepEqual(await opened(), [["file", "posts/new-year.png", "far", "held-rex"], ["agent", "rex", "held-rex"]]);
  control.away = ["studio"];
  emit({ kind: "attention", linked: true });
  await page.locator('.now-item[data-away="true"]').waitFor();
  await shoot(page, "now-away");
  await page.locator("#pane .task-panel[data-away]").waitFor();
  assert.equal((await page.locator("#pane .now-full").textContent()).trim(), "I wrote three posts and made a picture for each one.", "what was last known");
  assert.equal(await page.locator("#pane").getByRole("button", { name: "Open chat" }).count(), 0);
  assert.equal(await ads.locator(".now-clear").count(), 0);
}));

test("an older computer's work shows what it sends, and no Undo it cannot do", () => fixture(async (page) => {
  const old = row(page, "Count the stock");
  assert.equal(await old.locator(".now-said").count(), 0, "its line only repeats the title");
  await old.locator(".now-clear").focus();
  await page.keyboard.press("Enter");
  await old.waitFor({ state: "detached" });
  assert.equal(await page.locator("#toast button").count(), 0);
}, { list: [{ id: "finished/x/1", kind: "finished", runtime: "attic", project: "p", task: "x", agent: "bo", title: "Count the stock", place: "attic · Shop", line: "Done: Count the stock", at_ms: at(3) }] }));

test("a busy day folds, and an answer cannot run in the page", () => fixture(async (page) => {
  assert.equal(await page.locator(".now-item").count(), 6);
  await page.getByRole("button", { name: "3 more" }).click();
  await shoot(page, "now-day");
  assert.equal(await page.locator(".now-item").count(), 9);
  await page.locator(".now-open").first().click();
  await page.locator("#pane .now-full").waitFor();
  await page.waitForTimeout(100);
  assert.equal(await page.evaluate(() => window.ran), undefined);
}, { list: Array.from({ length: 9 }, (_, i) => item(`n${i}`, "mia", i, `Work ${i}`, '<img src=x onerror="window.ran=1"><script>window.ran=1</script>')) }));

test("on a phone each row fits, and Clear is in sight at a finger's size", () => fixture(async (page) => {
  const sales = row(page, "Close the week"), box = await sales.locator(":scope > .now-clear").boundingBox();
  assert.ok(box.width >= 40 && box.height >= 40, JSON.stringify(box));
  assert.equal(await sales.locator(":scope > .now-clear").evaluate((el) => getComputedStyle(el).opacity), "1");
  await shoot(page, "now-390");
}, { width: 390, coarse: true }));

test("a question and who is working come before what was done", () => fixture(async (page, { emit }) => {
  emit({ kind: "approval", id: 7, session: "s-mia", project: { id: "a", name: "Shop" }, line: "Send the invoice to Ada", request: { agent: "mia", action: "mail.send" }, choices: [{ label: "Allow", decision: "allow_once" }, { label: "Not now", decision: "deny" }] });
  await page.locator(".now-ask").getByRole("button", { name: "Allow", exact: true }).waitFor();
  assert.deepEqual(await page.locator(".now-group h2").allTextContents(), ["Needs you", "Working", "Done today", "Done yesterday"]);
  await shoot(page, "now-asks");
}, { team: agents.map((a) => (a.name === "leo" ? { ...a, state: "working", running: ["t-menu"], live: [{ id: "c-menu", title: "Write the menu for January" }] } : a)) }));

test("with a project picked, what needs you shows from every project and the count matches; the rest follows the pick", () => fixture(async (page, { emit }) => {
  await page.evaluate(() => {
    localStorage.setItem("ark-project:fixture", JSON.stringify({ id: "a", name: "Shop", project: "a" }));
    document.dispatchEvent(new CustomEvent("ark:scope"));
  });
  emit({ kind: "approval", id: 8, session: "s-zed", project: { id: "b", name: "Cafe" }, line: "Order the cups", request: { agent: "zed", action: "mail.send" }, choices: [{ label: "Allow", decision: "allow_once" }] });
  await page.locator(".now-ask").waitFor();
  const needs = page.locator(".now-group[aria-label='Needs you'] .now-rows > *");
  await page.getByText("Pick a supplier").waitFor();
  assert.equal(await needs.count(), 3, "the question, the task and the failure");
  assert.equal(await page.locator("[data-view='now'] > :last-child").first().textContent(), "4", "and what is not seen yet");
  assert.equal(await row(page, "Sweep the floor").count(), 1);
  assert.equal(await row(page, "Count the cups").count(), 0, "done work follows the pick");
  assert.equal(await row(page, "Old chore").count(), 1, "done work of no known agent stays");
  assert.equal(await page.locator(".now-group[aria-label='Working']").count(), 0);
}, {
  team: [...agents, agent("zed", "Zed", { project: "b", project_name: "Cafe", state: "working", running: [{ title: "Wash" }] })],
  board: ({ project }) => ({ boards: [], items: project === "b" ? [{ id: "w1", title: "Pick a supplier", state: "todo", status: "ask", owner: "zed" }] : [] }),
  list: [
    item("cups", "zed", 10, "Count the cups", "40.", { project: "b", done: { seen: true } }),
    item("chore", "nobody", 11, "Old chore", "Done.", { project: "b", done: { seen: true } }),
    item("floor", "zed", 9, "Sweep the floor", "Swept.", { project: "b" }),
    item("oven", "zed", 12, "Fix the oven", "missing credential", { id: "failed/oven/1", kind: "failed", project: "b" }),
  ],
}));

for (const width of [1180, 390]) test(`a question from another computer opens that computer's agent, at ${width}`, () => fixture(async (page, { control, opened, emit }) => {
  const on = (where) => page.locator(`.now-ask[data-id="${where}:q-${where}"]`);
  const chat = (where) => on(where).getByRole("button", { name: "Open chat" });
  control.away = ["den"];
  emit({ kind: "attention", linked: true });
  await page.locator('.now-ask[data-away="true"]').waitFor();
  for (const where of ["studio", "attic"]) await chat(where).click();
  assert.deepEqual(await opened(), [["agent", "rex", "held-studio"], ["agent", "rex", "held-attic"]]);
  for (const where of ["studio", "attic"]) await on(where).getByText(`Rex of ${where} · ${where}`).waitFor();
  await shoot(page, `now-far-asks-${width}`);
  assert.equal(await chat("den").count(), 0, "a computer that is away has no button");
}, {
  width,
  team: [agent("rex", "Rex here"), ...["studio", "attic", "den"].map((place) => agent("rex", `Rex of ${place}`, { project: `p-${place}`, place, online: true, session: `held-${place}`, location: { runtime: "fixture", project: `p-${place}`, session: `held-${place}` } }))],
  list: [...["studio", "attic", "den"].map((runtime) => ({ id: `q-${runtime}`, kind: "question", runtime, place: `${runtime} · Shop`, agent: "rex", title: "Send the invoice to Ada", choices: [{ label: "Allow", decision: "allow_once" }], at_ms: at(2) })), items()[2]],
}));

test("a question opens the chat of its own project's agent, not another of the same name", () => fixture(async (page, { emit }) => {
  await page.evaluate(() => { window.ark.openAgentChat = (name, options) => window.opened.push([name, options.project]); });
  emit({ kind: "approval", id: 9, session: "s-b", project: { id: "b", name: "Cafe" }, line: "Order the cups", request: { agent: "rex", action: "mail.send" }, choices: [{ label: "Allow", decision: "allow_once" }] });
  await page.locator(".now-ask").getByRole("button", { name: "Open chat" }).click();
  assert.deepEqual(await page.evaluate(() => window.opened), [["rex", "b"]]);
  assert.equal(await page.locator(".now-ask .approval-title").textContent(), "Rex of the cafe");
}, { team: [agent("rex", "Rex of the shop"), agent("rex", "Rex of the cafe", { project: "b", project_name: "Cafe" })], list: [items()[2]] }));

test("nothing done and nothing asked is calm", () => fixture(async (page) => {
  await page.getByText("Nothing needs you").waitFor();
  await shoot(page, "now-empty");
  assert.equal(await page.locator(".now-group").count(), 0);
}, { list: [] }));

test("the list is read when what waits may have changed, not for another chat or an agent at work", () => fixture(async (page, { calls, emit }) => {
  const reads = () => calls.filter((c) => c.method === "attention_all").length;
  const readsAfter = async (change) => {
    const before = reads();
    await change();
    await page.waitForTimeout(400);
    return reads() - before;
  };
  const summary = await page.evaluate(() => window.ark.summary());
  const other = { ...summary, session: { ...summary.session, id: "another" } };
  assert.equal(await readsAfter(() => {
    emit({ kind: "summary", summary: other });
    emit({ kind: "sessions" });
    emit({ kind: "orch", event: { type: "task_started" } });
  }), 0);
  assert.equal(await readsAfter(() => emit({ kind: "attention" })), 1);
  assert.equal(await readsAfter(() => emit({ kind: "attention", seq: 0 })), 1, "sent while the page booted");
  assert.ok(await readsAfter(() => emit({ kind: "resync" })) >= 1, "events were lost");
  assert.equal(await readsAfter(() => emit({ kind: "connected" })), 1);
  assert.equal(await readsAfter(() => page.evaluate(() => document.querySelector("#notifications").click())), 1);
}));

// Work at hand: Mia on two tickets, Leo on a chat of the person's own with no ticket.
const DAYKEY = `${noon.getFullYear()}-${String(noon.getMonth() + 1).padStart(2, "0")}-${String(noon.getDate()).padStart(2, "0")}`;
const step = (min, by, text, kind) => ({ at_ms: Date.now() - min * MIN, by, text, ...(kind ? { kind } : {}) });
const ticket = (id, title, owner, task, extra = {}) => ({ id, board: "b1", title, note: "", state: "doing", status: "doing", owner, tasks: [task], created_ms: at(60), log: [], ...extra });
const work = () => ({
  items: [
    ticket("w-pay", "Fix the pay button", "mia", "t-pay", { log: [
      step(30, "user", "gave it to mia"),
      step(25, "mia", "gave it to the person"),
      step(20, "mia", "The button posts twice. I am reading https://example.com/forms before changing it.", "comment"),
      step(8, "mia", "moved it to Working"),
    ] }),
    ticket("w-notes", "Write the release notes", "mia", "t-notes"),
    { id: "w-mill", board: "b1", title: "Call the mill", note: "", state: "todo", status: "todo", owner: "user", due: DAYKEY, tasks: [], created_ms: at(90), log: [] },
    { id: "w-ask", board: "b1", title: "Pick a supplier", note: "", state: "doing", status: "ask", owner: "leo", blocked: "Which of the two?", tasks: [], created_ms: at(95), log: [] },
  ],
});
const busy = () => agents.map((a) => a.name === "mia" ? { ...a, state: "running", running: ["t-pay", "t-notes"], updated_ms: Date.now() - 4 * MIN, live: [{ id: "c-pay", title: "Fix the pay button" }, { id: "c-notes", title: "Write the release notes" }] }
  : a.name === "leo" ? { ...a, state: "running", running: ["t-own"], updated_ms: Date.now() - MIN, live: [{ id: "c-own", title: "Why is the oven slow?" }] } : a);
function working(run, options = {}) {
  const data = work();
  const board = ({ project, place }) => ({ boards: [{ id: "b1", goal: "Tasks" }], tasks: {}, items: project === "a" && !place ? structuredClone(data.items) : [] });
  return fixture(async (page, more) => {
    await page.locator(".now-row", { hasText: "Fix the pay button" }).waitFor();
    const changed = () => more.emit({ kind: "orch", event: { type: "board_changed", project: "a" } });
    await run(page, { ...more, data, changed });
  }, { team: busy(), board, list: [], ...options });
}
const workRow = (page, title) => page.getByRole("region", { name: "Working" }).locator(".now-row", { hasText: title });
const panel = (page) => page.locator("#pane .task-panel");
const titleOf = (page) => panel(page).locator(".task-panel-title").evaluate((el) => el.value ?? el.textContent);

test("each work of an agent is a row, and a click opens its ticket beside Now", () => working(async (page, { opened }) => {
  assert.equal(await page.getByRole("region", { name: "Working" }).locator(".now-row").count(), 3);
  await workRow(page, "Fix the pay button").click();
  await panel(page).waitFor();
  assert.equal(await titleOf(page), "Fix the pay button");
  assert.equal(await page.locator("[data-view='now']").first().isVisible(), true);
  assert.equal(await workRow(page, "Fix the pay button").getAttribute("aria-current"), "true");
  assert.match(await panel(page).locator(".work-now").textContent(), /^Working4m$/);
  await workRow(page, "Write the release notes").click();
  await page.waitForFunction(() => document.querySelector("#pane .task-panel-title")?.value === "Write the release notes");
  assert.equal(await panel(page).count(), 1);
  assert.equal(await panel(page).locator(".work-log").isHidden(), true, "nothing to show, nothing shown");
  await page.locator("#pane").getByRole("button", { name: "Open chat" }).click();
  assert.deepEqual((await opened()).map((o) => o.slice(0, 2)), [["agent", "mia"]]);
}));

test("comments and activity read oldest first, and new ones arrive on their own", () => working(async (page, { data, changed }) => {
  await workRow(page, "Fix the pay button").click();
  await panel(page).locator(".work-comment").waitFor();
  const kinds = () => panel(page).locator(".work-log > li").evaluateAll((all) => all.map((li) => li.className));
  assert.deepEqual(await kinds(), ["work-step", "work-step", "work-comment", "work-step"]);
  assert.match(await panel(page).locator(".work-step").nth(1).textContent(), /^Mia gave it to you/);
  assert.equal(await panel(page).locator(".work-comment .work-by").textContent(), "Mia");
  assert.equal(await panel(page).locator(".work-comment a").getAttribute("href"), "https://example.com/forms");
  assert.match(await panel(page).locator(".work-step").first().textContent(), /^You gave it to Mia(now|.*\d:\d\d.*)$/);
  await shoot(page, "now-ticket");
  // At the end, it follows.
  const pane = page.locator("#pane .pane-body");
  const say = (i) => data.items[0].log.push(step(0, "mia", `Part ${i}: ${"a long sentence about what changed. ".repeat(6)}`, "comment"));
  for (let i = 1; i <= 6; i++) say(i);
  changed();
  await panel(page).locator(".work-comment").nth(6).waitFor();
  await pane.evaluate((el) => el.scrollTo(0, el.scrollHeight));
  say(7); changed();
  await panel(page).locator(".work-comment").nth(7).waitFor();
  assert.ok(await pane.evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight < 2), "the newest is in sight");
  // Reading above, it stays put.
  await pane.evaluate((el) => el.scrollTo(0, 0));
  say(8); changed();
  await panel(page).locator(".work-comment").nth(8).waitFor();
  assert.equal(await pane.evaluate((el) => el.scrollTop), 0);
}));

for (const dark of [false, true]) for (const width of [1280, 390]) {
  const look = `${width}-${dark ? "dark" : "light"}`;
  const picture = async (page, name) => { if (process.env.TASKS_SHOTS) await page.screenshot({ path: resolve(process.env.TASKS_SHOTS, `${name}-${look}.png`) }); };
  test(`${look}: Tasks says what it needs from you, in the words Now shows`, () => working(async (page, { data, changed }) => {
    await page.setViewportSize({ width, height: 844 });
    await page.emulateMedia({ colorScheme: dark ? "dark" : "light" });
    data.items.push(asked);
    changed();
    const now = page.getByRole("region", { name: "Needs you" }).locator(".now-row", { hasText: "January 1" });
    await now.waitFor();
    const words = await now.locator(".now-sub").textContent();
    await page.evaluate(() => window.ark.openView("plan"));
    const row = page.locator(".task-row", { hasText: "January 1" });
    await row.waitFor();
    assert.equal(await row.locator(".task-why").textContent(), words);
    // Read in one go: the list is drawn again as its reads arrive.
    const [title, why] = await row.evaluate((el) => [".task-title", ".task-why"].map((part) => el.querySelector(part).getBoundingClientRect().toJSON()));
    assert.ok(why.y >= title.y + title.height - 1 && Math.abs(why.x - title.x) < 1, "under its title");
    await picture(page, "tasks");
  }));

  test(`${look}: a ticket's history reads names, says a repeated step once and tells the time`, () => working(async (page, { data, changed }) => {
    await page.setViewportSize({ width, height: 844 });
    await page.emulateMedia({ colorScheme: dark ? "dark" : "light" });
    const ago = (ms, by, text) => ({ at_ms: Date.now() - ms, by, text });
    data.items[0].log = [ago(600_000, "user", "gave it to mia"), ago(300_000, "mia", "took it"), ago(56_000, "mia", "took it")];
    changed();
    await workRow(page, "Fix the pay button").click();
    const steps = panel(page).locator(".work-step");
    await page.waitForFunction(() => document.querySelectorAll(".work-step").length === 2);
    assert.match(await steps.first().locator("span").textContent(), /^You gave it to Mia$/);
    assert.match(await steps.first().locator("time").textContent(), /\d:\d\d/);
    assert.equal(await steps.last().locator("time").textContent(), "now");
    // Nothing else changes: the minute passing is enough.
    await page.waitForFunction(() => /\d:\d\d/.test([...document.querySelectorAll(".work-step time")].at(-1).textContent), null, { timeout: 15_000 });
    await picture(page, "history");
  }));
}

test("work with no ticket opens the same panel from the run, with nothing to edit", () => working(async (page, { opened }) => {
  await workRow(page, "Why is the oven slow?").click();
  await panel(page).waitFor();
  assert.equal(await titleOf(page), "Why is the oven slow?");
  assert.equal(await panel(page).locator("textarea, input").count(), 0);
  assert.deepEqual(await panel(page).locator(".ticket-property-value").allTextContents(), ["Working", "Leo"]);
  assert.match(await panel(page).locator(".work-now").textContent(), /^Working1m$/);
  await shoot(page, "now-run");
  await page.locator("#pane").getByRole("button", { name: "Open chat" }).click();
  assert.deepEqual((await opened()).map((o) => o.slice(0, 2)), [["agent", "leo"]]);
}));

test("a task due today is not in Now; one that waits opens its ticket beside Now, and Close gives the focus back", () => working(async (page) => {
  assert.deepEqual(await page.locator(".now-group h2").allTextContents(), ["Needs you", "Working"]);
  assert.equal(await page.getByText("Call the mill").count(), 0);
  const waits = page.getByRole("region", { name: "Needs you" }).locator(".now-row");
  await waits.focus();
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelector("#pane .task-panel-title")?.value === "Pick a supplier");
  await page.locator("#close-pane").click();
  await panel(page).waitFor({ state: "detached" });
  await page.waitForFunction(() => document.activeElement?.classList.contains("now-row"));
  await waits.click();
  await page.waitForFunction(() => document.querySelector("#pane .task-panel-title")?.value === "Pick a supplier");
  assert.equal(await panel(page).locator(".task-need p").textContent(), "Which of the two?");
  assert.equal(await page.locator(".now-col").isVisible(), true, "Now stays where it is");
}));

// As an older computer sends it, with no `status`: the page reads it by the runtime's rule.
const asked = { id: "w-q", board: "b1", title: "Decide: open on January 1?", note: "\nThe shop was closed last year.\nSay yes or no.", state: "todo", owner: "user", by: "mia", tasks: [], created_ms: at(10), log: [] };
test("a question an agent left in To do is under Needs you with its note, and opens the ticket and the asker's chat", () => working(async (page, { data, changed, opened }) => {
  data.items.push(asked, { ...asked, id: "w-own", title: "Buy stamps", by: "user" });
  changed();
  const needs = page.getByRole("region", { name: "Needs you" });
  const waits = needs.locator(".now-row", { hasText: "January 1" });
  await waits.waitFor();
  assert.equal(await waits.locator(".now-sub").textContent(), "The shop was closed last year.");
  assert.equal(await waits.locator(".agent-face").count(), 1, "the face of who asked");
  assert.equal(await needs.getByText("Buy stamps").count(), 0);
  await waits.click();
  await panel(page).waitFor();
  assert.equal(await titleOf(page), "Decide: open on January 1?");
  await panel(page).locator(".task-need").getByRole("button", { name: "Open chat" }).click();
  assert.deepEqual((await opened()).map((o) => o.slice(0, 2)), [["agent", "mia"]]);
}));

test("Escape on the row closes the panel, and a ticket deleted meanwhile takes it away", () => working(async (page, { data, changed }) => {
  await workRow(page, "Fix the pay button").click();
  await panel(page).waitFor();
  await workRow(page, "Fix the pay button").focus();
  await page.keyboard.press("Escape");
  await panel(page).waitFor({ state: "detached" });
  await workRow(page, "Fix the pay button").click();
  await panel(page).waitFor();
  data.items.splice(0, 1);
  changed();
  await panel(page).waitFor({ state: "detached" });
}));

const LONG = "Supercalifragilisticexpialidocious_".repeat(8);
test("on a phone the panel fits, long words included", () => working(async (page, { data, changed }) => {
  await workRow(page, "Fix the pay button").click();
  data.items[0].log.push(step(0, "mia", `${LONG} https://example.com/${LONG}`, "comment"), step(0, "mia", `finished ${LONG}`));
  changed();
  await panel(page).locator(".work-comment").nth(1).waitFor();
  assert.ok(await page.locator("#pane .pane-body").evaluate((el) => el.scrollWidth <= el.clientWidth));
  await shoot(page, "now-ticket-long-390");
}, { width: 390, coarse: true }));

test("pictures of the panel on a phone", () => working(async (page) => {
  await workRow(page, "Fix the pay button").click();
  await panel(page).locator(".work-comment").waitFor();
  await page.waitForTimeout(300);
  await shoot(page, "now-ticket-390");
}, { width: 390, coarse: true }));

for (const width of [1180, 390]) {
  test(`Now says an agent waits for a command, and stops saying it, at ${width}`, () => {
    // The clock starts with the test, not when the file is read.
    const team = agents.map((a) => (a.name === "leo" || a.name === "Leo" || a.title === "Leo"
      ? { ...a, state: "working", running: ["t-1"], live: [{ title: "Write the menu for January" }], waiting: { words: "Waiting for the tests", since_ms: Date.now() - 4 * 60_000 - 5000 } } : a));
    return fixture(async (page, { emit }) => {
      const sub = page.locator(".now-row .now-sub", { hasText: "Leo" });
      await sub.first().waitFor();
      await shoot(page, `now-waiting-${width}`);
      assert.equal(await sub.first().textContent(), "Waiting for the tests, 4 min · Leo");
      await sub.first().click();
      assert.equal(await panel(page).locator(".work-doing").textContent(), "Waiting for the tests, 4 min");
      await page.locator("#close-pane").click();
      delete team.find((a) => a.title === "Leo").waiting;
      emit({ kind: "orch", event: { type: "agent" } });
      await page.waitForFunction(() => !document.querySelector("[data-wait-since]"));
    }, { team, width, coarse: width === 390 });
  });
}

const LIMIT = "Waiting for Claude, until 03:20";
const waitingTeam = [agent("mia", "Mia", { state: "running", running: ["t-1"], waiting: { words: LIMIT } }), ...agents.slice(1)];
// Only its own project answers with it, as the runtime does.
const waitingBoard = ({ project }) => project !== "a" ? { boards: [], items: [], tasks: {}, agents: [] } : ({
  boards: [{ id: "b", goal: "This week", updated_at: at(0) }],
  items: [{ id: "w-1", board: "b", title: "Sort this week's orders by town", owner: "mia", state: "doing", status: "doing", tasks: ["t-1"], log: [], note: "", updated_ms: at(1), created_ms: at(2) }],
  tasks: { "t-1": { owner: "mia", state: "queued", waits: LIMIT, objective: "Sort this week's orders by town", view: { word: "Queued", ended: false, working: false, needs_you: false }, outputs: [] } },
  agents: [{ name: "mia", title: "Mia", state: "running" }],
});

test("work at a usage limit says until when it waits, on Now and on its ticket", () => fixture(async (page) => {
  const work = page.locator(".now-row", { hasText: "Sort this week's orders" });
  await work.filter({ hasText: LIMIT }).waitFor();
  assert.doesNotMatch(await work.textContent(), /\d+ min/, "it says when it ends, not how long it has been");
  await shoot(page, "now");
  await work.click();
  const doing = page.locator(".task-form .work-doing");
  await doing.waitFor();
  assert.equal(await doing.textContent(), LIMIT);
  await shoot(page, "ticket");
}, { team: waitingTeam, board: waitingBoard }));
