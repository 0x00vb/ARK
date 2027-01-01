// Empty states (js/empty.js): the component, its pose files, motion, contrast, small windows,
// keyboard, and the views that use it (a skills catalog with no result, a board with no item).
// Real app.css and modules in WebKit; no host.

import test, { before, after } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { createHash } from "node:crypto";
import { mkdir, readFile, readdir, stat } from "node:fs/promises";
import { existsSync } from "node:fs";
import { resolve, sep } from "node:path";

import { webkit } from "./browser.mjs";
const root = resolve(import.meta.dirname, "../../web");
const site = resolve(import.meta.dirname, "../../../../../ark-site/assets/mascot");
const TYPES = { css: "text/css", js: "text/javascript", webp: "image/webp" };
let browser;
before(async () => { browser = await webkit.launch(); });
after(async () => { await browser?.close(); });

async function fixture(run, { width = 1180, height = 800, dark = false, coarse = false, reducedMotion = "no-preference" } = {}) {
  const server = createServer(async (req, res) => {
    if (req.url === "/") { res.setHeader("content-type", "text/html"); res.end('<!doctype html><link rel="stylesheet" href="/app.css"><main id="stage" class="main" style="min-height:300px"></main>'); return; }
    const file = resolve(root, req.url.slice(1));
    if (!file.startsWith(root + sep)) { res.writeHead(403).end(); return; }
    try { res.setHeader("content-type", TYPES[file.split(".").pop()] || "application/octet-stream"); res.end(await readFile(file)); }
    catch { res.writeHead(404).end(); }
  });
  await new Promise(done => server.listen(0, "127.0.0.1", done));
  const context = await browser.newContext({ viewport: { width, height }, hasTouch: coarse, reducedMotion });
  const page = await context.newPage();
  const errors = []; page.on("pageerror", error => errors.push(error.message));
  try {
    await page.goto(`http://127.0.0.1:${server.address().port}`);
    if (dark) await page.evaluate(() => { document.documentElement.dataset.theme = "dark"; });
    await run(page);
    assert.deepEqual(errors, []);
  } finally {
    await context.close(); server.closeAllConnections(); await new Promise(done => server.close(done));
  }
}

const show = (page, options) => page.evaluate(async options => {
  const { emptyState } = await import("/js/empty.js");
  window.fired = 0;
  const el = emptyState({ ...options, action: options.action ? { ...options.action, run: () => { window.fired++; } } : undefined });
  document.querySelector("#stage").replaceChildren(el);
}, options);

const STAGE = { pose: "friendly", line: "Ready when you are.", action: { label: "New agent" } };

test("the component is one markup: kind, pose, a decorative pet, one line, at most one primary action", async () => fixture(async page => {
  for (const options of [STAGE, { pose: "organizes", line: "Make an agent first.", action: { label: "New agent" } }, { kind: "quiet", line: "No skills installed." }, { line: "Not connected", detail: "offline", status: true, action: { label: "Try again" } }]) {
    await show(page, options);
    const shape = await page.evaluate(() => {
      const el = document.querySelector(".empty");
      return { kind: el.dataset.kind, pose: el.dataset.pose || null, role: el.getAttribute("role"), pets: [...el.querySelectorAll("img")].map(i => ({ alt: i.getAttribute("alt"), w: i.width, h: i.height })),
        lines: el.querySelectorAll(".empty-line").length, primary: el.querySelectorAll("button.primary").length, buttons: el.querySelectorAll("button").length };
    });
    assert.equal(shape.lines, 1);
    assert.ok(shape.primary <= 1 && shape.buttons <= 1);
    assert.equal(shape.role, options.status ? "status" : null, "role=status only on an outcome");
    assert.equal(shape.kind, options.kind || "stage");
    assert.equal(shape.pose, options.pose || null);
    assert.equal(shape.pets.length, options.pose ? 1 : 0);
    for (const pet of shape.pets) { assert.equal(pet.alt, ""); assert.ok(pet.w <= 96 && pet.h > 0); }
  }
  assert.equal(await page.evaluate(() => window.ark?.empty), undefined, "not on window.ark");
}));

test("a pose loads as image/webp, and a screen reader hears one heading when the sign-in screen sets a title", async () => fixture(async page => {
  await page.evaluate(async () => { const { emptyState } = await import("/js/empty.js"); document.querySelector("#stage").replaceChildren(emptyState({ pose: "friendly", title: "Sign in", line: "Type the code." })); });
  await page.waitForFunction(() => document.querySelector(".empty-pet").complete && document.querySelector(".empty-pet").naturalWidth > 0);
  assert.equal(await page.locator("h1").innerText(), "Sign in");
  assert.equal(await page.locator("h1.sr-only").count(), 1);
  const type = await page.evaluate(async () => (await fetch(document.querySelector(".empty-pet").src)).headers.get("content-type"));
  assert.equal(type, "image/webp");
}));

test("pose files: budget, display at most half the pixel width, and equal to the brand's export", async () => {
  const dir = resolve(root, "mascot");
  const files = (await readdir(dir)).filter(name => name.endsWith(".webp"));
  assert.deepEqual(files.sort(), ["friendly.webp", "organizes.webp"]);
  const HALF = { "idle.webp": 80, "friendly.webp": 144 };
  let total = 0;
  for (const name of files) {
    const bytes = await readFile(resolve(dir, name));
    total += bytes.length;
    assert.ok(bytes.length <= 12 * 1024, `${name} is ${bytes.length} bytes`);
    assert.equal(bytes.subarray(8, 12).toString(), "WEBP");
    const wide = 1 + bytes.readUIntLE(24, 3);
    assert.ok(96 <= (HALF[name] ?? Math.floor(wide / 2)) && wide <= 288, `${name} is ${wide} px wide`);
  }
  assert.ok(total <= 60 * 1024, `all poses are ${total} bytes`);
  assert.ok((await stat(resolve(root, "js/empty.js"))).size > 0);
});

test("pose files equal the brand's export in ark-site", { skip: existsSync(site) ? false : `SKIPPED: ark-site is not beside the repo (${site})` }, async () => {
  for (const name of ["friendly.webp", "organizes.webp"]) {
    const hash = async file => createHash("sha256").update(await readFile(file)).digest("hex");
    assert.equal(await hash(resolve(root, "mascot", name)), await hash(resolve(site, name)), `${name} differs from ark-site`);
  }
});

test("a stage arrives with the page's own motion, with no blur or tilt, and stops; a quiet state never moves", async () => fixture(async page => {
  await show(page, STAGE);
  const moving = await page.evaluate(() => [...document.querySelectorAll(".empty *")].flatMap(el => el.getAnimations().map(a => ({ name: a.animationName, duration: a.effect.getTiming().duration }))));
  assert.ok(moving.length >= 3, "pet, line and action each play once");
  assert.ok(moving.every(a => a.name === "empty-in" && a.duration === 320));
  assert.equal(await page.evaluate(() => [...document.querySelectorAll(".empty *")].every(el => getComputedStyle(el).filter === "none" && getComputedStyle(el).rotate === "none")), true);
  await page.waitForTimeout(700);
  assert.equal(await page.evaluate(() => document.getAnimations().filter(a => a.playState === "running").length), 0, "it stops");
  await show(page, { kind: "quiet", line: "No skills installed.", action: { label: "Browse skills", ghost: true } });
  assert.equal(await page.evaluate(() => document.getAnimations().length), 0);
}));

test("reduced motion: a fade (the page cuts it to 1 ms), no movement", async () => fixture(async page => {
  await show(page, STAGE);
  const seen = await page.evaluate(() => [...document.querySelectorAll(".empty *")].map(el => { const a = el.getAnimations()[0]; return { name: a?.animationName, translate: getComputedStyle(el).translate }; }));
  assert.ok(seen.every(item => item.name === "fade" && item.translate === "none"), JSON.stringify(seen));
  await page.waitForTimeout(500);
  assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector(".empty-pet")).opacity), "1");
}, { reducedMotion: "reduce" }));

const channel = text => { const n = parseFloat(text) / 255; return n <= 0.03928 ? n / 12.92 : ((n + 0.055) / 1.055) ** 2.4; };
const luminance = css => { const [r, g, b] = css.match(/[\d.]+/g).slice(0, 3).map(Number); return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b); };
const ratio = (a, b) => { const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x); return (hi + 0.05) / (lo + 0.05); };

for (const dark of [false, true]) test(`the lines read at 4.5 to 1 or better in ${dark ? "dark" : "light"}`, async () => fixture(async page => {
  for (const options of [STAGE, { kind: "quiet", line: "No plugins match \"zzz\"", action: { label: "Clear search", ghost: true } }, { line: "Not connected", detail: "offline" }]) {
    await show(page, options);
    const colors = await page.evaluate(() => ({ bg: getComputedStyle(document.body).backgroundColor, lines: [...document.querySelectorAll(".empty-line, .empty-detail")].map(el => getComputedStyle(el).color) }));
    for (const line of colors.lines) assert.ok(ratio(line, colors.bg) >= 4.5, `${line} on ${colors.bg}`);
  }
}, { dark }));

test("small windows: 700 px has no horizontal scroll; under 520 px tall the pet is 64 px", async () => {
  await fixture(async page => {
    await show(page, STAGE);
    const box = await page.evaluate(() => ({ over: document.documentElement.scrollWidth > innerWidth, pet: document.querySelector(".empty-pet").getBoundingClientRect().width }));
    assert.equal(box.over, false);
    assert.equal(box.pet, 96);
  }, { width: 700, height: 640 });
  await fixture(async page => {
    await show(page, STAGE);
    assert.equal(await page.evaluate(() => document.querySelector(".empty-pet").getBoundingClientRect().width), 64);
  }, { width: 700, height: 480 });
});

test("keyboard: the action is the first tab stop, Enter fires it, and its focus ring shows", async () => fixture(async page => {
  await show(page, STAGE);
  await page.evaluate(() => { const before = document.createElement("button"); before.id = "before"; document.body.prepend(before); before.focus(); });
  // macOS WebKit tabs to buttons only with Option held.
  await page.keyboard.press("Alt+Tab");
  assert.equal(await page.evaluate(() => document.activeElement.className), "btn primary empty-action");
  assert.notEqual(await page.evaluate(() => getComputedStyle(document.activeElement).outlineStyle), "none");
  await page.keyboard.press("Enter");
  assert.equal(await page.evaluate(() => window.fired), 1);
}));

test("a touch screen gets a 44 px action", async () => fixture(async page => {
  await show(page, STAGE);
  assert.ok(await page.evaluate(() => document.querySelector(".empty-action").getBoundingClientRect().height) >= 44);
}, { coarse: true }));

test("echo keeps a person's words, cut at 24 characters", async () => fixture(async page => {
  const [short, long] = await page.evaluate(async () => { const { echo } = await import("/js/empty.js"); return [echo(" zzz "), echo("x".repeat(60))]; });
  assert.equal(short, "\"zzz\"");
  assert.equal(long, `"${"x".repeat(23)}…"`);
}));

test("a skills catalog says what is empty: no match with Clear search", async () => fixture(async page => {
  await page.evaluate(async () => {
    const call = async (method) => method === "skill_packages" ? [{ id: "example.notes", name: "Release notes", summary: "Write notes", publisher: "Example", version: "1", digest: "d", skills: ["notes"], installed: false, available: true, error: null, category: "Writing" }] : method === "skills" ? [] : [];
    const api = { summary: () => ({ location: { runtime: "mac", project: "p", session: "c" }, place: { name: "Mac" } }), at: () => ({ call }), call, on: () => () => {}, ext: async () => ({}), project: () => ({ id: "p" }), view() {} };
    const { skillsMarketplace } = await import("/js/marketplace-skills.js");
    window.control = skillsMarketplace(document.querySelector("#stage"), api);
  });
  await page.getByRole("button", { name: "Add Release notes", exact: true }).waitFor();
  await page.getByRole("searchbox").fill("zzz");
  const none = page.locator(".empty[data-kind=quiet]");
  assert.equal(await none.innerText().then(text => text.replace(/\s+/g, " ")), "No skills match \"zzz\" Clear search");
  assert.equal(await none.getAttribute("role"), "status");
  await page.getByRole("button", { name: "Clear search" }).click();
  assert.equal(await page.getByRole("searchbox").inputValue(), "");
  await page.getByRole("button", { name: "Add Release notes", exact: true }).waitFor();
  assert.equal(await page.evaluate(() => document.activeElement.classList.contains("market-search")), true, "typing can go on");
  await page.evaluate(() => window.control.dispose());
}));

test("a catalog with nothing in it says so with no live role: only outcomes that change under the person carry one", async () => fixture(async page => {
  await page.evaluate(async () => {
    const call = async () => [];
    const api = { summary: () => ({ location: { runtime: "mac", project: "p", session: "c" }, place: { name: "Mac" } }), at: () => ({ call }), call, on: () => () => {}, ext: async () => ({}), project: () => ({ id: "p" }), view() {} };
    const { skillsMarketplace } = await import("/js/marketplace-skills.js");
    window.control = skillsMarketplace(document.querySelector("#stage"), api);
  });
  const none = page.locator(".empty[data-kind=quiet]");
  await none.waitFor();
  assert.equal(await none.innerText(), "No skills available.");
  assert.equal(await none.getAttribute("role"), null);
  await page.evaluate(() => window.control.dispose());
}));

test("a board with no item shows the pet over the input; the first item brings the columns", async () => fixture(async page => {
  await page.evaluate(async () => {
    const calls = [];
    const ark = { call: async (method, params) => { calls.push([method, params]); return { id: "w1", board: "bd", title: params.title, state: "todo", owner: "", tasks: [] }; }, toast() {}, setPanelTitle() {}, closePanel() {}, popover() {}, openFile() {} };
    const store = { ark, boards: [{ id: "bd", goal: "Launch" }], items: [], tasks: {}, agents: [], project: null, removing: new Set(), listeners: new Set(), changed() {}, load: async () => {} };
    const { boardView } = await import("/js/board.js");
    window.calls = calls; window.store = store;
    boardView(document.querySelector("#stage"), { board: "bd" }, store);
  });
  const main = page.locator(".bd-main");
  assert.equal(await main.getAttribute("data-blank"), "true");
  assert.equal(await page.locator(".bd-main > .empty[data-pose=organizes]").isVisible(), true);
  assert.equal(await page.getByLabel("New item").isVisible(), true);
  assert.equal(await page.locator('.bd-col[data-state="doing"]').isVisible(), false);
  await page.getByLabel("New item").focus();
  await page.getByLabel("New item").fill("Draft the brief");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelector(".bd-main").dataset.blank === "false");
  assert.equal(await page.locator(".bd-main > .empty").isVisible(), false);
  assert.equal(await page.locator('.bd-col[data-state="doing"]').isVisible(), true);
  assert.deepEqual(await page.evaluate(() => window.calls.map(call => call[0])), ["board_add"]);
}));

// The first screen of a window that has only agents and none yet, on the real page: the question,
// the chat's message box and three examples. The app's `ark.newAgent({ start })` is a stand-in.
{
async function fixture(run, { viewport = { width: 1100, height: 760 }, scheme = "light" } = {}) {
  const project = { id: "a", name: "Notes", workspace: "/notes" };
  const chats = [{ id: "chat-a", title: "First draft", project: "a" }, { id: "chat-b", title: "Second draft", project: "a" }];
  let current = chats[0];
  const summary = (chat = current) => ({ name: "Notes", tagline: "", model: "mock", grants: [], project, session: { ...chat, turns: 0 }, location: { runtime: "fixture", project: "a", session: chat.id }, ...(far.state ? { place: { name: "laptop", state: far.state } } : {}), execution_mode: "auto", execution_mode_revision: 0 });
  const agents = [];
  // The computer the chat is on, when a test puts it on another one.
  const far = {};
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
    if (method === "folder_documents") return { documents: [], more: 0 };
    if (method === "attention_all") return { items: [], notes: [], away: [] };
    if (method === "dictation_status") return { status: "unavailable" };
    if (method === "plan_usage") return { plans: [] };
    if (method === "context") return { total: 0, budget: 64000 };
    if (method === "send" || method === "chat_send" || method === "steer") return { started: true, queued: true };
    if (method === "new_session") return null;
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
      window.ark.newAgent({ assistant: false, open({ location }) { window.asked = { ...location }; }, start(message) {
        window.started.push(message);
        return new Promise((ok, no) => window.answers.push({ ok, no }));
      } });
      window.ark.refreshSidebar();
    });
    await run(page, { calls, settle, agents, far, summary, emit: (message) => { for (const stream of events) stream.write(`data: ${JSON.stringify(message)}\n\n`); } });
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
const openOther = async (page) => {
  await page.evaluate(() => { window.ark.view({ id: "other", title: "Other", render(el) { el.textContent = "Other"; return {}; } }); window.ark.openView("other"); });
  await first(page).waitFor({ state: "hidden" });
};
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

for (const width of [1180, 390]) test(`one example repeats every week, fills the box and sends nothing, and fits at ${width}px`, () => fixture(async (page) => {
  await first(page).waitFor();
  const weekly = examples(page).nth(2);
  assert.equal(await weekly.innerText(), "Every Monday, write my shop’s post");
  await weekly.click();
  assert.equal(await box(page).inputValue(), "Every Monday, write my shop’s post");
  assert.equal((await started(page)).length, 0, "the person sends it");
  // As long as it would be in Spanish.
  await weekly.evaluate((el) => { el.textContent = "Todos los lunes, escribí la publicación de mi negocio"; });
  const at = await weekly.boundingBox();
  assert.ok(at.x >= 0 && at.x + at.width <= width, JSON.stringify(at));
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
}, { viewport: { width, height: 844 } }));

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

test("Now, Tasks and Notes, empty: one line and one action that works with no agent and no AI", () => fixture(async (page, { calls }) => {
  await first(page).waitFor();
  const open = async (view, line) => {
    await page.evaluate((view) => window.ark.openView(view), view);
    await page.locator("#stage .empty-line:visible", { hasText: line }).waitFor();
    assert.equal(await page.locator("#stage .empty-action:visible").count(), 1, view);
    await page.locator("#stage .empty-action:visible").click();
  };
  await open("plan", "Nothing planned");
  await page.locator("#close-pane").click();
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
const agentRow = { project: "a", project_name: "Notes", name: "helper", title: "Helper", role: "", state: "idle", asking: false, running: [], updated_ms: 1, preview: "" };
const arrive = async (page, agents) => {
  agents.push({ ...agentRow });
  await page.evaluate(() => window.ark.refreshSidebar());
  await page.locator('#agents .agent-btn[data-name="helper"]').first().waitFor({ state: "attached" });
  await page.waitForTimeout(200);
};

test("agents that arrive late do not take the screen from words or a picture in the box", () => fixture(async (page, { agents }) => {
  await box(page).fill("Price list");
  await arrive(page, agents);
  assert.equal(await box(page).isVisible(), true);
  assert.equal(await box(page).inputValue(), "Price list");
}));

test("agents that arrive late do not take the screen from a picture alone", () => fixture(async (page, { agents }) => {
  await page.waitForFunction(() => window.ark.at(window.ark.summary().location).taskImages());
  await dropFile(page);
  await first(page).locator(".thumb-chip").waitFor();
  await arrive(page, agents);
  assert.equal(await first(page).locator(".thumb-chip").isVisible(), true);
}));

test("agents that arrive late open over an empty box", () => fixture(async (page, { agents }) => {
  await first(page).waitFor();
  await arrive(page, agents);
  await first(page).waitFor({ state: "hidden" });
}));

test("a failed send holds the screen only while its words are there", () => fixture(async (page, { agents }) => {
  await box(page).fill("Price list");
  await page.keyboard.press("Enter");
  await answer(page, "fail");
  await first(page).getByRole("alert").waitFor();
  await box(page).fill("");
  await arrive(page, agents);
  await first(page).waitFor({ state: "hidden" });
}));

for (const from of ["the first screen", "a view"]) {
  test(`compose from ${from} puts the words in the first screen's box`, () => fixture(async (page) => {
    await first(page).waitFor();
    if (from === "a view") await openOther(page);
    await page.evaluate(() => window.ark.compose("Hello"));
    assert.equal(await box(page).isVisible(), true);
    assert.equal(await box(page).inputValue(), "Hello");
    assert.equal(await page.locator("#input").isVisible(), false);
  }));
  test(`New chat in a folder from ${from} makes an agent there`, () => fixture(async (page) => {
    await first(page).waitFor();
    if (from === "a view") await openOther(page);
    await page.evaluate(() => { void window.ark.newSession("a"); });
    await page.waitForFunction(() => window.asked);
    assert.equal(await page.evaluate(() => window.asked.project), "a");
    assert.equal(await page.locator("#input").isVisible(), false);
  }));
}

test("the rail's Chats button leads back to the first screen", () => fixture(async (page) => {
  await first(page).waitFor();
  await openOther(page);
  await page.locator("#rail-chats").click();
  await first(page).waitFor({ state: "visible" });
}));

test("a picture pasted into the box is attached", () => fixture(async (page) => {
  await first(page).waitFor();
  await page.waitForFunction(() => window.ark.at(window.ark.summary().location).taskImages());
  await page.evaluate(async () => {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 16;
    const data = new DataTransfer();
    data.items.add(new File([await new Promise((ok) => canvas.toBlob(ok, "image/png"))], "shot.png", { type: "image/png" }));
    document.querySelector("#no-agents textarea").dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
  });
  await first(page).locator(".thumb-chip").waitFor();
}));

test("a phone reads what it shows: question, examples, box", () => fixture(async (page) => {
  await first(page).waitFor();
  const order = () => page.evaluate(() => [...document.querySelectorAll("#no-agents .empty-line, #no-agents textarea, #no-agents .first-example")].map((el) => el.tagName));
  assert.deepEqual(await order(), ["P", "BUTTON", "BUTTON", "BUTTON", "TEXTAREA"]);
  await page.setViewportSize({ width: 1100, height: 760 });
  await page.waitForFunction(() => document.querySelector("#no-agents textarea").compareDocumentPosition(document.querySelector("#no-agents .first-example")) & Node.DOCUMENT_POSITION_FOLLOWING);
}, { viewport: { width: 390, height: 844 } }));

test("a message on its way is announced", () => fixture(async (page) => {
  await box(page).fill("Price list");
  await page.keyboard.press("Enter");
  assert.equal(await first(page).locator(".first-status").innerText(), "Sending");
  await answer(page, true);
  await page.waitForFunction(() => !document.querySelector("#no-agents .first-status").textContent);
}));

test("a chat whose computer is away asks it nothing, and reads once when it is back", () => fixture(async (page, { calls, settle, far, summary, emit }) => {
  await settle();
  const asked = () => ["transcript", "context", "dictation_status"].map((method) => calls.filter((c) => c.method === method).length);
  const since = async (before) => { await settle(); return asked().map((n, i) => n - before[i]); };
  let before = asked();
  far.state = "down";
  emit({ kind: "resync" });
  await page.locator('#composer[data-away="true"]').waitFor({ state: "attached" });
  // The turns are answered by the copy here.
  assert.deepEqual(await since(before), [1, 0, 0]);
  before = asked();
  far.state = "ok";
  emit({ kind: "summary", summary: summary() });
  await page.locator('#composer[data-away="false"]').waitFor({ state: "attached" });
  // Dictation is read by the ARK serving the page: another computer coming back does not change it.
  assert.deepEqual(await since(before), [0, 1, 0]);
}));
}
