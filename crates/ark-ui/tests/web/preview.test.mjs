// An HTML file of the person's, drawn: it runs, and it reaches nothing. Each layer is tried with the
// others off, because the native window has no headers and a page may be opened without its frame.

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import http from "node:http";
import { createRequire } from "node:module";
import { after, before, beforeEach, test } from "node:test";

const engine = createRequire(import.meta.url)("playwright-core")[process.env.ARK_UI_BROWSER || "webkit"];
const web = new URL("../../web/", import.meta.url);
// The host's own words, so this cannot drift from what is sent.
const serve = await readFile(new URL("../../src/serve.rs", import.meta.url), "utf8");
const POLICY = serve.match(/const PREVIEW_HEADERS: &str = "Content-Security-Policy: ([^\\]+)\\r/)[1];
const PAGE_POLICY = serve.match(/const PAGE_HEADERS: &str = "Content-Security-Policy: ([\s\S]+?)\\r/)[1].replaceAll("\\\n", "");
let browser, server, here, hits = [], header = true, meta = true;

before(async () => {
  server = http.createServer(async (request, answer) => {
    const path = new URL(request.url, "http://x").pathname.slice(1);
    if (path.startsWith("hit")) { hits.push(request.url); answer.writeHead(200, { "access-control-allow-origin": "*", "content-type": "text/javascript" }); answer.end(""); return; }
    const preview = path === "preview.html";
    const type = path.endsWith(".css") ? "text/css" : path.endsWith(".js") ? "text/javascript" : "text/html";
    const policy = preview ? (header ? POLICY : "") : PAGE_POLICY;
    answer.writeHead(200, { "content-type": type, ...(policy ? { "content-security-policy": policy } : {}) });
    let body = path ? await readFile(new URL(path, web), "utf8").catch(() => "") : `<!doctype html><link rel="stylesheet" href="/app.css"><body><div id="stage" style="height:600px;display:flex;flex-direction:column"></div>`;
    if (preview && !meta) body = body.replace(/<meta http-equiv[^>]+>/, "");
    answer.end(body);
  });
  server.on("upgrade", (request, socket) => { hits.push(request.url); socket.destroy(); });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  here = `http://127.0.0.1:${server.address().port}/`;
  browser = await engine.launch({ headless: true });
});
after(async () => { await browser?.close(); server.closeAllConnections(); server.close(); });

beforeEach(() => { hits = []; });

/// Everything a page could try to get out or to get in, each said by its name when it works.
const hostile = () => `<!doctype html><title>x</title><h1>Shown</h1>
<img src="${here}hit-img"><link rel="stylesheet" href="${here}hit-css"><iframe src="${here}hit-frame"></iframe>
<form id="f" action="${here}hit-form" method="post"></form><a id="a" href="${here}hit-link" target="_top">out</a>
<script src="${here}hit-script"></script>
<script>
const got = [], can = (name, fn) => { try { if (fn() !== false) got.push(name); } catch {} };
document.body.dataset.ran = "yes";
fetch("${here}hit-fetch").then(() => got.push("fetch"), () => {});
can("socket", () => { new WebSocket("${here}hit-socket".replace("http", "ws")); return false; });
can("beacon", () => { navigator.sendBeacon("${here}hit-beacon"); return false; });
can("storage", () => localStorage.setItem("x", "1"));
can("cookie", () => { document.cookie = "x=1"; return document.cookie.includes("x=1"); });
can("parent", () => parent.document.body);
can("ark", () => parent.ark.call);
can("popup", () => !!open("${here}hit-popup"));
can("top", () => { top.location = "${here}hit-top"; return false; });
document.getElementById("f").submit(); document.getElementById("a").click();
can("eval", () => new Function("return true")());
import("${here}hit-import").then(() => got.push("import"), () => {});
setTimeout(() => { document.body.dataset.got = got.join(","); }, 400);
</script>`;

async function draw(page_, { scripts = true } = {}) {
  const page = await browser.newPage();
  await page.goto(here);
  await page.evaluate(async ({ page_, scripts }) => {
    const { previewFrame } = await import("/js/preview.js");
    window.ark = { call() {} };
    window.frame_ = previewFrame("Shop", { scripts });
    document.querySelector("#stage").append(frame_.element);
    frame_.put(page_);
  }, { page_, scripts });
  return { page, inside: page.frameLocator("iframe >> nth=-1").frameLocator("iframe") };
}

for (const [name, on] of [["both", [true, true]], ["the header alone", [true, false]], ["the page's own policy alone", [false, true]]]) {
  test(`a hostile page runs and reaches nothing: ${name}`, async () => {
    [header, meta] = on;
    const { page, inside } = await draw(hostile());
    await inside.locator("body[data-got]").waitFor();
    assert.equal(await inside.locator("body").getAttribute("data-ran"), "yes");
    assert.equal(await inside.locator("body").getAttribute("data-got"), "");
    await page.waitForTimeout(300);
    assert.deepEqual(hits, []);
    assert.equal(page.url(), here);
    assert.equal(browser.contexts().flatMap((context) => context.pages()).length, 1, "no window of its own");
    await page.close();
    header = meta = true;
  });
}

const WAYS_OUT = {
  location: (to) => `<script>location.href = "${to}"</script>`,
  replace: (to) => `<script>location.replace("${to}")</script>`,
  refresh: (to) => `<meta http-equiv="refresh" content="0;url=${to}">`,
  link: (to) => `<a id="a" href="${to}">go</a><script>document.getElementById("a").click()</script>`,
  form: (to) => `<form id="f" action="${to}"><input name="q" value="1"></form><script>document.getElementById("f").submit()</script>`,
  holder: (to) => `<script>try { parent.location = "${to}" } catch {}</script>`,
  open: (to) => `<script>window.open("${to}", "_self")</script>`,
};
for (const [name, on] of [["both", [true, true]], ["the header alone", [true, false]], ["the page's own policy alone", [false, true]]]) {
  test(`a page cannot leave for an address: ${name}`, async () => {
    [header, meta] = on;
    await Promise.all(Object.entries(WAYS_OUT).map(async ([way, page_]) => {
      const { page } = await draw(page_(`${here}hit-${way}`));
      await page.waitForTimeout(700);
      assert.deepEqual(hits.filter((hit) => hit.includes(`hit-${way}`)), [], way);
      assert.equal(page.url(), here);
      await page.close();
    }));
    header = meta = true;
  });
}

test("with no policy at all the frame alone keeps it from the window and from what ARK keeps", async () => {
  header = meta = false;
  const { page, inside } = await draw(hostile());
  await inside.locator("body[data-got]").waitFor();
  const got = (await inside.locator("body").getAttribute("data-got")).split(",");
  assert.ok(got.includes("fetch") && got.includes("eval") && hits.some((hit) => hit.includes("socket")), `the attempts are real: ${got}, ${hits}`);
  for (const never of ["storage", "cookie", "parent", "ark", "popup"]) assert.equal(got.includes(never), false, never);
  assert.equal(page.url(), here);
  await page.close();
  const left = await draw(WAYS_OUT.location(`${here}hit-left`));
  await left.page.waitForTimeout(500);
  assert.ok(hits.some((hit) => hit.includes("hit-left")), "without the holder's policy it leaves");
  await left.page.close();
  header = meta = true;
});

test("only the window that holds it gives it a page, and only once", async () => {
  const { page, inside } = await draw("<h1>Mine</h1>");
  await inside.getByText("Mine").waitFor();
  await page.evaluate(() => document.querySelector("iframe").contentWindow.postMessage({ page: "<h1>Other</h1>" }, "*"));
  await page.waitForTimeout(100);
  assert.equal(await inside.getByText("Mine").count(), 1);
  await page.evaluate(() => frame_.put("<h1>Changed</h1>"));
  await inside.getByText("Changed").waitFor();
  assert.equal(await page.locator("iframe").count(), 1);
  await page.close();
});

test("a small one does not run, and the keyboard passes by it", async () => {
  const { page, inside } = await draw(`<h1>Shown</h1><button>in</button><script>document.body.dataset.ran = "yes"</script>`, { scripts: false });
  await inside.getByText("Shown").waitFor();
  assert.equal(await inside.locator("body").getAttribute("data-ran"), null);
  await page.evaluate(() => { const after = document.createElement("button"); after.id = "after"; document.body.append(after); });
  // WebKit reaches buttons with Alt+Tab, Chromium with Tab.
  const tab = browser.browserType().name() === "webkit" ? "Alt+Tab" : "Tab", met = [];
  for (let i = 0; i < 3 && met.at(-1) !== "after"; i++) { await page.keyboard.press(tab); met.push(await page.evaluate(() => document.activeElement.id || document.activeElement.tagName)); }
  assert.deepEqual(met, ["after"], "the keys go past the page to what follows it");
  await page.close();
});

test("an HTML file opens as its page, at a phone's width too, follows its changes, and Source is its code", async () => {
  const page = await browser.newPage({ viewport: { width: 1200, height: 700 } });
  await page.goto(here);
  await page.evaluate(async () => {
    const { fileView } = await import("/js/file.js");
    window.text = "<h1>First</h1>"; window.version = 1;
    const heard = {};
    window.changed = () => heard["ark:files_changed"]({ paths: ["designs/shop.html"] });
    const ark = { location: {}, isLocal: () => true, toast() {}, reportFocus() {}, resourceRef: () => ({}), resource: async () => ({}), on: (name, fn) => { heard[name] = fn; return () => {}; },
      call: async (method) => method === "file_version" ? { version: window.version } : { path: "designs/shop.html", text: window.text, version: window.version } };
    window.view_ = fileView(document.querySelector("#stage"), "designs/shop.html", ark, {});
  });
  const inside = page.frameLocator("iframe >> nth=-1").frameLocator("iframe");
  await inside.getByText("First").waitFor();
  const width = () => page.locator("iframe").evaluate((el) => el.getBoundingClientRect().width);
  const full = await width();
  await page.getByRole("button", { name: "Phone" }).click();
  assert.equal(await width(), 390);
  await page.evaluate(() => { text = "<h1>Second</h1>"; version = 2; changed(); });
  await inside.getByText("Second").waitFor();
  assert.equal(await width(), 390, "the width stays");
  await page.getByRole("button", { name: "Full" }).click();
  assert.equal(await width(), full);
  await page.getByRole("button", { name: "Source" }).click();
  assert.match(await page.locator("textarea").inputValue(), /Second/);
  await page.getByRole("button", { name: "Page", exact: true }).click();
  await inside.getByText("Second").waitFor();
  await page.close();
});
