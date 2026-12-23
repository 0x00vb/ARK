// The Details row that lets an agent use apps on its own (ADR 0157): off, on with its date,
// expired and revoked, and the editor's choices, on the real Identity pane with a mocked host.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createRequire } from "node:module";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";

const { webkit } = createRequire(import.meta.url)("playwright-core");
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
const shots = process.env.ARK_UI_SHOTS || "";
const types = { ".js": "text/javascript", ".css": "text/css", ".html": "text/html" };
let browser;
let server;
let base;

const html = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><link rel="stylesheet" href="/app.css">
<style>html, body { height: 100%; margin: 0; } #pane { width: 360px; margin: 0 auto; }</style>
<div id="pane" class="identity-panel"></div>
<script type="module">
import { Identity } from "/js/identity.js";
import { Unattended } from "/js/unattended.js";
import { h } from "/js/dom.js";
const DAY = 86400000;
window.host = { grant: null, apps: ["Notes", "WhatsApp"], computer: true, fail: false, calls: [], toasts: [] };
const call = async (method, params) => {
  host.calls.push({ method, params });
  if (host.fail) throw new Error("not here");
  if (method === "computer_unattended_get") return { grant: host.grant, apps: host.apps, computer: host.computer };
  if (method === "computer_unattended_set") {
    host.grant = { agent: params.agent, apps: params.apps, sends_per_day: params.sends_per_day, sends_per_run: 8, expires_ms: Date.now() + params.days * DAY, created_ms: Date.now() };
    return { grant: host.grant };
  }
  host.grant = null;
  return { revoked: true };
};
const agent = { name: "alfred", project: "p1", conversation: "c", program: false };
let ident;
const unattended = new Unattended({
  call, toast: (m) => host.toasts.push(m), changed: () => ident.draw(current()),
  popover: (anchor, children) => {
    document.querySelector(".popover")?.remove();
    const el = h("div.popover.open", { role: "menu" }, children);
    document.body.append(el);
    el.close = () => el.remove();
    return el;
  },
});
const current = () => ({ name: "Alfred", avatar: () => h("span"), agent, apps: unattended.row(agent) });
ident = new Identity({ toast() {} }, current, null);
ident.panel(document.getElementById("pane"));
window.ready = true;
</script>`;

before(async () => {
  browser = await webkit.launch({ headless: true });
  server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://x");
    if (url.pathname === "/t.html") { res.setHeader("content-type", "text/html"); res.end(html); return; }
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


// The mock reads its grant when the first draw asks, so a state is set before the page loads.
async function withGrant(grant, setup = {}) {
  const context = await browser.newContext({ viewport: { width: 420, height: 700 } });
  const page = await context.newPage();
  page.setDefaultTimeout(5000);
  page.errors = [];
  page.on("pageerror", (e) => page.errors.push(String(e)));
  await page.route(`${base}/t.html`, (route) => route.fulfill({
    contentType: "text/html",
    body: html.replace("toasts: [] };", `toasts: [], ...${JSON.stringify(setup)} };`).replace("grant: null,", `grant: ${JSON.stringify(grant)},`),
  }));
  await page.goto(`${base}/t.html`);
  page.close = () => context.close();
  return page;
}

const row = (page) => page.locator('.identity-row[data-kind]');

test("off by default: the row says Off and has no Revoke", async () => {
  const page = await withGrant(null);
  await row(page).waitFor();
  assert.equal(await row(page).getAttribute("data-kind"), "off");
  assert.match(await row(page).innerText(), /Use apps on its own\s+Off/);
  assert.equal(await row(page).locator('[data-act="revoke"]').count(), 0);
  assert.deepEqual(page.errors, []);
  await page.close();
});

test("on: the row shows the date it lasts until and a visible Revoke", async () => {
  const until = Date.now() + 10 * 86400000;
  const page = await withGrant({ agent: "alfred", apps: ["Notes"], sends_per_day: 12, sends_per_run: 8, expires_ms: until, created_ms: Date.now() });
  await row(page).waitFor();
  assert.equal(await row(page).getAttribute("data-kind"), "on");
  const want = await page.evaluate((ms) => { const d = new Date(ms); return d.toLocaleDateString(undefined, { month: "short", day: "numeric", ...(d.getFullYear() === new Date().getFullYear() ? {} : { year: "numeric" }) }); }, until);
  assert.equal((await row(page).locator(".identity-row-value").innerText()).trim(), `Until ${want}`);
  assert.ok(await row(page).locator('[data-act="revoke"]').isVisible());
  if (shots) await page.screenshot({ path: `${shots}/unattended-on.png` });
  await page.close();
});

test("expired: the row says Expired, keeps Revoke, and Allow renews it", async () => {
  const page = await withGrant({ agent: "alfred", apps: ["Notes"], sends_per_day: 5, sends_per_run: 8, expires_ms: Date.now() - 1000, created_ms: Date.now() - 86400000 });
  await row(page).waitFor();
  assert.equal(await row(page).getAttribute("data-kind"), "expired");
  assert.match(await row(page).innerText(), /Expired/);
  await row(page).locator("button.identity-row-main").click();
  const allow = page.locator('[data-act="allow"]');
  assert.equal(await page.locator('[data-app="Notes"]').getAttribute("aria-checked"), "true", "the old apps are kept");
  assert.equal(await page.locator('input[aria-label="Sends per day"]').inputValue(), "5");
  await allow.click();
  await page.waitForFunction(() => document.querySelector('.identity-row[data-kind="on"]'));
  await page.close();
});

test("revoked: Revoke asks the host and the row goes back to Off", async () => {
  const page = await withGrant({ agent: "alfred", apps: ["Notes"], sends_per_day: 12, sends_per_run: 8, expires_ms: Date.now() + 86400000, created_ms: Date.now() });
  await row(page).locator('[data-act="revoke"]').click();
  await page.waitForFunction(() => document.querySelector('.identity-row[data-kind="off"]'));
  assert.equal(await row(page).locator('[data-act="revoke"]').count(), 0);
  const revoked = await page.evaluate(() => host.calls.filter((c) => c.method === "computer_unattended_revoke"));
  assert.deepEqual(revoked, [{ method: "computer_unattended_revoke", params: { project: "p1", agent: "alfred" } }]);
  await page.close();
});

test("turning on: pick apps and a length, Allow stays off until an app is chosen", async () => {
  const page = await withGrant(null);
  await row(page).locator("button.identity-row-main").click();
  const allow = page.locator('[data-act="allow"]');
  assert.equal(await allow.isDisabled(), true);
  await page.locator('[data-app="WhatsApp"]').click();
  assert.equal(await allow.isDisabled(), false);
  await page.locator('input[aria-label="Sends per day"]').fill("3");
  await page.locator('[data-days="7"]').click();
  assert.equal(await page.locator('[data-days="7"]').getAttribute("aria-checked"), "true");
  assert.equal(await page.locator('[data-days="30"]').getAttribute("aria-checked"), "false");
  if (shots) await page.screenshot({ path: `${shots}/unattended-editor.png` });
  await allow.click();
  await page.waitForFunction(() => document.querySelector('.identity-row[data-kind="on"]'));
  const set = await page.evaluate(() => host.calls.find((c) => c.method === "computer_unattended_set").params);
  assert.deepEqual(set, { project: "p1", agent: "alfred", apps: ["WhatsApp"], days: 7, sends_per_day: 3 });
  assert.equal(await page.locator(".popover").count(), 0, "the editor closes");
  await page.close();
});

test("no app list: the names are typed", async () => {
  const page = await withGrant(null, { apps: [] });
  await row(page).locator("button.identity-row-main").click();
  assert.equal(await page.locator("[data-app]").count(), 0);
  const typed = page.locator('input[aria-label="Apps"]');
  await typed.fill("Mail, Notes ,");
  await page.locator('[data-act="allow"]').click();
  await page.waitForFunction(() => document.querySelector('.identity-row[data-kind="on"]'));
  const set = await page.evaluate(() => host.calls.find((c) => c.method === "computer_unattended_set").params);
  assert.deepEqual(set.apps, ["Mail", "Notes"]);
  assert.equal(set.days, 30);
  assert.equal(set.sends_per_day, 12);
  await page.close();
});

test("no computer, or a runtime that cannot answer: no row", async () => {
  for (const setup of [{ computer: false }, { fail: true }]) {
    const page = await withGrant(null, setup);
    await page.waitForFunction(() => window.host.calls.length > 0);
    await page.waitForTimeout(100);
    assert.equal(await page.locator('.identity-row[data-kind]').count(), 0, JSON.stringify(setup));
    assert.equal(await page.locator('[data-row="name"]').count(), 1, "the other rows stay");
    await page.close();
  }
});
