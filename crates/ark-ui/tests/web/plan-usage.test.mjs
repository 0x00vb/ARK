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

const now = () => Math.floor(Date.now() / 1000);
const today = () => Math.floor((Date.now() - new Date().getTimezoneOffset() * 60000) / 86400000);
const week = (used, extra = {}) => ({ minutes: 10080, used_percent: used, resets_at: now() + 4 * 86400, ...extra });
const uses = () => [
  { agent: "engineer", model: "sonnet", day: today(), share: 46 },
  { agent: "cto", model: "opus", day: today() - 1, share: 31 },
  { model: "sonnet", day: today(), share: 23 },
];
const claude = (windows, extra = {}) => ({ account: "claude", name: "Claude", reported_ms: Date.now(), windows, uses: uses(), ...extra });
const codex = { account: "codex", name: "Codex", windows: [], uses: [] };
const near = () => [claude([{ minutes: 300, used_percent: 35, resets_at: now() + 3600 }, week(84, { runs_out: now() + 86400 })]), codex];

// The real page over a runtime that answers `plan_usage` with `plans`.
async function fixture({ plans = [], colorScheme = "light", width = 1100 }, run) {
  const project = { id: "a", name: "Orders", workspace: "/orders" };
  const chat = { id: "chat-a", title: "This week's orders", project: "a" };
  const summary = { name: "Orders", tagline: "", model: "mock", grants: [], project, session: { ...chat, turns: 0 }, location: { runtime: "fixture", project: "a", session: chat.id }, execution_mode: "auto", execution_mode_revision: 0 };
  const errors = [];
  const rpc = (method) => {
    if (method === "hello") return { summary, ui: {}, commands: [], seq: 0, working: [], approvals: [], runtime: "fixture", file_kinds: {}, kind_nouns: {} };
    if (method === "summary") return summary;
    if (method === "projects") return [{ ...project, current: true }];
    if (method === "sessions") return [{ ...chat, turns: 0, updated_at: Date.now() }];
    if (method === "plan_usage") return { today: today(), plans };
    if (["transcript", "plugins", "computers", "agents"].includes(method)) return [];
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
      if (req.url === "/events") { res.writeHead(200, { "content-type": "text/event-stream" }); res.write(": ready\n\n"); return; }
      if (req.url === "/session") { res.setHeader("content-type", "application/json"); res.end(JSON.stringify({ signed_in: true, pairing: false })); return; }
      if (req.url === "/rpc") {
        let body = ""; for await (const chunk of req) body += chunk;
        res.setHeader("content-type", "application/json"); res.end(JSON.stringify({ ok: true, result: rpc(JSON.parse(body).method) })); return;
      }
      const pathname = new URL(req.url, "http://fixture").pathname;
      const path = resolve(root, `.${pathname === "/" ? "/index.html" : pathname}`);
      assert.ok(path.startsWith(root.endsWith(sep) ? root : root + sep));
      res.setHeader("content-type", path.endsWith(".js") ? "text/javascript" : path.endsWith(".css") ? "text/css" : "text/html");
      res.end(await readFile(path));
    } catch (error) { res.writeHead(500, { "content-type": "application/json" }); res.end(JSON.stringify({ ok: false, error: error.message })); }
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const context = await browser.newContext({ viewport: { width, height: 760 }, colorScheme });
  const page = await context.newPage(); page.setDefaultTimeout(5000);
  page.on("pageerror", (error) => errors.push(error.message));
  try {
    await page.goto(`http://127.0.0.1:${server.address().port}/index.html`);
    await page.locator("#input").waitFor();
    await run(page);
    assert.deepEqual(errors, []);
  } finally {
    await context.close(); server.closeAllConnections(); await new Promise((ok) => server.close(ok));
  }
}

const shot = async (page, name) => {
  if (!pictures) return;
  await mkdir(pictures, { recursive: true });
  await page.screenshot({ path: resolve(pictures, `${name}.png`) });
};
const openUsage = async (page) => {
  await page.keyboard.press(process.platform === "darwin" ? "Meta+," : "Control+,");
  await page.locator('.settings-list [data-page="usage"]').click();
  await page.locator(".usage-page[data-ready]").waitFor();
};
const wide = (page) => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);

for (const [name, options] of [["light", {}], ["dark", { colorScheme: "dark" }], ["390", { width: 390 }], ["dark-390", { colorScheme: "dark", width: 390 }]]) {
  test(`near the limit: the line, then the page (${name})`, () => fixture({ plans: near(), ...options }, async (page) => {
    const line = page.locator(".usage-line");
    await line.waitFor();
    assert.match(await line.textContent(), /^At today's pace, Claude runs out .+, before it resets .+\./);
    assert.ok(await wide(page) <= 0);
    await shot(page, `line-${name}`);
    await line.getByRole("button", { name: "Usage" }).click();
    const view = page.locator(".usage-page[data-ready]");
    await view.waitFor();
    const text = await view.textContent();
    for (const part of ["35% used", "84% used", "At today's pace it runs out", "No numbers yet. They arrive with the next reply.", "engineer", "Chats", "Use outside ARK or on your other computers counts in the percentage, not in the lists."]) assert.ok(text.includes(part), part);
    await view.getByRole("button", { name: "Model" }).click();
    await view.getByText("Sonnet", { exact: true }).waitFor();
    assert.ok((await view.textContent()).includes("69%"));
    await view.getByRole("button", { name: "Day" }).click();
    await view.getByText("Yesterday", { exact: true }).waitFor();
    assert.ok(await wide(page) <= 0);
    await shot(page, `page-${name}`);
  }));
}

test("closing the line keeps it closed until that window resets", () => {
  const plans = near();
  return fixture({ plans }, async (page) => {
    const line = page.locator(".usage-line");
    await line.waitFor();
    // It goes at once: the computer has not answered yet.
    let answer;
    const held = new Promise((ok) => { answer = ok; });
    await page.route("**/rpc", async (route) => {
      if (route.request().postData().includes("plan_usage")) await held;
      await route.continue();
    });
    await line.getByRole("button", { name: "Close" }).click();
    assert.equal(await line.isVisible(), false);
    answer();
    await page.unrouteAll({ behavior: "wait" });
    const read = page.waitForResponse((response) => response.request().postData()?.includes("plan_usage"));
    await page.reload();
    await (await read).finished();
    await page.waitForTimeout(100);
    assert.equal(await line.isVisible(), false);
    plans[0].windows[1].resets_at += 7 * 86400;
    await page.reload();
    await line.waitFor();
  });
});

// The start screen and an agent's chat draw their composer with `chatView`.
test("the line is above the composer on the start screen and in agent chats", () => fixture({ plans: near() }, async (page) => {
  await page.locator(".usage-line").waitFor();
  await page.evaluate(async () => {
    const { firstScreen } = await import("./js/first.js");
    const box = (id) => document.body.appendChild(Object.assign(document.createElement("div"), { id }));
    box("start").append(firstScreen(window.ark, { location: () => ({}), start: async () => true }).el);
    window.agentChat = window.ark.chatView(box("agent"), { submit() {} });
  });
  for (const id of ["#start", "#agent"]) {
    const line = page.locator(`${id} .usage-line`);
    await line.waitFor({ state: "attached" });
    assert.match(await line.textContent(), /^At today's pace, Claude runs out /, id);
    assert.ok(await line.evaluate((el) => !el.hidden && !!(el.compareDocumentPosition(el.parentElement.querySelector("form.composer")) & Node.DOCUMENT_POSITION_FOLLOWING)), id);
  }
  // Closed in one, closed in all.
  await page.locator("#agent .usage-close").evaluate((button) => button.click());
  assert.deepEqual(await page.locator(".usage-line").evaluateAll((lines) => lines.map((el) => el.hidden)), [true, true, true]);
  await page.evaluate(() => window.agentChat.dispose());
}));

// Codex names every window as a bucket, most of them `codex`.
for (const [title, name, bucket, said] of [
  ["its own bucket is the plan, named once", "Codex", "codex", "Codex 5 hours"],
  ["and once beside the account's name", "Codex, Work", "codex", "Codex, Work 5 hours"],
  ["another bucket keeps its name and gets the length", "Codex", "Reviews", "Codex Reviews 5 hours"],
]) {
  const windows = [
    { bucket, minutes: 300, used_percent: 40, resets_at: now() + 3600, runs_out: now() + 600 },
    week(84, { bucket, runs_out: now() + 86400 }),
  ];
  test(`several Codex windows run out: ${title}`, () => fixture({ plans: [{ ...codex, name, reported_ms: Date.now(), windows }] }, async (page) => {
    const line = page.locator(".usage-line");
    await line.waitFor();
    const text = await line.locator(".usage-words").textContent();
    assert.ok(text.startsWith(`At today's pace, ${said} runs out `), text);
  }));
}

test("nothing used", () => fixture({}, async (page) => {
  await openUsage(page);
  await page.getByText("Nothing used yet.", { exact: true }).waitFor();
  assert.equal(await page.locator(".usage-line:visible").count(), 0);
  await shot(page, "page-nothing");
}));

test("reached, a full one-model window, stale and reset", () => fixture({ plans: [
  claude([week(100), week(100, { bucket: "Reviews" }), { minutes: 300, used_percent: 90, resets_at: now() - 60 }], { reported_ms: Date.now() - 3600000 }),
] }, async (page) => {
  assert.match(await page.locator(".usage-line").textContent(), /^Reviews is full until .+\./);
  await openUsage(page);
  const text = await page.locator(".usage-page").textContent();
  for (const part of ["Limit reached.", "Reviews is full until", "Last reported"]) assert.ok(text.includes(part), part);
  assert.ok(!text.includes("90% used"), "a window that reset shows no percent");
  await shot(page, "page-reached");
}));
