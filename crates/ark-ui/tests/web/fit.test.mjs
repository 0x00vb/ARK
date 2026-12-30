// Every screen fits its own box, at any window or side pane width: nothing overflows sideways,
// no word is broken into letters, wide content scrolls in its own box, and controls are big
// enough to hit and do not cover each other. The real page over a mocked host.
import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createRequire } from "node:module";
import { mkdir, readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";
import { watchErrors } from "./page-errors.mjs";

const { webkit } = createRequire(import.meta.url)("playwright-core");
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
const shots = process.env.ARK_UI_SHOTS;
let browser;
before(async () => { browser = await webkit.launch(); });
after(async () => { await browser?.close(); });

const LONG = "release_candidate_build_identifier_2026_12_27_final_final";
const ANSWER = `The report is ready. ${LONG}

| Region | Revenue | Cost | Margin | Owner | Next step | Due |
|---|---|---|---|---|---|---|
| North America | 1,204,000 | 804,000 | 33% | Valentina | Renew the contract | 2027-01-04 |

\`\`\`js
export const total = rows.reduce((sum, row) => sum + row.revenue - row.cost, 0); // a long line that goes on and on
\`\`\`

https://example.com/a/very/long/path/that/does/not/break/anywhere/at/all/report-2026-12-27.html`;

const project = { id: "a", name: "Site", workspace: "/work/site", current: true };
const agent = (name, title) => ({ project: "a", project_name: "Site", name, title, look: "", role: title, state: "idle", asking: false, running: [], updated_ms: 1, preview: null, program: false, model: "mock", description: "", folder: "/work/site", own_folder: false, live: [] });
const item = (id, title, extra = {}) => ({ id, board: "list", title, state: "todo", tasks: [], created_ms: 1, ...extra });
const summary = { name: "ARK", tagline: "", model: "mock", grants: [], detail: false, project, session: { id: "s", title: "Plan the week", turns: 1 }, location: { runtime: "fixture", project: "a", session: "s" }, execution_mode: "auto", execution_mode_revision: 0 };
const RPC = {
  hello: () => ({ summary, ui: {}, commands: [], seq: 0, working: [], approvals: [], runtime: "fixture" }),
  summary: () => summary, projects: () => [project], sessions: () => [summary.session], transcript: () => [],
  agents: () => [agent("writer", "Writer"), agent("research", "Senior research and competitive analysis lead")],
  agent_contacts: () => [], agent_chats: () => [], groups: () => [], plugins: () => [], computers: () => [],
  places: () => ({ here: "This computer", places: [] }), attention_all: () => ({ items: [], notes: [], away: [] }), attention: () => ({ items: [] }),
  context: () => ({ total: 0, budget: 1 }), dictation_status: () => ({ status: "unavailable" }),
  calendar_events: () => ({ events: [] }), folder_schedule: () => [],
  folder_board: () => ({
    boards: [{ id: "list", goal: "list", body: "", created_ms: 1 }, { id: "note", goal: "Ship the new pricing page and everything around it", body: "Words.", created_ms: 2 }],
    items: [item("1", "Call the bank", { due: "2026-10-27" }), item("2", "Send the invoice to the European distributor before the quarter closes and confirm receipt", { due: "2026-10-29" }), item("3", "Plan the offsite")],
    tasks: {},
  }),
  resource: () => [],
};

async function open(run, { coarse = false } = {}) {
  const context = await browser.newContext({ viewport: { width: coarse ? 390 : 1440, height: 820 }, hasTouch: coarse });
  const page = await context.newPage();
  page.setDefaultTimeout(5000);
  const errors = [];
  watchErrors(page, errors);
  await page.addInitScript(() => { Date.now = () => Date.parse("2026-10-29T12:00:00Z"); });
  await page.route("**/*", async (route) => {
    const url = new URL(route.request().url());
    if (url.pathname === "/rpc") {
      const { method, params } = route.request().postDataJSON();
      return route.fulfill({ json: { ok: true, result: RPC[method]?.(params) ?? null } });
    }
    if (url.pathname === "/session") return route.fulfill({ json: { signed_in: true, pairing: false } });
    if (url.pathname === "/events") return;
    const path = resolve(root, `.${url.pathname}`);
    if (!path.startsWith(root + sep)) return route.abort();
    const type = path.endsWith(".css") ? "text/css" : path.endsWith(".js") ? "text/javascript" : path.endsWith(".html") ? "text/html" : "application/octet-stream";
    try { await route.fulfill({ contentType: type, body: await readFile(path) }); } catch { await route.fulfill({ status: 404, body: "" }); }
  });
  try {
    await page.goto("http://ark.test/index.html");
    await page.locator("#app.ready").waitFor();
    await run(page);
    assert.deepEqual(errors, []);
  } finally {
    await context.close();
  }
}

/// The layout faults inside `selector`, as short lines.
function faults(selector) {
  const root = document.querySelector(selector);
  const coarse = matchMedia("(pointer: coarse)").matches, min = coarse ? 40 : 24;
  const out = [];
  const name = (e) => `${e.tagName.toLowerCase()}.${String(e.className).trim().split(/\s+/).join(".")} "${e.textContent.trim().slice(0, 24)}"`;
  if (document.documentElement.scrollWidth > innerWidth + 1) out.push("the page scrolls sideways");
  const box = root.getBoundingClientRect();
  const all = [...root.querySelectorAll("*")].filter((e) => !e.closest("svg, .sr-only") && e.getBoundingClientRect().width > 1 && getComputedStyle(e).visibility !== "hidden" && !e.closest("[inert]"));
  // Inside a box of its own that scrolls or cuts sideways, up to the screen's own.
  const held = (e) => { for (let p = e.parentElement; p && p !== root; p = p.parentElement) if (getComputedStyle(p).overflowX !== "visible") return true; return false; };
  for (const e of all) {
    const r = e.getBoundingClientRect(), s = getComputedStyle(e);
    if (!held(e) && (r.right > box.right + 1.5 || r.left < box.left - 1.5)) out.push(`sticks out: ${name(e)}`);
    if (/^(TD|TH)$/.test(e.tagName) && r.width < 48 && r.height > 30 && e.textContent.trim().length > 3) out.push(`squeezed: ${name(e)}`);
  }
  // A choice stays on one line, and the switcher shares its row with New.
  for (const e of all.filter((e) => e.matches(".seg"))) if (e.getBoundingClientRect().height > (coarse ? 44 : 30)) out.push(`wraps: ${name(e)}`);
  const segs = root.querySelector(".sched-head > .segs"), add = root.querySelector(".sched-head > .btn.primary");
  if (segs?.offsetParent && add?.offsetParent && (add.getBoundingClientRect().top >= segs.getBoundingClientRect().bottom)) out.push("New wraps to a row of its own");
  const controls = all.filter((e) => e.matches("button, input:not([type=hidden]), select, textarea, [role=button], [role=tab]") && getComputedStyle(e).pointerEvents !== "none" && getComputedStyle(e).opacity !== "0");
  for (const c of controls) { const r = c.getBoundingClientRect(); if (r.width < min - 0.5 || r.height < min - 0.5) out.push(`small ${Math.round(r.width)}x${Math.round(r.height)}: ${name(c)}`); }
  for (const [i, c] of controls.entries()) for (const d of controls.slice(i + 1)) {
    if (c.contains(d) || d.contains(c)) continue;
    const a = c.getBoundingClientRect(), b = d.getBoundingClientRect();
    const w = Math.min(a.right, b.right) - Math.max(a.left, b.left), h = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
    if (w <= 3 || h <= 3) continue;
    const hit = document.elementFromPoint(Math.max(a.left, b.left) + w / 2, Math.max(a.top, b.top) + h / 2);
    if (c.contains(hit) || d.contains(hit)) out.push(`overlap: ${name(c)} and ${name(d)}`);
  }
  return [...new Set(out)];
}

async function fits(page, where, selector) {
  await page.waitForTimeout(60);
  assert.deepEqual(await page.evaluate(faults, selector), [], where);
  if (shots) { await mkdir(shots, { recursive: true }); await page.screenshot({ path: `${shots}/fit-${where.replaceAll(" ", "-")}.png`, animations: "disabled" }); }
}

async function answer(page) {
  await page.evaluate(async (text) => {
    const { markdown } = await import("./js/md.js");
    const prose = document.createElement("div");
    prose.className = "prose";
    prose.innerHTML = markdown(text);
    document.querySelector(".thread").append(prose);
  }, ANSWER);
}

// The sidebar lists agents, and so Plan and Notes, only when an app draws their chats.
const agents = (page) => page.evaluate(() => window.ark.view({ id: "agent", title: "Agent", agentConversation: true, render: () => {} }));

const nav = async (page, label) => {
  const reveal = page.locator("#reveal-sidebar");
  if (await reveal.isVisible()) await reveal.click();
  await page.locator("#rail button", { hasText: label }).click();
};

const VIEWS = [
  ["plan list", "Plan", "List"], ["plan board", "Plan", "Board"], ["plan week", "Plan", "Week"], ["plan month", "Plan", "Month"], ["notes", "Notes"], ["now", "Now"],
];

async function screens(page, widths) {
  for (const width of widths) {
    await page.setViewportSize({ width, height: 820 });
    await page.reload();
    await page.locator("#app.ready").waitFor();
    await agents(page);
    await answer(page);
    await fits(page, `chat ${width}`, ".main");
    assert.ok(await page.locator(".md-table").evaluate((el) => el.scrollWidth <= el.clientWidth || getComputedStyle(el).overflowX === "auto"));
    for (const [id, view, tab] of VIEWS) {
      await nav(page, view);
      if (tab) await page.locator("#stage .seg", { hasText: tab }).click();
      await page.locator("#stage > :not([hidden])").first().waitFor();
      await fits(page, `${id} ${width}`, "#stage");
    }
    await nav(page, "Plan");
    await page.locator("#stage .seg", { hasText: "List" }).click();
    await page.locator("#stage").getByRole("button", { name: "New", exact: true }).click();
    await page.locator(".pane .task-form").waitFor();
    await page.waitForTimeout(50);
    await page.evaluate(() => Promise.allSettled(document.getAnimations().map((a) => a.finished)));
    await fits(page, `task form ${width}`, ".pane");
    // In a narrow window the pane covers the list; beside it, both are used.
    if (width > 760) await fits(page, `list beside a task ${width}`, "#stage");
    await page.locator(".pane").getByRole("button", { name: "Cancel" }).click();
    await page.keyboard.press("Meta+,");
    await page.locator("#stage .settings").waitFor();
    await fits(page, `settings ${width}`, "#stage");
  }
}

test("every screen fits windows from a phone to a wide display", () => open((page) => screens(page, [360, 760, 1024, 1440])));

test("with a finger, every control is large enough", () => open((page) => screens(page, [390]), { coarse: true }));

test("a part in the side pane is laid out by the pane's width, not the window's", () => open(async (page) => {
  await page.evaluate(() => window.ark.panel({ id: "doc", title: "Report", render: (el) => { void import("./js/md.js").then(({ markdown }) => { el.innerHTML = `<div class="prose">${markdown("| Region | Revenue | Cost | Margin | Owner | Due |\n|---|---|---|---|---|---|\n| North America | 1,204,000 | 804,000 | 33% | Valentina | 2027-01-04 |")}</div>`; }); } }));
  await page.evaluate(() => window.ark.openPanel("doc"));
  await page.locator("#pane .md-table").waitFor();
  for (const width of [320, 360, 520, 800]) {
    await page.evaluate((w) => { const app = document.querySelector("#app"); app.style.setProperty("--pw-user", `${w}px`); app.style.setProperty("--pw", `${w}px`); app.dataset.sized = ""; }, width);
    await page.waitForTimeout(300);
    await fits(page, `pane ${width}`, "#pane");
    // A view's own rules hold in the pane too.
    assert.equal(await page.evaluate(() => {
      const probe = Object.assign(document.createElement("div"), { className: "marketplace" });
      document.querySelector("#pane-body").append(probe);
      const padding = getComputedStyle(probe).paddingLeft;
      probe.remove();
      return padding === "16px";
    }), width <= 620, `a view's rules in a ${width} pane`);
    // The grip stays a thin edge: it must never cover the pane.
    assert.ok(await page.locator(".pane-grip").evaluate((el) => el.getBoundingClientRect().width <= 8));
  }
}));
