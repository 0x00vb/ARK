import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { resolve, sep } from "node:path";
import { test } from "node:test";
import { webkit } from "playwright-core";
const root = resolve(import.meta.dirname, "../../web");

async function fixture(view, run) {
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
    await page.evaluate(async (view) => {
      const { registerComputers } = await import("/js/computers.js");
      window.sent = [];
      await registerComputers({
        on: () => () => {}, toast() {},
        call: async (method, params) => {
          if (method === "computers") return { can_add: true, computers: [], home: view.home, here: view.here, stays: view.stays, account_hub: view.account };
          if (method === "places") return { places: view.places.map((name) => ({ name })) };
          if (method === "computer_hosts") return [];
          if (method === "computer_tailnet") return { state: "on", computers: [] };
          if (method === "home_computer") {
            if (view.fail) throw new Error("Could not save");
            window.sent.push(params.all ? params : params.place);
            return { here: params.place && !params.all ? view.here : 0, stays: params.place ? view.stays : [] };
          }
          return {};
        },
        setting: (s) => { s.render(document.querySelector("#settings")); },
      });
    }, view);
    await run(page);
  } finally { await browser.close(); server.closeAllConnections(); await new Promise((done) => server.close(done)); }
}

const picker = (page) => page.getByRole("button", { name: /^Keep agents on:/ });
const shows = (page, words) => page.getByRole("button", { name: `Keep agents on: ${words}`, exact: true }).waitFor();
// Open the picker and press a line of its menu, as a person does.
async function choose(page, words) {
  await picker(page).click();
  await page.getByRole("menu").getByText(words, { exact: true }).click();
  await shows(page, words);
}
// Both controls of the row are one height.
const heights = (page) => page.locator(".setting-row", { has: picker(page) }).locator(".plugin-actions > button").evaluateAll((all) => all.map((b) => b.getBoundingClientRect().height));

test("the choice is shown, saved, and undone by This computer", () => fixture({ places: ["studio"], home: null }, async (page) => {
  await choose(page, "studio");
  await choose(page, "This computer");
  assert.deepEqual(await page.evaluate(() => window.sent), ["studio", null]);
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "fits at 390 px");
}));

test("signed in to the account, the choice is still there", () => fixture({ places: ["studio"], home: "studio", account: true }, async (page) => {
  const keep = page.getByLabel("Keep agents on");
  await keep.waitFor();
  await shows(page, "studio");
  assert.equal(await page.getByLabel("Computer", { exact: true }).count(), 0);
}));

test("the agents already here go with one press", () => fixture({ places: ["studio"], home: "studio", here: 6 }, async (page) => {
  const move = page.getByRole("button", { name: "Move 6 agents" });
  await move.waitFor();
  assert.deepEqual(await heights(page), [32, 32]);
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "fits at 390 px");
  await move.click();
  await move.waitFor({ state: "detached" });
  assert.deepEqual(await heights(page), [32]);
  assert.deepEqual(await page.evaluate(() => window.sent), [{ place: "studio", all: true }]);
}));

test("choosing a computer offers to move what is here", () => fixture({ places: ["studio"], home: null, here: 1 }, async (page) => {
  const keep = page.getByLabel("Keep agents on");
  const move = page.getByRole("button", { name: "Move 1 agent" });
  await choose(page, "studio");
  await move.waitFor();
  await choose(page, "This computer");
  await move.waitFor({ state: "detached" });
}));

test("with nothing to move there is no button", () => fixture({ places: ["studio"], home: "studio", here: 0 }, async (page) => {
  await page.getByLabel("Keep agents on").waitFor();
  assert.equal(await page.getByRole("button", { name: /^Move / }).count(), 0);
}));

const stays = [
  { project: "p", agent: "clicker", title: "Clicker", why: "Uses this computer's screen" },
  { project: "p", agent: "digger", title: "", why: "Has its own folder" },
];

test("with no agent staying there is no button", () => fixture({ places: ["studio"], home: "studio", stays: [] }, async (page) => {
  await page.getByLabel("Keep agents on").waitFor();
  assert.equal(await page.getByRole("button", { name: /stays? here$/ }).count(), 0);
}));

test("the agents that stay are counted, and a press says why", () => fixture({ places: ["studio"], home: "studio", stays }, async (page) => {
  const told = page.getByRole("button", { name: "2 stay here" });
  await told.waitFor();
  assert.equal(await told.getAttribute("aria-expanded"), "false");
  assert.equal(await page.getByText("Has its own folder").count(), 0);
  await told.click();
  assert.equal(await told.getAttribute("aria-expanded"), "true");
  for (const words of ["Clicker", "Uses this computer's screen", "digger", "Has its own folder"]) {
    await page.getByText(words, { exact: true }).waitFor();
  }
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "fits at 390 px");
  await page.keyboard.press("Escape");
  await page.getByText("Has its own folder").waitFor({ state: "detached" });
  assert.equal(await told.getAttribute("aria-expanded"), "false");
  assert.ok(await told.evaluate((b) => b === document.activeElement), "focus is back");
}));

test("choosing a computer says who stays, and This computer takes it away", () => fixture({ places: ["studio"], home: null, stays: stays.slice(0, 1) }, async (page) => {
  await choose(page, "studio");
  const told = page.getByRole("button", { name: "1 stays here" });
  await told.waitFor();
  await choose(page, "This computer");
  await told.waitFor({ state: "detached" });
}));

test("with no other computer there is nothing to choose", () => fixture({ places: [], home: null }, async (page) => {
  await page.getByLabel("Computer", { exact: true }).waitFor();
  assert.equal(await page.getByLabel("Keep agents on").count(), 0);
}));

test("with the keyboard alone a computer is chosen", () => fixture({ places: ["studio"], home: null }, async (page) => {
  await picker(page).waitFor();
  await page.keyboard.press("Alt+Tab"); // WebKit reaches buttons with Alt+Tab, Chromium with Tab.
  await page.keyboard.press("Enter");
  await page.getByRole("menu").waitFor();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await shows(page, "studio");
  assert.deepEqual(await page.evaluate(() => window.sent), ["studio"]);
}));

test("Escape changes nothing and gives the focus back", () => fixture({ places: ["studio"], home: null }, async (page) => {
  await picker(page).waitFor();
  await page.keyboard.press("Alt+Tab"); // WebKit reaches buttons with Alt+Tab, Chromium with Tab.
  await page.keyboard.press("Enter");
  await page.getByRole("menu").waitFor();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Escape");
  await page.getByRole("menu").waitFor({ state: "detached" });
  await shows(page, "This computer");
  assert.ok(await picker(page).evaluate((b) => b === document.activeElement), "focus is back");
  assert.deepEqual(await page.evaluate(() => window.sent), []);
}));

test("a choice that cannot be saved goes back", () => fixture({ places: ["studio"], home: null, fail: true }, async (page) => {
  await picker(page).click();
  await page.getByRole("menu").getByText("studio", { exact: true }).click();
  await page.getByText("Could not save").waitFor();
  await shows(page, "This computer");
}));
