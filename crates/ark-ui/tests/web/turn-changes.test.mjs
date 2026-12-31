// What an answer changed is one line that opens its diff beside the chat; what it made to open
// or send stays a card. The real page over a runtime that keeps a turn's calls and artifacts.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer } from "node:http";
import { mkdir, readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";
import { watchErrors } from "./page-errors.mjs";

import { webkit } from "./browser.mjs";
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
const shots = process.env.ARK_UI_SHOTS;
let browser;
before(async () => { browser = await webkit.launch({ headless: true }); });
after(async () => { await browser?.close(); });

const ARTIFACTS = {
  a0: ["src/total.js", "export function total(items) {\n  let sum = 0;\n  for (const item of items) sum += item.price;\n  return sum;\n}\n"],
  a1: ["src/total.js", "export function total(items) {\n  return items.reduce((sum, item) => sum + item.price * item.quantity, 0);\n}\n"],
  b1: ["tests/total.test.js", "import { total } from \"../src/total.js\";\n\ntest(\"counts quantity\", () => {\n  expect(total([{ price: 2, quantity: 3 }])).toBe(6);\n});\n"],
  c0: ["old.config.json", "{\n  \"legacy\": true\n}\n"],
};
const EDIT = { kind: "result", call: "c1", files: ["src/total.js"], before: [{ path: "src/total.js", artifact: "a0" }] };
const NEW = { kind: "result", call: "c2", files: ["tests/total.test.js"] };
const DROP = { kind: "result", call: "c3", files: [], before: [{ path: "old.config.json", artifact: "c0" }] };
const PRODUCED = { c1: ["a1", "a0"], c2: ["b1"], c3: ["c0"] };
const rows = (results) => results.flatMap((r) => [{ kind: "tool", call: r.call, action: "files.write", label: `Writing ${r.files[0] || r.before[0].path}` }, r]);

// `far`: the chat is an agent's, mounted as Desktop mounts it, on another computer.
// The host's restore as `Engine::restore_file` does it, over the version each file is at now.
function folder(results) {
  const now = new Map(), records = new Map(), fail = new Set();
  for (const r of results) {
    for (const path of r.files) now.set(path, Object.keys(ARTIFACTS).filter((id) => ARTIFACTS[id][0] === path).at(-1));
    for (const b of r.before || []) if (!r.files.includes(b.path)) now.set(b.path, null);
  }
  const restore = ({ artifact, expect, force, check }) => {
    const path = ARTIFACTS[artifact][0], is = now.get(path) ?? null, last = records.get(path);
    if (check) return { restored: last?.to === artifact && is === artifact, undo: last?.undo ?? null };
    if (fail.has(path)) throw Error(`${path} is read-only`);
    if (is === artifact) return { state: "done", path, undo: last?.undo ?? null };
    if (!force && is !== expect) return { state: "changed", path };
    records.set(path, { to: artifact, undo: is });
    now.set(path, artifact);
    return { state: "done", path, undo: is };
  };
  return { now, fail, restore };
}

async function fixture(run, { results = [EDIT, NEW, DROP], answer = "Done. The total counts quantities now.", width = 1280, theme = "light", ended = {} } = {}) {
  const project = { id: "a", name: "Shop", workspace: "/shop" };
  const location = { runtime: "fixture", project: "a", session: "chat-a" };
  const summary = { name: "Shop", tagline: "", model: "mock", grants: [], project, session: { id: "chat-a", title: "Totals", project: "a", turns: 1 }, location, execution_mode: "auto", execution_mode_revision: 0 };
  const turns = [{ index: 0, input: "Count quantities in the total and add a test.", answer, activity: rows(results), ...ended }];
  const errors = [], calls = [];
  const disk = folder(results);
  const rpc = async (method, params) => {
    calls.push({ method, params });
    if (method === "hello") return { summary, ui: {}, commands: [], seq: 0, working: [], approvals: [], runtime: "fixture", file_kinds: { md: "markdown", xlsx: "sheet", pdf: "pdf" }, kind_nouns: { sheet: "Spreadsheet", markdown: "Markdown document", pdf: "PDF" } };
    if (method === "summary") return summary;
    if (method === "transcript") return turns;
    if (method === "projects") return [{ ...project, current: true }];
    if (method === "sessions") return [{ ...summary.session, updated_at: Date.now() }];
    if (method === "folder_sections") return { sections: [], offers: [] };
    if (method === "folder_plugins") return { plugins: [] };
    if (["agents", "plugins", "computers", "groups"].includes(method)) return [];
    if (method === "places") return { here: "This computer", places: [] };
    if (method === "attention_all") return { items: [], notes: [], away: [] };
    if (method === "dictation_status") return { status: "unavailable" };
    if (method === "context") return { total: 0, budget: 64000 };
    if (method === "resource") {
      const { ref, operation: { kind, input } } = params;
      if (kind === "call_detail") return { invocation: { produced: PRODUCED[results[input.n - 1]?.call] || [] } };
      if (kind === "artifact") {
        const [path, text] = ARTIFACTS[ref.id];
        return { artifact: { id: ref.id, name: path.split("/").pop(), path }, text, total: text.length };
      }
      if (kind === "file_restore") return disk.restore(input);
      if (["subscribe", "unsubscribe", "focus"].includes(kind)) return {};
      return [];
    }
    return {};
  };
  const server = createServer(async (req, res) => {
    try {
      if (req.url === "/manifest.webmanifest") return res.end("{}");
      if (req.url === "/events") { res.writeHead(200, { "content-type": "text/event-stream" }); res.write(": ready\n\n"); return; }
      if (req.url === "/session") return res.end(JSON.stringify({ signed_in: true }));
      if (req.url === "/rpc") {
        let body = ""; for await (const chunk of req) body += chunk;
        const { method, params } = JSON.parse(body);
        res.setHeader("content-type", "application/json"); return res.end(JSON.stringify({ ok: true, result: await rpc(method, params) }));
      }
      const pathname = new URL(req.url, "http://fixture").pathname;
      const path = resolve(root, `.${pathname === "/" ? "/index.html" : pathname}`);
      assert.ok(path.startsWith(root + sep));
      res.setHeader("content-type", path.endsWith(".js") ? "text/javascript" : path.endsWith(".css") ? "text/css" : "text/html");
      res.end(await readFile(path));
    } catch { res.statusCode = 404; res.end(); }
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const context = await browser.newContext({ viewport: { width, height: 820 }, deviceScaleFactor: shots ? 2 : 1, colorScheme: theme });
  await context.addInitScript((mode) => localStorage.setItem("ark-theme", mode), theme);
  const page = await context.newPage(); page.setDefaultTimeout(5000);
  watchErrors(page, errors);
  try {
    await page.goto(`http://127.0.0.1:${server.address().port}/index.html`);
    await page.locator(".turn .answer").waitFor();
    await run(page, { calls, disk });
    assert.deepEqual(errors, []);
  } finally {
    await context.close(); server.closeAllConnections(); await new Promise((ok) => server.close(ok));
  }
}

const resources = (calls, kind) => calls.filter((c) => c.method === "resource" && c.params.operation.kind === kind);
const line = (page) => page.locator(".turn-changes");
const open = async (page) => {
  await line(page).click();
  await page.locator(".turn-diff section").first().waitFor();
};
const shot = async (page, name) => {
  if (!shots) return;
  await mkdir(shots, { recursive: true });
  await page.waitForTimeout(400);
  await page.screenshot({ path: resolve(shots, `${name}.png`), animations: "disabled" });
};

for (const theme of ["light", "dark"]) test(`changed files are one line that opens their diff (${theme})`, () => fixture(async (page, { calls }) => {
  assert.equal(await line(page).innerText(), "3 files changed");
  assert.equal(await page.locator(".file-card").count(), 0);
  assert.equal(resources(calls, "artifact").length + resources(calls, "call_detail").length, 0, "drawing the chat reads nothing");
  await shot(page, `changes-line-${theme}`);
  await open(page);
  assert.deepEqual(await page.locator(".turn-diff-head").allInnerTexts().then((t) => t.map((x) => x.replace(/\s+/g, " ").trim())),
    ["total.js src Restore", "total.test.js tests New", "old.config.json Removed Restore"]);
  const name = page.locator(".turn-diff-name").first();
  assert.equal(await page.locator(`[id="${await name.getAttribute("aria-controls")}"] .git-lines`).count(), 1);
  const first = page.locator(".turn-diff section").first();
  assert.deepEqual(await first.locator('.git-ln[data-kind="del"] .git-code').allTextContents(), ["  let sum = 0;", "  for (const item of items) sum += item.price;", "  return sum;"]);
  assert.deepEqual(await first.locator('.git-ln[data-kind="add"] .git-code').allTextContents(), ["  return items.reduce((sum, item) => sum + item.price * item.quantity, 0);"]);
  assert.equal(await page.locator(".turn-diff section").nth(1).locator('.git-ln[data-kind="add"]').count(), 5);
  assert.equal(await page.locator(".turn-diff section").nth(2).locator('.git-ln[data-kind="del"]').count(), 3);
  assert.doesNotMatch(await page.locator(".turn-diff").innerText(), /@@/);
  // A long line scrolls inside its own block; the pane does not.
  const wide = await first.locator(".git-lines").evaluate((el) => { const cut = el.scrollWidth > el.clientWidth; el.scrollLeft = 80; const moved = el.scrollLeft; el.scrollLeft = 0; return [cut, moved, el.closest(".pane-view").scrollWidth <= el.closest(".pane-view").clientWidth]; });
  assert.deepEqual(wide, [true, 80, true]);
  await shot(page, `changes-open-${theme}`);
}, { theme }));

for (const theme of ["light", "dark"]) test(`a stopped chat goes on with one press (${theme})`, () => fixture(async (page, { calls }) => {
  const go = page.getByRole("button", { name: "Continue", exact: true });
  assert.equal(await page.getByText("Stopped.", { exact: true }).count(), 1);
  assert.equal(await go.count(), 1);
  await shot(page, `continue-after-stop-${theme}`);
  await go.click();
  await go.waitFor({ state: "detached" });
  assert.deepEqual(calls.filter((c) => c.method === "send").map((c) => c.params.text), ["Continue"]);
}, { theme, results: [EDIT], answer: "The total counts quantities now.", ended: { cancelled: true, resume: true, activity: [...rows([EDIT]), { kind: "stopped", label: "Stopped.", tone: "warning" }] } }));

for (const theme of ["light", "dark"]) test(`a run a restart cut says so with its steps folded (${theme})`, () => fixture(async (page) => {
  assert.equal(await page.locator(".work-summary").innerText(), "Interrupted before it finished.");
  assert.equal(await page.locator('.work[data-open="true"]').count(), 0);
  await shot(page, `interrupted-then-done-${theme}`);
}, { theme, results: [EDIT], answer: "The total counts quantities now.", ended: { activity: [{ kind: "stopped", label: "Interrupted before it finished.", tone: "warning" }, ...rows([EDIT])] } }));

test("a chat that cannot go on offers no Continue", () => fixture(async (page) => {
  assert.equal(await page.getByRole("button", { name: "Continue", exact: true }).count(), 0);
}, { results: [EDIT] }));

const restores = (calls) => resources(calls, "file_restore").map((c) => c.params.operation.input).filter((i) => !i.check);
const button = (page, name) => page.getByRole("button", { name, exact: true });

test("one file is one line, and its Restore puts it back and undoes", () => fixture(async (page, { calls }) => {
  assert.equal(await line(page).innerText(), "1 file changed");
  await open(page);
  assert.equal(await page.locator(".turn-diff-all").count(), 0, "one file needs no Restore all");
  await button(page, "Restore total.js").click();
  await button(page, "Undo restore of total.js").click();
  await button(page, "Restore total.js").waitFor();
  assert.deepEqual(restores(calls), [{ artifact: "a0", expect: "a1" }, { artifact: "a1", expect: "a0" }]);
}, { results: [EDIT] }));

test("a file changed since the answer is left alone until the person says so again", () => fixture(async (page, { calls, disk }) => {
  await open(page);
  disk.now.set("src/total.js", "later");
  await button(page, "Restore total.js").click();
  await page.getByText("This file changed since this answer.").waitFor();
  assert.equal(disk.now.get("src/total.js"), "later", "nothing was written");
  await button(page, "Restore total.js anyway").click();
  await button(page, "Undo restore of total.js").waitFor();
  assert.equal(disk.now.get("src/total.js"), "a0");
  assert.deepEqual(restores(calls).at(-1), { artifact: "a0", force: true });
}, { results: [EDIT] }));

test("Undo is still offered after the window is loaded again, and brings back what was replaced", () => fixture(async (page, { disk }) => {
  await open(page);
  disk.now.set("src/total.js", "a1");
  await button(page, "Restore total.js").click();
  await button(page, "Undo restore of total.js").waitFor();
  await page.reload();
  await page.locator(".turn .answer").waitFor();
  await open(page);
  await button(page, "Undo restore of total.js").click();
  await button(page, "Restore total.js").waitFor();
  assert.equal(disk.now.get("src/total.js"), "a1");
}, { results: [EDIT] }));

test("Restore all restores what it can, names what changed or failed, and leaves new files", () => fixture(async (page, { disk }) => {
  await open(page);
  await page.getByText("New files stay: tests/total.test.js.").waitFor();
  disk.now.set("src/total.js", "later");
  disk.fail.add("tests/none");
  await button(page, "Restore all").click();
  await page.getByText("Left as they are, changed since: src/total.js.").waitFor();
  assert.equal(disk.now.get("old.config.json"), "c0", "the other one was restored");
  assert.equal(await button(page, "Restore all").count(), 1);
}));

test("one restore that fails does not hide the rest", () => fixture(async (page, { disk }) => {
  await open(page);
  disk.fail.add("src/total.js");
  await button(page, "Restore all").click();
  await page.getByText("Could not restore: src/total.js.").waitFor();
  assert.equal(disk.now.get("old.config.json"), "c0");
}));

test("with no side pane each file is still there to open", () => fixture(async (page) => {
  await page.evaluate(async () => {
    const { Thread } = await import("./js/conversation.js");
    window.opened = [];
    const root = document.createElement("div");
    root.id = "bare";
    document.querySelector(".main").append(root);
    const thread = new Thread(root, root, { openFile: (path) => window.opened.push(path), call: async () => ({}), toast() {} }, { inspect: false });
    thread.renderStored([{ input: "go", index: 0, answer: "Done.", activity: [{ kind: "result", files: ["src/total.js"] }] }]);
    const own = window.ark.summary().location;
    const mount = document.createElement("div");
    mount.id = "bare-agent";
    document.querySelector(".main").append(mount);
    const base = Object.create(window.ark);
    base.openSide = undefined;
    base.at = () => base;
    base.openFile = (path) => window.opened.push(path);
    const { chatView } = await import("./js/chat-view.js");
    chatView(mount, base, { submit: async () => {}, location: () => own, fileLocation: () => own }).render([{ key: "t", input: "go", answer: "Done.", activity: [{ kind: "result", files: ["src/total.js"] }] }]);
  });
  for (const id of ["#bare", "#bare-agent"]) await page.locator(`${id} .file-card`, { hasText: "total" }).click();
  assert.deepEqual(await page.evaluate(() => window.opened), ["src/total.js", "src/total.js"]);
}));

test("the diff of the largest file read is made quickly", () => fixture(async (page) => {
  const times = await page.evaluate(async () => {
    const { unified } = await import("./js/diff.js");
    const many = (make) => Array.from({ length: 30000 }, (_, i) => make(i)).join("\n").slice(0, 512 * 1024);
    const cases = {
      rewritten: [many((i) => `old line ${i}`), many((i) => `new line ${i}`)],
      repeated: [many((i) => (i % 2 ? "}" : "{")), many((i) => (i % 3 ? "}" : "{"))],
      blank: [many(() => ""), many((i) => (i % 40 ? "" : "x"))],
      short: [many((i) => "a"), many((i) => (i % 25 ? "a" : "b"))],
      // Long equal runs between many changes: each step of the search walks far.
      spaced: ["a\n".repeat(262000), ("a\n".repeat(64) + "b\n").repeat(4000)],
    };
    return Object.entries(cases).map(([name, [a, b]]) => {
      const start = performance.now();
      const out = unified(a, b);
      return [name, Math.round(performance.now() - start), out.length > 0];
    });
  });
  console.log("diff of 512 KB, ms:", JSON.stringify(times));
  for (const [name, ms, some] of times) assert.ok(some && ms < 500, `${name}: ${ms} ms`);
}));

test("with no new file the button restores all", () => fixture(async (page) => {
  await open(page);
  await button(page, "Restore all").waitFor();
  assert.equal(await page.getByText("New files stay").count(), 0);
}, { results: [EDIT, DROP] }));

test("what was made to open or send stays a card beside the line", () => fixture(async (page) => {
  assert.equal(await line(page).innerText(), "1 file changed");
  assert.deepEqual(await page.locator(".file-card").evaluateAll((els) => els.map((e) => e.title)), ["prices.xlsx", "report.md", "offer.pdf"]);
}, { results: [EDIT, { kind: "result", call: "c2", files: ["prices.xlsx", "report.md", "offer.pdf"] }] }));

test("an agent's chat on another computer reads its changes there", () => fixture(async (page, { calls }) => {
  await page.evaluate(() => {
    const mount = document.createElement("div");
    mount.id = "agent";
    mount.style.cssText = "position:fixed;inset:0 auto 0 0;width:600px;z-index:9;background:var(--bg)";
    document.body.append(mount);
    const own = { runtime: "fixture", project: "a", session: "chat-a" };
    const view = window.ark.chatView(mount, { submit: async () => {}, location: () => own, fileLocation: () => ({ ...own, session: "agent-chat" }), call: async (key, id) => { window.taskCall = [key, id]; return { invocation: { produced: ["a1", "a0"] } }; } });
    view.render([{ key: "task:t1", input: "count quantities", answer: "Done.", activity: [
      { kind: "tool", call: "c1", action: "files.write", label: "Writing" },
      { kind: "result", call: "c1", files: ["src/total.js"], before: [{ path: "src/total.js", artifact: "a0" }] }] }]);
  });
  await page.locator("#agent .turn-changes").click();
  await page.locator('.turn-diff .git-ln[data-kind="add"]').first().waitFor();
  assert.deepEqual(await page.evaluate(() => window.taskCall), ["task:t1", "c1"]);
  assert.deepEqual([...new Set(resources(calls, "artifact").map((c) => c.params.ref.location.session))], ["agent-chat"]);
}));

test("on a phone the line fits and the diff opens", () => fixture(async (page) => {
  const box = await line(page).boundingBox();
  assert.ok(box.x >= 0 && box.x + box.width <= 390, JSON.stringify(box));
  await shot(page, "changes-line-390");
  await open(page);
}, { width: 390 }));
