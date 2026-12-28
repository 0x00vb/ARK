// What a restart for an update waits for: the page takes a hold while a sheet or dialog is open,
// a plugin's page is on screen, an upload or a dictation is in course. The native side is a
// stand-in that counts the holds taken and given back.

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import http from "node:http";
import { createRequire } from "node:module";
import { after, before, beforeEach, test } from "node:test";

const { webkit } = createRequire(import.meta.url)("playwright-core");
const web = new URL("../../web/", import.meta.url);
let browser, server, page;

before(async () => {
  server = http.createServer(async (request, answer) => {
    const path = request.url.slice(1);
    const type = path.endsWith(".css") ? "text/css" : path.endsWith(".js") ? "text/javascript" : "text/html";
    answer.writeHead(200, { "content-type": type });
    answer.end(path ? await readFile(new URL(path, web)).catch(() => "") : "<!doctype html><body>");
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  browser = await webkit.launch({ headless: true });
});
after(async () => { await browser?.close(); server.close(); });
beforeEach(async () => {
  await page?.close();
  page = await browser.newPage({ locale: "en-US" });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.evaluate(() => {
    window.net = 0;
    window.ark = { updates: { hold() { window.net++; let held = true; return () => { if (held) { held = false; window.net--; } }; } } };
  });
});

const held = (n) => page.waitForFunction((n) => window.net === n, n, { timeout: 3000 });

test("a dialog that is open holds the restart, and closing it gives the hold back", async () => {
  await page.evaluate(async () => {
    const { watchHolds } = await import("/js/hold.js");
    watchHolds();
    const sheet = document.createElement("dialog");
    sheet.id = "sheet";
    document.body.append(sheet);
  });
  assert.equal(await page.evaluate(() => window.net), 0, "a dialog that is not open holds nothing");
  await page.evaluate(() => document.getElementById("sheet").showModal());
  await held(1);
  await page.evaluate(() => document.getElementById("sheet").close());
  await held(0);
  await page.evaluate(() => document.getElementById("sheet").showModal());
  await held(1);
  await page.evaluate(() => document.getElementById("sheet").remove());
  await held(0);
});

test("two sheets hold once and the restart waits for both", async () => {
  await page.evaluate(async () => {
    const { watchHolds } = await import("/js/hold.js");
    watchHolds();
    for (const id of ["a", "b"]) {
      const sheet = document.createElement("div");
      sheet.id = id;
      sheet.setAttribute("data-ark-overlay", "");
      document.body.append(sheet);
    }
  });
  await held(1);
  await page.evaluate(() => document.getElementById("a").remove());
  await page.waitForTimeout(100);
  assert.equal(await page.evaluate(() => window.net), 1);
  await page.evaluate(() => document.getElementById("b").remove());
  await held(0);
});

test("a plugin's page on screen holds the restart until it leaves", async () => {
  await page.evaluate(async () => {
    const { watchHolds } = await import("/js/hold.js");
    const { registerPluginViews } = await import("/js/plugin-view.js");
    watchHolds();
    const views = new Map();
    const plugin = { id: "desk", name: "Desk", icon: "box", version: 1, tables: [], links: {} };
    const ark = {
      view: (view) => views.set(view.id, view),
      refreshNavigation() {},
      currentView: () => null,
      toast() {},
    };
    const sections = { localProjects: () => ["p"], on() {}, find() {} };
    const call = async (op, input) => (input.op === "list" ? { plugins: [plugin] } : { refused: { code: "ended" } });
    const { store } = registerPluginViews(ark, { sections, kept: {}, call, agents: async () => [] });
    await store.refresh();
    const wrap = document.createElement("section");
    wrap.id = "view";
    views.get("plugin:p/desk").render(wrap);
    document.body.append(wrap);
  });
  await held(1);
  await page.evaluate(() => document.getElementById("view").remove());
  await held(0);
});

test("an upload in course holds the restart until it ends", async () => {
  await page.evaluate(async () => {
    const { addFiles } = await import("/js/drop.js");
    const progress = document.createElement("div");
    document.body.append(progress);
    window.gate = Promise.withResolvers();
    const api = {
      toast() {},
      call: async (method) => {
        if (method === "upload_parts") await window.gate.promise;
        return method === "upload_add" ? { added: ["notes.txt"] } : null;
      },
    };
    addFiles(api, () => () => {}, [new File(["x"], "notes.txt")], {
      captureOrigin: () => ({ uploadApi: api, appendDraft() {}, progressTarget: progress, attachImages: false }),
    });
  });
  await held(1);
  await page.evaluate(() => window.gate.resolve());
  await held(0);
});

test("a dictation in course holds the restart until it ends", async () => {
  await page.evaluate(async () => {
    const { DictationController } = await import("/js/dictation.js");
    const button = document.createElement("button");
    const status = document.createElement("span");
    document.body.append(button, status);
    window.dictation = new DictationController({
      api: { dictationRoute: () => ({ place: "here" }), ready: async () => {}, windowCall: async () => ({ status: "unavailable" }) },
      button, status, insert() {},
    });
    window.button = button;
  });
  await page.waitForFunction(() => window.button.dataset.state === "unavailable");
  await page.evaluate(() => window.dictation.paint("recording"));
  await held(1);
  await page.evaluate(() => window.dictation.paint("finishing"));
  assert.equal(await page.evaluate(() => window.net), 1, "finishing is the same hold");
  await page.evaluate(() => window.dictation.paint("ready"));
  await held(0);
});
