// An agent's own copy of the folder: a line over its chat with the branch and what changed, and
// the view that shows the diffs, says why they cannot be brought, and brings them.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer } from "node:http";
import { mkdir, readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";

import { webkit } from "./browser.mjs";
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
const shots = process.env.ARK_UI_SHOTS;
const types = { ".js": "text/javascript", ".css": "text/css" };
let browser, server, base;

const html = `<!doctype html><meta name="viewport" content="width=device-width, initial-scale=1"><link rel="stylesheet" href="/app.css">
<style>html, body { height: 100%; margin: 0; } main { height: 100%; display: flex; } #host { flex: 1; min-width: 0; display: flex; } #host > * { flex: 1; min-width: 0; } #side { width: 420px; padding: 12px; overflow: auto; } #side:empty { display: none; }</style>
<main><div id="host"></div><div id="side"></div></main>
<script type="module">
import { chatView } from "/js/chat-view.js";
const diff = "diff --git a/src/total.js b/src/total.js\\n--- a/src/total.js\\n+++ b/src/total.js\\n@@ -1,2 +1,2 @@\\n export const total = (a) =>\\n-  a.length;\\n+  a.reduce((sum, x) => sum + x, 0);\\n";
const added = "diff --git a/notes.md b/notes.md\\n--- /dev/null\\n+++ b/notes.md\\n@@ -0,0 +1,1 @@\\n+Total adds the prices.\\n";
const state = window.state = {
  copies: { cto: { branch: "ark/cto", into: "main", seen: "s1", state: "ready", working: false, says: null,
    files: [{ path: "src/total.js", kind: "changed", diff }, { path: "notes.md", kind: "added", diff: added }] } },
  calls: [], toasts: [], orch: [], fail: "", target: { project: "p", agent: "cto", session: "c1", name: "CTO" },
};
let view = null;
window.api = {
  call: async (method, params) => {
    if (method !== "agent_copy") return [];
    state.calls.push(params);
    if (params.bring) {
      if (state.fail) throw new Error(state.fail);
      const brought = state.copies[params.agent].files.length;
      state.copies[params.agent] = null;
      return { brought };
    }
    const held = params.session === state.elsewhere ? null : state.copies[params.agent];
    return { copy: structuredClone(held || null) };
  },
  openSide(id, title, make, params) {
    if (view) return view.update(params);
    document.getElementById("side").replaceChildren();
    const el = document.createElement("div");
    document.getElementById("side").append(el);
    view = make(el, window.api, params);
  },
  toast: (text) => state.toasts.push(text),
  on(name, fn) { if (name === "ark:orch") state.orch.push(fn); return () => {}; },
  openFile() {}, popover() {}, ready() {}, pendingPlace: () => null, hereName: () => "This computer",
  dictationRoute: () => ({ place: "", session: "s", runtime: "fixture" }),
  summary: () => ({ session: { id: "s" }, location: { runtime: "fixture", project: "p", session: "s" } }),
};
window.ark = window.api;
window.view = chatView(document.getElementById("host"), window.api, { submit: async () => {}, exchanges: () => state.target });
window.view.render([{ key: "task:t1", input: "Add the prices", answer: "The total adds the prices now." }]);
window.ready = true;
</script>`;

before(async () => {
  browser = await webkit.launch({ headless: true });
  server = createServer(async (req, res) => {
    const { pathname } = new URL(req.url, "http://x");
    if (pathname === "/t.html") { res.setHeader("content-type", "text/html"); return res.end(html); }
    const file = resolve(root, `.${pathname}`);
    if (!file.startsWith(root + sep)) return res.writeHead(403).end();
    try {
      const body = await readFile(file);
      res.setHeader("content-type", types[file.slice(file.lastIndexOf("."))] || "application/octet-stream");
      res.end(body);
    } catch { res.writeHead(404).end(); }
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  base = `http://127.0.0.1:${server.address().port}`;
});
after(async () => { await browser?.close(); server?.close(); });

async function open(run, { width = 1200, theme = "light" } = {}) {
  const context = await browser.newContext({ viewport: { width, height: 700 }, colorScheme: theme });
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  try {
    await page.goto(`${base}/t.html`);
    await page.waitForFunction(() => window.ready);
    await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme);
    await run(page);
    assert.deepEqual(errors, []);
  } finally { await context.close(); }
}
const line = (page) => page.locator(".dock .place-line");
const button = (page, name) => page.getByRole("button", { name, exact: true });
const shot = async (page, name) => {
  if (!shots) return;
  await mkdir(shots, { recursive: true });
  await page.waitForTimeout(300);
  await page.screenshot({ path: resolve(shots, `${name}.png`), animations: "disabled" });
};
const set = (page, change) => page.evaluate((c) => Object.assign(window.state.copies.cto, c), change);

for (const theme of ["light", "dark"]) test(`the line says the branch, and Review shows the changes before one button brings them (${theme})`, () => open(async (page) => {
  await line(page).waitFor();
  assert.equal(await line(page).locator(".place-line-text").textContent(), "ark/cto\u00a0· 2 files changed");
  assert.equal((await page.evaluate(() => window.state.calls[0])).diffs, undefined, "the line reads no diff");
  await button(page, "Review").click();
  await page.locator(".turn-diff section").first().waitFor();
  assert.deepEqual(await page.locator(".turn-diff .git-ln[data-kind=add] .git-code").allTextContents(), ["  a.reduce((sum, x) => sum + x, 0);", "Total adds the prices."]);
  assert.equal(await page.locator(".turn-diff-tag").innerText(), "New");
  await shot(page, `copy-review-${theme}`);
  await button(page, "Bring to main").click();
  await page.getByText("No changes to bring.").waitFor();
  await line(page).waitFor({ state: "hidden" });
  assert.deepEqual(await page.evaluate(() => [window.state.toasts, window.state.calls.filter((c) => c.bring)]), [["2 files brought into main"], [{ project: "p", agent: "cto", session: "c1", bring: "s1" }]]);
}, { theme }));

test("a conflict is named, cannot be brought, and is handed to the agent unsent", () => open(async (page) => {
  await set(page, { state: "conflict", conflicts: ["src/total.js"], says: "You and the agent changed the same lines of src/total.js." });
  await button(page, "Review").click();
  await page.getByText("You and the agent changed the same lines of src/total.js.").waitFor();
  assert.equal(await button(page, "Bring to main").isDisabled(), true);
  await shot(page, "copy-conflict");
  await button(page, "Ask CTO").click();
  assert.equal(await page.locator("textarea").inputValue(), "Merge main into ark/cto and settle the conflicts in src/total.js.");
}));

test("work under way and the person's own changes hold the button, and Look again reads again", () => open(async (page) => {
  await set(page, { working: true, says: "The agent is still working." });
  await button(page, "Review").click();
  await page.getByText("The agent is still working.").waitFor();
  assert.equal(await button(page, "Bring to main").isDisabled(), true);
  await set(page, { working: false, state: "unsaved", unsaved: ["src/total.js"], says: "Commit your own changes to src/total.js first." });
  await button(page, "Look again").click();
  await page.getByText("Commit your own changes to src/total.js first.").waitFor();
  assert.equal(await button(page, "Bring to main").isDisabled(), true);
  await set(page, { state: "ready", says: null });
  await button(page, "Look again").click();
  await page.waitForFunction(() => !document.querySelector(".turn-diff-all").disabled);
}));

for (const [state, more, says, ask] of [
  ["unfinished", {}, "The agent stopped in the middle of a merge or a rebase. Ask it to finish.", "You stopped in the middle of a merge or a rebase. Finish it, or undo it without losing your work."],
  ["repository", { repositories: ["tool/"] }, "ARK cannot bring a repository inside another one: tool/.", "tool/ is a repository of its own inside mine. If its files belong here, make them plain files of this repository and commit them. If not, move it out of the folder."],
]) test(`with no file to show (${state}) the view still says why, and hands it to the agent unsent`, () => open(async (page) => {
  await set(page, { state, ...more, says, files: [] });
  await page.evaluate(() => window.view.refreshExchanges());
  await page.waitForFunction(() => document.querySelector(".place-line-text").textContent === "ark/cto");
  await button(page, "Review").click();
  await page.getByText(says).waitFor();
  assert.equal(await button(page, "Bring to main").isDisabled(), true);
  await shot(page, `copy-${state}`);
  await button(page, "Ask CTO").click();
  assert.equal(await page.locator("textarea").inputValue(), ask);
}));

test("files that could not be put back are named, and only looking again helps", () => open(async (page) => {
  const says = "It stopped halfway, and these files of your folder could not be put back: d/new. Free some space, close what uses git there, and look again.";
  await set(page, { state: "halfway", halfway: ["d/new"], says, files: [] });
  await page.evaluate(() => window.view.refreshExchanges());
  await button(page, "Review").click();
  await page.getByText(says).waitFor();
  assert.equal(await button(page, "Ask CTO").count(), 0);
  await shot(page, "copy-halfway");
  await set(page, { state: "nothing", says: null });
  await button(page, "Look again").click();
  await page.getByText("No changes to bring.").waitFor();
}));

test("a refused bring says why and shows what there is now", () => open(async (page) => {
  await button(page, "Review").click();
  await page.locator(".turn-diff section").first().waitFor();
  await page.evaluate(() => { window.state.fail = "The files changed since you looked. Look again."; window.state.copies.cto.files.pop(); });
  await button(page, "Bring to main").click();
  await page.waitForFunction(() => document.querySelectorAll(".turn-diff section").length === 1);
  assert.deepEqual(await page.evaluate(() => window.state.toasts), ["The files changed since you looked. Look again."]);
}));

test("the line follows the chat on screen and the agents' news, and is not there without a copy", () => open(async (page) => {
  await line(page).waitFor();
  await page.evaluate(() => { window.state.target = { project: "p", agent: "cmo", name: "CMO" }; void window.view.refreshExchanges(); });
  await line(page).waitFor({ state: "hidden" });
  await page.evaluate(() => { window.state.copies.cmo = { branch: "ark/cmo", into: "main", seen: "s", state: "nothing", working: true, says: null, files: [] }; window.state.orch.forEach((fn) => fn({})); });
  await line(page).waitFor();
  assert.equal(await line(page).innerText(), "ark/cmo");
  assert.equal(await button(page, "Review").count(), 0);
}));

test("another chat of the agent does not show this one's work", () => open(async (page) => {
  await line(page).waitFor();
  for (const session of ["c2", ""]) {
    await page.evaluate((session) => { window.state.elsewhere = session; window.state.target = { ...window.state.target, session }; void window.view.refreshExchanges(); }, session);
    await line(page).waitFor({ state: "hidden" });
    assert.equal(await page.evaluate(() => window.state.calls.at(-1).session), session);
    await page.evaluate(() => { window.state.target = { ...window.state.target, session: "c1" }; void window.view.refreshExchanges(); });
    await line(page).waitFor();
  }
}));

test("at 390 px the line and its button fit", () => open(async (page) => {
  await set(page, { branch: "ark/a-very-long-branch-name-that-an-agent-chose-for-itself" });
  await page.evaluate(() => window.view.refreshExchanges());
  await page.waitForFunction(() => document.querySelector(".place-line").textContent.includes("very-long"));
  const box = await line(page).evaluate((el) => [el.scrollWidth <= el.clientWidth, document.documentElement.scrollWidth <= innerWidth]);
  assert.deepEqual(box, [true, true]);
  assert.ok((await line(page).boundingBox()).height < 60, "one row");
  await shot(page, "copy-line-390");
}, { width: 390 }));
