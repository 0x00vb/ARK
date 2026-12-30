// Settings › Computers: a computer that cannot be connected says why in plain words, with the one
// button that helps, and removing one asks in place as a tool server does.
// Pictures: ARK_COMPUTERS_EVIDENCE=<folder>.

import assert from "node:assert/strict";
import { before, after, test } from "node:test";
import { createRequire } from "node:module";
import { readFile, mkdir } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";

const { webkit } = createRequire(import.meta.url)("playwright-core");
const root = fileURLToPath(new URL("../../web/", import.meta.url));
let browser;
before(async () => { browser = await webkit.launch({ headless: true }); });
after(async () => { await browser?.close(); });

const NAME = "build-server-in-the-basement.example.com";
const FIXTURE = `import { registerComputers } from "/js/computers.js";
import { registerPlugins } from "/js/plugins.js";
const listeners = {};
window.calls = [];
window.emit = (kind, m) => listeners[kind](m);
const answers = {
  computers: { can_add: true, computers: [{ name: "studio", target: "studio", state: "ok", linger: true }] },
  computer_hosts: [], computer_tailnet: { state: "on", computers: [] }, places: { places: [] },
  plugins: [{ name: "files", command: "files-server", args: [], running: true, tools: [] }],
};
const sections = {};
const ark = {
  call: async (method, params) => { window.calls.push([method, params || {}]); return answers[method] ?? {}; },
  on: (kind, f) => { listeners[kind] = f; return () => {}; },
  setting: (s) => { sections[s.id] = s; },
  toast: () => {},
};
await registerComputers(ark);
await registerPlugins(ark);
sections[new URLSearchParams(location.search).get("section")].render(document.querySelector("#section"));`;

async function fixture(run, { section = "computers", width = 1000, theme = "light" } = {}) {
  const page = await browser.newPage({ viewport: { width, height: 700 } });
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await page.route("**/*", async (route) => {
    const url = new URL(route.request().url());
    assert.equal(url.origin, "http://ark.test");
    if (url.pathname === "/fixture") return route.fulfill({ contentType: "text/html", body: `<html data-theme="${theme}"><meta name="viewport" content="width=device-width"><link rel="stylesheet" href="/app.css"><body style="overflow:auto"><div id="section" style="padding:16px"></div><script type="module" src="/fixture.js"></script>` });
    if (url.pathname === "/fixture.js") return route.fulfill({ contentType: "text/javascript", body: FIXTURE });
    const path = resolve(root, `.${url.pathname}`);
    assert(path.startsWith(resolve(root) + sep));
    return route.fulfill({ contentType: path.endsWith(".css") ? "text/css" : "text/javascript", body: await readFile(path) });
  });
  try {
    await page.goto(`http://ark.test/fixture?section=${section}`);
    await run(page);
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

async function shot(page, name) {
  const folder = process.env.ARK_COMPUTERS_EVIDENCE;
  if (!folder) return;
  await mkdir(folder, { recursive: true });
  await page.screenshot({ path: resolve(folder, `${name}.png`) });
}

/// The add row's setup fails as the runtime reports it.
async function fail(page, cause, terminal = false) {
  await page.getByRole("textbox", { name: "Computer" }).fill(`me@${NAME}`);
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await page.locator(".computer-steps").waitFor();
  await page.evaluate(([target, cause, terminal]) => window.emit("ark:computer_setup", {
    target, failure: { step: "connect", cause, terminal, words: "ssh: Host key verification failed" },
  }), [`me@${NAME}`, cause, terminal]);
  await page.locator(".computer-failure").waitFor();
}

const CAUSES = [
  ["host_key_changed", false, /identity of .* changed/, ["Cancel"]],
  ["needs_terminal", true, /does not know/, ["Answer in a terminal", "Cancel"]],
  ["auth_refused", true, /did not accept/, ["Answer in a terminal", "Cancel"]],
  ["name_not_found", false, /No computer called/, ["Change the name", "Cancel"]],
  ["unreachable", false, /does not answer/, ["Try again", "Cancel"]],
  ["failed", false, /Could not set up/, ["Try again", "Cancel"]],
];
for (const [cause, terminal, words, buttons] of CAUSES) {
  test(`a setup that fails with ${cause} says it plainly`, () => fixture(async (page) => {
    await fail(page, cause, terminal);
    const said = page.locator(".computer-failure");
    assert.match(await said.locator("p").textContent(), words);
    assert.deepEqual(await said.getByRole("button").allTextContents(), buttons);
    assert.doesNotMatch(await page.locator("#section").innerText(), /\bssh\b|host key/i);
  }));
}

test("a name that is not found goes back to the field to change it", () => fixture(async (page) => {
  await fail(page, "name_not_found");
  await page.getByRole("button", { name: "Change the name" }).click();
  const field = page.getByRole("textbox", { name: "Computer" });
  await field.waitFor();
  await page.waitForFunction(() => document.activeElement?.classList.contains("computer-target"));
  assert.equal(await field.inputValue(), `me@${NAME}`);
}));

for (const [theme, width] of [["light", 390], ["dark", 390], ["light", 1180], ["dark", 1180]]) {
  test(`failure and removal read in ${theme} at ${width} px`, () => fixture(async (page) => {
    await fail(page, "host_key_changed");
    await shot(page, `failed-${theme}-${width}`);
    await page.getByRole("button", { name: "Remove studio" }).click();
    await page.getByRole("button", { name: "Remove studio?" }).waitFor();
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "nothing runs off the side");
    await shot(page, `remove-${theme}-${width}`);
  }, { theme, width }));
}

const removed = (page, method) => page.evaluate((m) => window.calls.filter(([name]) => name === m).map(([, params]) => params), method);
for (const [section, label, method, params] of [
  ["computers", "Remove studio", "computer_remove", { name: "studio", delete_store: false, here_only: false }],
  ["plugins", "Remove", "plugin_remove", { name: "files" }],
]) {
  test(`removing in ${section} asks in place: first press asks, second removes`, () => fixture(async (page) => {
    const button = page.getByRole("button", { name: label, exact: true });
    const asking = page.getByRole("button", { name: `${label}?`, exact: true });
    await button.click();
    assert.equal(await asking.evaluate((el) => el === document.activeElement), true, "the question has the focus");
    assert.deepEqual(await removed(page, method), []);
    await page.keyboard.press("Escape");
    assert.equal(await button.evaluate((el) => el === document.activeElement), true);
    assert.deepEqual(await removed(page, method), []);
    await page.keyboard.press("Enter");
    await asking.press("Enter");
    assert.deepEqual(await removed(page, method), [params]);
  }, { section }));
}

test("while it asks, a computer's data can be deleted too, after its own question", () => fixture(async (page) => {
  const wipe = page.getByRole("button", { name: "Remove and delete its data there", exact: true });
  const sure = page.getByRole("button", { name: "Remove and delete its data there?", exact: true });
  const remove = page.getByRole("button", { name: "Remove studio", exact: true });
  assert.equal(await wipe.count(), 0);
  await remove.click();
  await wipe.click();
  assert.deepEqual(await removed(page, "computer_remove"), [], "one press only asks");
  await page.keyboard.press("Escape");
  assert.equal(await sure.count() + await wipe.count(), 0);
  await remove.click();
  await wipe.click();
  await sure.click();
  assert.deepEqual(await removed(page, "computer_remove"), [{ name: "studio", delete_store: true, here_only: false }]);
}));
