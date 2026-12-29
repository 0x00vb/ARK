// Add a computer says what is true of Tailscale, with the one button that helps (ADR 0178).
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { resolve, sep } from "node:path";
import { test } from "node:test";
import { webkit } from "playwright-core";

const root = resolve(import.meta.dirname, "../../web");

async function fixture(nets, run) {
  const server = createServer(async (req, res) => {
    const path = new URL(req.url, "http://fixture").pathname;
    if (path === "/") return res.end('<!doctype html><meta charset="utf-8"><link rel="stylesheet" href="/app.css"><body><div id="toast"></div><section id="settings"></section>');
    const file = resolve(root, path.slice(1));
    if (!file.startsWith(root + sep)) { res.writeHead(404); return res.end(); }
    res.setHeader("content-type", path.endsWith(".css") ? "text/css" : "text/javascript");
    try { res.end(await readFile(file)); } catch { res.writeHead(404); res.end(); }
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const browser = await webkit.launch();
  try {
    const page = await browser.newPage({ viewport: { width: 390, height: 700 } });
    await page.goto(`http://127.0.0.1:${server.address().port}`);
    await page.evaluate(async (nets) => {
      const { registerComputers } = await import("/js/computers.js");
      window.calls = [];
      window.refuse = "";
      await registerComputers({
        on: () => () => {}, toast() {},
        call: async (method) => {
          window.calls.push(method);
          if (method === "computers") return { can_add: true, computers: [] };
          if (method === "computer_hosts") return [];
          if (method === "computer_tailnet") return nets.length > 1 ? nets.shift() : nets[0];
          if (method === "computer_tailnet_on" && window.refuse) throw new Error(window.refuse);
          return {};
        },
        setting: (s) => { s.render(document.querySelector("#settings")); },
      });
    }, nets);
    await run(page);
  } finally { await browser.close(); server.closeAllConnections(); await new Promise((done) => server.close(done)); }
}

test("missing: a link to get it, and nothing is run", () => fixture([{ state: "missing" }], async (page) => {
  const get = page.getByRole("link", { name: "Get Tailscale" });
  await get.waitFor();
  assert.doesNotMatch(await page.locator("#settings").innerText(), /null|undefined/);
  assert.equal(await get.getAttribute("href"), "https://tailscale.com/download");
  assert.equal(await page.evaluate(() => window.calls.includes("computer_tailnet_on")), false);
}));

test("off: one button turns it on and its computers show; a refusal says what to do and the button is back", () => fixture(
  [{ state: "off" }, { state: "on", computers: [{ name: "studio", address: "studio.example.ts.net", system: "macOS" }] }], async (page) => {
    const on = page.getByRole("button", { name: "Turn on Tailscale" });
    await on.waitFor();
    assert.equal(await page.evaluate(() => window.calls.includes("computer_tailnet_on")), false, "only on a click");
    await page.evaluate(() => { window.refuse = "Open Tailscale and sign in, then try again"; });
    await on.click();
    await page.getByText("Open Tailscale and sign in, then try again").waitFor();
    await page.evaluate(() => { window.refuse = ""; });
    await on.click();
    await page.getByRole("button", { name: /studio/ }).click();
    assert.equal(await page.getByLabel("Computer", { exact: true }).inputValue(), "studio.example.ts.net");
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "fits at 390 px");
  }));

test("on with no other computer: nothing is added", () => fixture([{ state: "on", computers: [] }], async (page) => {
  await page.getByLabel("Computer", { exact: true }).waitFor();
  await page.waitForFunction(() => window.calls.includes("computer_tailnet"));
  assert.equal(await page.getByText("Tailscale").count(), 0);
}));
