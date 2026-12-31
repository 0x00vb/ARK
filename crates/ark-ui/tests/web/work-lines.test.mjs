// A finished turn shows its answer, not its steps. Only a step that went wrong keeps one line,
// named by that step, and the line opens the steps.
import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";

import { webkit } from "./browser.mjs";
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
const types = { ".js": "text/javascript", ".css": "text/css", ".html": "text/html" };
let browser;
let server;
let base;

const page_html = `<!doctype html><link rel="stylesheet" href="/app.css">
<style>html, body { height: 100%; margin: 0; } #host { height: 100%; display: flex; } #host > * { flex: 1; min-width: 0; }</style>
<div id="host"></div>
<script type="module">
import { chatView } from "/js/chat-view.js";
import { Thread } from "/js/conversation.js";
import { registry } from "/js/ext.js";
const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
const api = {
  call: async (method) => method === "picture" ? { data: PNG, media_type: "image/png" } : ({}), toast() {}, on() { return () => {}; }, openFile() {}, popover() {}, ready() {},
  dictationRoute: () => ({ place: "", session: "s", runtime: "fixture" }),
  summary: () => ({ session: { id: "s" }, location: { runtime: "fixture", project: "p", session: "s" } }),
  pendingPlace: () => null, hereName: () => "This computer",
};
const tool = (call, label) => ({ kind: "tool", label, call, action: label.startsWith("Proposed") ? "design.propose" : "files.write" });
const result = (call, error) => ({ kind: "result", call, label: error ? "No such folder" : "done", tone: error ? "error" : "normal" });
window.view = chatView(document.getElementById("host"), api, { submit: async () => {} });
window.view.render([
  { key: "ok", input: "Write it", answer: "Written.", elapsed_ms: 72000, activity: [tool("a", "Writing videos/demo/package.json"), result("a"), tool("b", "Reading record.mjs"), result("b")] },
  { key: "bad", input: "Move it", answer: "The folder is missing.", activity: [tool("c", "Reading notes.md"), result("c"), tool("d", "Moving out/demo.mp4"), result("d", true)] },
  { key: "offer", input: "Keep my stock", answer: "Your list is ready to save.", activity: [tool("f", "Proposing the section Goods"), { ...result("f"), link: "[Goods & more](ark:section/s-1)" }, tool("g", "Proposing the section Goods"), { ...result("g"), link: "[Goods & more](ark:section/s-1)" }] },
  { key: "said", input: "Keep my stock", answer: "Open [Goods](ark:section/s-1) to save it.", activity: [tool("h", "Proposing the section Goods"), { ...result("h"), link: "[Goods](ark:section/s-1)" }] },
  { key: "live", input: "Again", activity: [tool("e", "Rendering the video")], working: { label: "Rendering the video", since: Date.now() } },
]);
window.review = () => {
  registry.toolRenderers.unshift({ match: (action) => action === "design.propose", render: (host) => { host.textContent = "Keep or discard"; } });
  const box = document.createElement("div");
  box.id = "review-box";
  document.body.append(box);
  const thread = new Thread(box, box, api);
  const turn = thread.storedTurnView({ input: "Update this design", index: 0, activity: [tool("p1", "Proposed design change"), result("p1")] });
  box.append(turn.el);
};
window.live = () => {
  const box = document.createElement("div");
  document.body.append(box);
  const thread = new Thread(box, box, api);
  const turn = thread.begin("Use the app");
  const step = (call, action, label) => thread.event({ kind: "event", event: { type: "tool_call" }, activity: { kind: "tool", label, call, action } });
  const done = (call, action, ok) => thread.event({ kind: "event", event: { type: "tool_result", ok, action, invocation: ok ? "inv-" + call : undefined }, activity: { kind: "result", call, label: ok ? "done" : "Permission denied", tone: ok ? "normal" : "error" } });
  step("s1", "computer.see", "Looking at TextEdit");
  done("s1", "computer.see", true);
  step("s2", "files.write", "Writing notes.md");
  done("s2", "files.write", false);
  step("s3", "files.read", "Reading plan.md");
  window.liveTurn = turn;
  return box;
};
window.opened = () => {
  const box = document.createElement("div");
  box.id = "open-box";
  document.getElementById("host").replaceChildren(box);
  const thread = new Thread(box, box, { ...api, call: async (method) => method === "call" ? { call: window.record } : ({}) });
  thread.begin("Run the tests");
  thread.event({ kind: "event", event: { type: "tool_call" }, activity: { kind: "tool", label: "Running the tests", call: "r1", action: "process.start" } });
  window.finish = () => thread.event({ kind: "event", event: { type: "tool_result", ok: true, action: "process.start" }, activity: { kind: "result", call: "r1", label: "done", tone: "normal" } });
};
window.ready = true;
</script>`;

before(async () => {
  browser = await webkit.launch({ headless: true });
  server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://x");
    if (url.pathname === "/t.html") { res.setHeader("content-type", "text/html"); res.end(page_html); return; }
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

test("a finished turn shows no step line; a failed step keeps one that opens the steps; its steps in sight while it runs", async () => {
  const context = await browser.newContext({ viewport: { width: 900, height: 900 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  const turn = (key) => page.locator(".turn").nth(["ok", "bad", "offer", "said", "live"].indexOf(key));

  assert.equal(await turn("ok").locator(".work").isVisible(), false, "work that went right has no line");
  assert.equal(await page.getByText(/more step/).count(), 0);
  assert.equal(await turn("ok").locator(".prose.answer").innerText(), "Written.");

  assert.equal(await turn("bad").locator(".work").isVisible(), false, "it answered, so what failed on the way is a step");
  await turn("bad").locator(".worked").click();
  await turn("bad").locator('.work[data-open="true"] .act[data-status="failed"]').waitFor();
  assert.equal(await turn("bad").locator(".act").count(), 2, "every step is in its place");

  assert.equal(await turn("live").locator(".act-label").innerText(), "Rendering the video");
  assert.equal(await turn("live").locator(".act").isVisible(), true, "the step that runs is in sight");
  assert.equal(await turn("live").locator(".working-line").isVisible(), false, "no second line says the step again");
  assert.equal(await turn("live").locator(".act-meta").innerText(), "", "a step with no known start shows no time, not the turn's");
  assert.deepEqual(errors, []);
  await context.close();
});

test("while a turn runs, a failed step shows its line at once and a picture the agent took shows outside the folded steps", async () => {
  const context = await browser.newContext({ viewport: { width: 900, height: 900 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  await page.evaluate(() => { window.live().id = "live-box"; });
  const box = page.locator("#live-box");
  const head = box.locator(".work-head");
  const failed = box.locator('.act[data-status="failed"]');
  await failed.waitFor();
  assert.equal(await failed.locator(".act-detail").innerText(), "Permission denied", "the failed step, before the turn ends");
  assert.equal(await box.locator('.act[data-status="running"] .act-label').innerText(), "Reading plan.md");
  const shot = box.locator(".act-shot");
  await shot.waitFor();
  assert.equal(await shot.evaluate((el) => !!el.closest(".work")), false, "the picture is not inside the hidden steps");
  assert.equal(await shot.isVisible(), true);
  await page.evaluate(() => window.liveTurn.closeBlocks());
  assert.equal(await shot.isVisible(), true, "and stays after the turn");
  await head.waitFor();
  assert.equal(await head.innerText(), "Writing notes.md");
  assert.deepEqual(errors, []);
  await context.close();
});

test("a step an app shows for review stays in sight after the turn, with its line", async () => {
  const context = await browser.newContext({ viewport: { width: 900, height: 900 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  await page.evaluate(() => window.review());
  const box = page.locator("#review-box");
  assert.equal(await box.locator(".work-head").innerText(), "Proposed design change");
  assert.equal(await box.locator(".act-line").isVisible(), true, "the row to open the review is visible");
  assert.deepEqual(errors, []);
  await context.close();
});

test("a finished turn that took steps says how long it worked, and that line opens and closes its steps", async () => {
  const context = await browser.newContext({ viewport: { width: 900, height: 900 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  const ok = page.locator(".turn").nth(0);
  const line = ok.locator(".worked");
  assert.equal(await line.innerText(), "Worked for 1m 12s");
  assert.equal(await ok.locator(".act").first().isVisible(), false, "the steps stay folded");
  await line.click();
  await ok.locator('.work[data-open="true"] .act').first().waitFor({ state: "visible" });
  assert.equal(await line.getAttribute("aria-expanded"), "true");
  await line.click();
  await page.waitForFunction(() => document.querySelectorAll(".turn")[0].querySelectorAll('.work[data-open="true"]').length === 0);
  assert.equal(await page.locator(".turn").nth(4).locator(".worked").count(), 0, "a running turn has no such line");
  // Live: the turn's own time when it ends; a turn with no step says nothing.
  await page.evaluate(() => { window.live(); window.liveTurn.done({ ok: true, answer: "Done.", elapsed_ms: 4200 }); });
  assert.equal(await page.evaluate(() => window.liveTurn.agent.querySelector(".worked")?.textContent), "Worked for 4s");
  assert.equal(await page.evaluate(async () => {
    const { Thread } = await import("/js/conversation.js");
    const box = document.createElement("div");
    document.body.append(box);
    const turn = new Thread(box, box, window.view.api || {}).storedTurnView({ input: "Hi", index: 3, answer: "Hello.", elapsed_ms: 3000 });
    return turn.el.querySelectorAll(".worked").length;
  }), 0, "a turn with no step says nothing");
  assert.equal(await page.evaluate(async () => (await import("/js/dom.js")).duration(3725000)), "1h 2m");
  await page.evaluate(() => window.review());
  assert.equal(await page.locator("#review-box .worked").count(), 0, "a step to review stays open by itself: no line that opens nothing");
  assert.deepEqual(errors, []);
  await context.close();
});

test("a section an agent offered opens from its turn, once, also when the answer forgot it", async () => {
  const page = await browser.newPage();
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  const links = (n) => page.locator(".turn").nth(n).locator("a.app-link");
  assert.deepEqual(await links(2).allInnerTexts(), ["Goods & more"], "offered twice, one way to it");
  assert.equal(await links(2).getAttribute("data-place"), "section/s-1");
  assert.deepEqual(await links(3).allInnerTexts(), ["Goods"], "the answer's own link is enough");
  assert.equal(await page.locator(".turn").nth(3).locator(".turn-links").count(), 0);
  await page.close();
});

test("a turn's state moves only through turnNext, and its phase is read from it", async () => {
  const { turnStart, turnNext, turnPhase } = await import(resolve(root, "js/turn-state.js"));
  let state = turnStart();
  const seen = [turnPhase(state)];
  for (const event of [
    { type: "step", call: "a" }, { type: "step", call: "b" }, { type: "ask", id: "q" }, { type: "answered", id: "q" },
    { type: "end", call: "a" }, { type: "end", call: "b" }, { type: "write" }, { type: "step", call: "c" },
    { type: "end", call: "c" }, { type: "done" }, { type: "step", call: "late" },
  ]) seen.push(turnPhase((state = turnNext(state, event))));
  assert.deepEqual(seen, ["thinking", "step", "step", "waiting", "step", "step", "thinking", "writing", "step", "thinking", "ended", "ended"]);
  // A stop is not the end: the turn may go on. The end says whether it answered.
  const cut = turnNext(turnNext(turnStart(), { type: "step", call: "a" }), { type: "stopped" });
  assert.equal(turnPhase(cut), "thinking");
  assert.equal(turnPhase(turnNext(cut, { type: "step", call: "b" })), "step");
  assert.deepEqual([true, false].map((answered) => turnNext(cut, { type: "done", answered }).ended), ["answered", "unanswered"]);
});

test("while a turn runs its last steps stay, older ones fold, the current one says its own time, and between steps it is Thinking", async () => {
  const context = await browser.newContext({ viewport: { width: 900, height: 900 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.clock.install();
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  await page.evaluate(async () => {
    const { Thread } = await import("/js/conversation.js");
    const box = document.createElement("div");
    box.id = "long";
    document.body.append(box);
    const thread = new Thread(box, box, { call: async () => ({}), on: () => () => {}, popover() {} });
    thread.begin("Look into it");
    const send = (type, activity, extra) => thread.event({ kind: "event", event: { type, ok: true }, activity, ...extra });
    window.step = (n, at) => send("tool_call", { kind: "tool", label: `Reading file ${n}`, call: `c${n}`, action: "files.read" }, { at: at ?? Date.now() });
    window.done = (n) => send("tool_result", { kind: "result", call: `c${n}`, label: "12 lines" });
    window.say = (text) => thread.event({ kind: "text", text });
    window.end = () => thread.live.done({ ok: true, answer: "Found it.", elapsed_ms: 130000 });
  });
  const box = page.locator("#long");
  const line = box.locator(".working-line");
  await page.clock.runFor(70000);
  assert.equal(await line.locator(".shimmer").innerText(), "Thinking");
  assert.match(await line.locator(".elapsed").innerText(), /^1m 10s · esc to stop$/);
  await page.evaluate(() => { window.say("Let me look."); for (let n = 1; n <= 12; n++) { window.step(n); window.done(n); } window.step(13); });
  assert.equal(await line.isVisible(), false);
  assert.equal(await box.locator(".act:visible").count(), 4);
  assert.equal(await box.locator(".work-earlier").innerText(), "9 earlier steps");
  const now = box.locator('.act[data-status="running"] .act-meta');
  await page.clock.runFor(2000);
  assert.equal(await now.innerText(), "", "no time before 3 s");
  assert.equal(await box.locator(".prose").innerText(), "Let me look.", "what the agent said between calls stays");
  await page.clock.runFor(2000);
  assert.match(await now.innerText(), /^[34]s$/, "its own time, not the turn's");
  await box.locator(".work-earlier").click();
  assert.equal(await box.locator(".act:visible").count(), 13);
  await page.evaluate(() => window.done(13));
  assert.equal(await line.locator(".shimmer").innerText(), "Thinking", "never the last step");
  await page.evaluate(() => window.end());
  assert.equal(await box.locator(".act:visible, .work-earlier").count(), 0, "a finished turn keeps its answer");
  assert.equal(await box.locator(".worked").innerText(), "Worked for 2m 10s");
  await box.locator(".worked").click();
  await page.waitForFunction(() => [...document.querySelectorAll("#long .act")].every((row) => !row.hidden));
  assert.deepEqual(errors, []);
  await context.close();
});

test("each message of a running turn keeps its own steps folded under it", async () => {
  const context = await browser.newContext({ viewport: { width: 900, height: 900 } });
  const page = await context.newPage();
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  await page.evaluate(async () => {
    const { Thread } = await import("/js/conversation.js");
    const box = document.createElement("div");
    box.id = "told";
    document.body.append(box);
    const thread = new Thread(box, box, { call: async () => ({}), on: () => () => {}, popover() {} });
    thread.begin("Fix it");
    const send = (type, activity) => thread.event({ kind: "event", event: { type, ok: true }, activity });
    let n = 0;
    const steps = (count) => {
      for (; count; count--) {
        const call = `c${++n}`;
        send("tool_call", { kind: "tool", label: `Reading file ${n}`, call, action: "files.read" });
        send("tool_result", { kind: "result", call, label: "12 lines" });
      }
    };
    const say = (text) => thread.event({ kind: "text", text });
    say("I will look at the sign-in.");
    steps(3);
    say("Found the cause.");
    steps(6);
    window.say = say;
    window.end = () => thread.live.done({ ok: true, answer: "Fixed.", elapsed_ms: 9000 });
  });
  const box = page.locator("#told");
  const lines = box.locator(".work-earlier");
  assert.deepEqual(await lines.allInnerTexts(), ["3 steps", "2 earlier steps"]);
  assert.equal(await box.locator(".act:visible").count(), 4);
  await lines.first().click();
  assert.equal(await box.locator(".act:visible").count(), 7, "only that message's steps open");
  await lines.first().click();
  await page.evaluate(() => window.say("Now the tests."));
  assert.deepEqual(await lines.allInnerTexts(), ["3 steps", "6 steps"]);
  await page.evaluate(() => window.end());
  assert.equal(await box.locator(".act:visible, .work-earlier").count(), 0);
  assert.equal(await box.locator(".prose:visible").count(), 3, "the messages stay");
  await context.close();
});

test("a working turn drawn again folds per message and keeps the opened steps open", async () => {
  const context = await browser.newContext({ viewport: { width: 900, height: 900 } });
  const page = await context.newPage();
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  await page.evaluate(() => {
    let n = 0;
    const said = (label) => ({ kind: "narration", label });
    const steps = (count) => Array.from({ length: count }, () => {
      const call = `r${++n}`;
      return [{ kind: "tool", label: `Reading file ${n}`, call, action: "files.read" }, { kind: "result", call, label: "12 lines" }];
    }).flat();
    const activity = [said("I will look at the sign-in."), ...steps(6), said("Found the cause."), ...steps(6)];
    const draw = () => window.view.render([{ key: "app", input: "Fix it", activity, working: { label: "Working", since: Date.now() } }]);
    draw();
    window.more = () => { activity.push(...steps(1)); draw(); };
  });
  const lines = page.locator(".work-earlier");
  assert.deepEqual(await lines.allInnerTexts(), ["6 steps", "2 earlier steps"]);
  await lines.first().click();
  await page.evaluate(() => window.more());
  assert.deepEqual(await lines.allInnerTexts(), ["6 steps", "3 earlier steps"]);
  assert.equal(await lines.first().getAttribute("aria-expanded"), "true");
  assert.equal(await lines.last().getAttribute("aria-expanded"), "false");
  assert.equal(await page.locator(".act:visible").count(), 10);
  await context.close();
});

test("rows that come while the answer is written do not write it again", async () => {
  const context = await browser.newContext({ viewport: { width: 900, height: 900 } });
  const page = await context.newPage();
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  await page.evaluate(() => {
    const activity = [{ kind: "tool", label: "Reading a file", call: "r1", action: "files.read" }, { kind: "result", call: "r1", label: "12 lines" }];
    const turn = { key: "app", input: "Fix it", working: { label: "Working", since: Date.now() } };
    window.draw = (streaming, row, end) => {
      if (row) activity.push({ kind: "tool", label: row, call: row, action: "files.read" }, { kind: "result", call: row, label: "ok" });
      window.view.render([{ ...turn, activity, streaming, ...(end ? { working: null, answer: end } : {}) }]);
    };
    window.draw("Fixed: it ");
    window.draw("Fixed: it was the price.", "Checking one");
    window.draw("Fixed: it was the price.", "Checking two");
    // The text is drawn on the next frame.
    return new Promise((drawn) => requestAnimationFrame(() => requestAnimationFrame(drawn)));
  });
  const said = page.locator(".prose");
  assert.deepEqual(await said.allInnerTexts(), ["Fixed: it was the price."]);
  await page.evaluate(() => window.draw("", "Checking three", "Fixed: it was the price."));
  assert.deepEqual(await said.allInnerTexts(), ["Fixed: it was the price."]);
  assert.equal(await page.locator(".prose.answer").count(), 1);
  await context.close();
});

// A stored turn drawn again and a live one that ends must say the same.
const INTERRUPTED = "Interrupted before it finished.";
const CUT = [
  { kind: "tool", label: "Reading notes.md", call: "a", action: "files.read" },
  { kind: "stopped", label: INTERRUPTED, tone: "warning" },
  { kind: "tool", label: "Reading new.txt", call: "b", action: "files.read" },
  { kind: "result", call: "b", label: "12 lines" },
];
const FAILED = [
  { kind: "tool", label: "Reading new.txt", call: "a", action: "files.read" },
  { kind: "result", call: "a", label: "No such file", tone: "error" },
  { kind: "tool", label: "Reading old.txt", call: "b", action: "files.read" },
  { kind: "result", call: "b", label: "3 lines" },
];
const DENIED = [
  { kind: "tool", label: "Writing notes.md", call: "a", action: "files.write" },
  { kind: "approval", label: "denied", call: "a", action: "files.write" },
  { kind: "result", call: "a", label: "Permission denied", tone: "error" },
];
for (const [name, activity, answered, notices, line] of [
  ["interrupted and then done keeps one line saying so", CUT, true, [], INTERRUPTED],
  ["with a failed step and an answer shows its answer, the failure a step", FAILED, true, [], ""],
  ["interrupted and never resumed keeps its notice", CUT.slice(0, 2), false, [INTERRUPTED], ""],
  ["with a step the person denied keeps its line", DENIED, true, [], "Writing notes.md"],
]) test(`a turn ${name}, stored and live`, async () => {
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  await page.evaluate(async ({ activity, answered, interrupted }) => {
    const { Thread } = await import("/js/conversation.js");
    const make = (id) => {
      const box = document.createElement("div");
      box.id = id;
      document.body.append(box);
      return [box, new Thread(box, box, { call: async () => ({}), on: () => () => {}, popover() {}, send() {} })];
    };
    const [box, stored] = make("stored");
    box.append(stored.storedTurn({ input: "Go", index: 0, activity, ...(answered ? { answer: "Done." } : { unfinished: interrupted, interrupted: true }) }));
    const [, live] = make("live");
    live.begin("Go");
    for (const a of activity) live.event({ kind: "event", event: { type: a.kind === "result" ? "tool_result" : "tool_call", ok: a.tone !== "error", action: a.action }, activity: a });
    live.finish(answered ? { ok: true, answer: "Done.", index: 0 } : { ok: false, error: interrupted, index: 0 });
  }, { activity, answered, interrupted: INTERRUPTED });
  for (const id of ["stored", "live"]) {
    const box = page.locator(`#${id}`);
    const said = await box.locator(".notice").allInnerTexts();
    assert.deepEqual([...new Set(said)], notices, `${id}: what stays outside the steps`);
    assert.equal(await box.locator(".work-head:visible").allInnerTexts().then((t) => t.join()), line, `${id}: the problem line`);
    if (answered && activity !== DENIED) {
      assert.equal(await box.locator(line ? '.work[data-open="true"]' : ".act:visible").count(), 0, `${id}: the steps stay folded`);
      await box.locator(".worked").click();
      await box.locator(`.act[data-status="${activity === CUT ? "cut" : "failed"}"]`).first().waitFor({ state: "visible" });
      assert.equal(await box.locator('.work[data-open="true"]').count(), 1, `${id}: one press opens them`);
      const order = await box.locator(".act-label").allTextContents();
      assert.deepEqual(order, activity.filter((a) => a.kind === "tool" || a.kind === "stopped").map((a) => a.label), `${id}: each in its place`);
    }
  }
  assert.deepEqual(errors, []);
  await page.close();
});

test("an opened step shows what it did and what came back; the rest is one fold away", async () => {
  const context = await browser.newContext({ viewport: { width: 390, height: 800 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  const command = `ssh macbook 'du -sh ~/builds/${"x".repeat(120)}'`;
  await page.evaluate((command) => {
    window.record = { action: "process.start", status: "running", input: { command } };
    window.opened();
  }, command);
  const box = page.locator("#open-box");
  await box.locator(".act-line").click();
  const body = box.locator(".act-more .call-body");
  await body.waitFor();
  await page.waitForFunction(() => getComputedStyle(document.querySelector("#open-box .act-more")).opacity === "1");
  assert.equal((await body.innerText()).trim(), command, "while it runs, only what it does");

  await page.evaluate(() => {
    window.record = { ...window.record, status: "ok", duration_ms: 1200, summary: "3 tests passed" };
    window.finish();
  });
  await body.getByText("3 tests passed").waitFor();
  const shown = await body.innerText();
  assert.ok(shown.indexOf(command) < shown.indexOf("3 tests passed"), "the command, then its result");
  assert.doesNotMatch(shown, /process\.start|Arguments|Result the model saw|\{/);

  const summary = body.locator("summary");
  assert.equal(await summary.innerText(), "Details");
  await summary.press("Enter");
  assert.match(await body.innerText(), /process\.start[\s\S]*Arguments[\s\S]*\{/);
  await summary.press("Space");
  assert.doesNotMatch(await body.innerText(), /Arguments/);
  await summary.press("Space");
  await page.evaluate(() => { window.record = { ...window.record, summary: "4 tests passed" }; window.finish(); });
  await body.getByText("4 tests passed").waitFor();
  assert.match(await body.innerText(), /Arguments/, "drawn again, the fold stays open");
  const wide = await body.locator("pre").evaluateAll((all) => all.filter((el) => el.scrollWidth > el.clientWidth + 1).length);
  assert.equal(wide, 0, "a long command wraps");
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 390);

  await page.evaluate(() => { window.record = { action: "files.write", status: "failed", input: { path: "notes/plan.md", text: "hi" }, error: "No such folder" }; window.finish(); });
  await body.getByText("No such folder").waitFor();
  await summary.press("Enter");
  assert.deepEqual((await body.innerText()).split("\n").filter(Boolean), ["notes/plan.md", "No such folder", "failed", "Details"]);
  assert.deepEqual(errors, []);
  await context.close();
});

test("a hand-off that did not happen reads in the chat above the answer, live and read back", async () => {
  const context = await browser.newContext({ viewport: { width: 900, height: 700 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  const words = "Tester did not get the work: Run the tests {all}";
  await page.evaluate((notice) => window.view.render([{ key: "h", input: "Lead the team", answer: "Both pieces are back.", activity: [
    { kind: "tool", label: "Delegating to Tester", call: "d", action: "agents.delegate" },
    { kind: "result", call: "d", label: notice, notice, tone: "error" },
  ] }]), words);
  const said = page.locator(".notice.not-handed");
  assert.equal(await said.isVisible(), true, "it shows with the steps folded");
  assert.equal(await said.innerText(), words);
  assert.equal(await page.locator(".work").isVisible(), false);
  const [above, answer] = [await said.boundingBox(), await page.locator(".prose.answer").boundingBox()];
  assert.ok(above.y < answer.y);

  await page.evaluate(() => { window.live().id = "live-box"; });
  await page.evaluate((notice) => {
    window.liveTurn.thread.event({ kind: "event", event: { type: "tool_result", ok: false, action: "agents.delegate" }, activity: { kind: "result", call: "s3", label: notice, notice, tone: "error" } });
  }, words);
  assert.equal(await page.locator("#live-box .notice.not-handed").innerText(), words);
  assert.deepEqual(errors, []);
  await context.close();
});
