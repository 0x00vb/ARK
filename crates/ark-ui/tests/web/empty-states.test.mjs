// Empty states (js/empty.js): the component, its pose files, motion, contrast, small windows,
// keyboard, and the views that use it (a skills catalog with no result, a board with no item).
// Real app.css and modules in WebKit; no host.

import test, { before, after } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { createServer } from "node:http";
import { createHash } from "node:crypto";
import { readFile, readdir, stat } from "node:fs/promises";
import { existsSync } from "node:fs";
import { resolve, sep } from "node:path";

const { webkit } = createRequire(import.meta.url)("playwright-core");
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

test("a skills catalog says what is empty: no match with Clear search, none installed with Browse skills", async () => fixture(async page => {
  await page.evaluate(async () => {
    const call = async (method) => method === "skill_packages" ? [{ id: "example.notes", name: "Release notes", summary: "Write notes", publisher: "Example", version: "1", digest: "d", skills: ["notes"], installed: false, available: true, error: null, category: "Writing" }] : method === "skills" ? [] : [];
    const api = { summary: () => ({ location: { runtime: "mac", project: "p", session: "c" }, place: { name: "Mac" } }), at: () => ({ call }), call, on: () => () => {}, ext: async () => ({}), project: () => ({ id: "p" }), view() {} };
    const { skillsMarketplace } = await import("/js/marketplace-skills.js");
    window.control = skillsMarketplace(document.querySelector("#stage"), api);
  });
  await page.getByRole("button", { name: "Install Release notes", exact: true }).waitFor();
  await page.getByRole("searchbox").fill("zzz");
  const none = page.locator(".empty[data-kind=quiet]");
  assert.equal(await none.innerText().then(text => text.replace(/\s+/g, " ")), "No skills match \"zzz\" Clear search");
  assert.equal(await none.getAttribute("role"), "status");
  await page.getByRole("button", { name: "Clear search" }).click();
  assert.equal(await page.getByRole("searchbox").inputValue(), "");
  await page.getByRole("button", { name: "Install Release notes", exact: true }).waitFor();
  assert.equal(await page.evaluate(() => document.activeElement.classList.contains("market-search")), true, "typing can go on");
  await page.getByRole("button", { name: "Installed", exact: true }).click();
  assert.match(await page.locator(".empty").innerText(), /No skills installed\.\s+Browse skills/);
  await page.getByRole("button", { name: "Browse skills" }).click();
  await page.getByRole("button", { name: "Install Release notes", exact: true }).waitFor();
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
    const store = { ark, boards: [{ id: "bd", goal: "Launch" }], items: [], tasks: {}, agents: [], project: null, removing: new Set(), listeners: new Set(), changed() {}, load: async () => {}, derived: new Map() };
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

test("Schedules with no agent to schedule says so, shows the blocks pet, and New agent is its action", async () => fixture(async page => {
  await page.evaluate(async () => {
    const { registerSchedules } = await import("/js/schedules.js");
    const ark = { view: view => { window.view = view; }, hiddenFolders: () => [], toast() {} };
    registerSchedules(ark, { runtime: () => "fixture", hasAgents: () => true, loadAgents: async () => [], folder: async () => [], newAgent: anchor => { window.madeFrom = anchor.className; } });
    window.view.render(document.querySelector("#stage"));
  });
  const stage = page.locator(".sched-list > .empty");
  await stage.waitFor();
  assert.equal(await stage.getAttribute("data-pose"), "organizes");
  assert.equal(await stage.locator(".empty-line").innerText(), "Make an agent first.");
  assert.equal(await page.locator(".sched-head .btn.primary").isVisible(), false);
  await stage.getByRole("button", { name: "New agent" }).click();
  assert.match(await page.evaluate(() => window.madeFrom), /empty-action/);
}));

test("Schedules redraws the right stage when the scope changes, both ways", async () => fixture(async page => {
  await page.evaluate(async () => {
    const { registerSchedules } = await import("/js/schedules.js");
    const ark = { view: view => { window.view = view; }, hiddenFolders: () => [], toast() {} };
    window.scoped = true;
    registerSchedules(ark, {
      runtime: () => "fixture", hasAgents: () => true, folder: async () => [], newAgent() {},
      loadAgents: async () => [{ name: "Ada", project: "p", project_name: "Folder" }],
      scopeFilter: () => () => window.scoped,
    });
    window.view.render(document.querySelector("#stage"));
  });
  const line = () => page.locator(".sched-list > .empty .empty-line").innerText();
  const action = () => page.locator(".sched-list > .empty .empty-action").innerText();
  await page.locator(".sched-list > .empty").waitFor();
  assert.deepEqual([await line(), await action()], ["Nothing scheduled", "New schedule"]);
  for (const [scoped, expected] of [[false, ["Make an agent first.", "New agent"]], [true, ["Nothing scheduled", "New schedule"]]]) {
    await page.evaluate(scoped => { window.scoped = scoped; document.dispatchEvent(new CustomEvent("ark:scope")); }, scoped);
    await page.waitForFunction(text => document.querySelector(".sched-list > .empty .empty-line")?.textContent === text, expected[0]);
    assert.deepEqual([await line(), await action()], expected);
    assert.equal(await page.locator(".sched-list > .empty").count(), 1);
  }
}));
