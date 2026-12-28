// R6 (readiness review 2026-12-09): a turn that failed never shows the runtime's raw text.
// R22: a runtime behind a proxy offers no notifications row on Devices.
import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createRequire } from "node:module";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";
import { plainFailure } from "../../web/js/failure.js";

const LIMIT = "This AI is busy or at its limit. Try again soon or pick another model.";
const SIGN_IN = "This AI needs you to sign in again.";
const TROUBLE = "This AI is having trouble right now. Try again in a moment.";
const UNREADABLE = "This AI sent a reply ARK could not read. Try again.";
const GENERIC = "Something went wrong with this AI. Try again.";

// Raw shapes as ark-model and ark-runtime word them (`ProviderError`, `ArkError::Provider`).
const cases = [
  ["provider: anthropic returned 401: {\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\"message\":\"invalid x-api-key\"}}", SIGN_IN],
  ["provider: openai returned 403: {\"error\":{\"message\":\"Forbidden\"}}", SIGN_IN],
  ["provider: missing credential: ANTHROPIC_API_KEY", SIGN_IN],
  ["Claude Code: Not logged in. Please run /login. Sign in with `claude auth login`", SIGN_IN],
  ["provider: anthropic returned 429: {\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\"}}", LIMIT],
  ["Claude Code: You've hit your usage limit. It resets in 2h 10m. Use another model meanwhile (/model).", LIMIT],
  ["provider: anthropic is overloaded: {\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}", TROUBLE],
  ["provider: openai returned 503: upstream unavailable", TROUBLE],
  ["provider: anthropic sent a malformed reply: EOF while parsing a string at line 1 column 80", UNREADABLE],
  ["serde: expected value at line 1 column 1", UNREADABLE],
  ["provider: anthropic refused the request: {\"error\":\"unsupported schema\"}", GENERIC],
  ["store: database is locked", GENERIC],
  ["io: No such file or directory (os error 2)", GENERIC],
];

for (const [raw, text] of cases) {
  test(`a failure in the runtime's words reads in plain words: ${raw.slice(0, 48)}`, () => {
    const plain = plainFailure(raw);
    assert.equal(plain?.text, text);
    assert.doesNotMatch(plain.text, /provider|\{|\/model|auth login|\b4\d\d\b|serde/i);
  });
}

test("what to do: pick another model for a limit or an outage, nothing for a sign-in or the rest", () => {
  assert.equal(plainFailure(cases[0][0]).action, undefined, "a sign-in failure has no Choose model button");
  assert.equal(plainFailure(cases[4][0]).action, "model");
  assert.equal(plainFailure(cases[6][0]).action, "model");
  assert.equal(plainFailure(cases[8][0]).action, undefined);
  assert.equal(plainFailure(cases[11][0]).action, undefined);
});

test("a provider's refusal drops its prefix: plain words stay, a missing model asks for another, a spec asks for a model", () => {
  assert.deepEqual(plainFailure("provider: anthropic error: This account is unavailable. Choose an account or reconnect it in Models."),
    { text: "This account is unavailable. Choose an account or reconnect it in Models." });
  assert.deepEqual(plainFailure("provider: openai error: The model gpt-9 does not exist"),
    { text: "The model gpt-9 does not exist", action: "model" });
  assert.deepEqual(plainFailure("provider: model error: say which provider: <provider>:gpt"), { text: "Choose a model.", action: "model" });
  assert.equal(plainFailure("provider: openai error: {\"error\":{\"message\":\"bad\"}}").text, "Something went wrong with this AI. Try again.");
  for (const shown of [plainFailure("provider: openai error: The model gpt-9 does not exist").text]) assert.doesNotMatch(shown, /\berror:|provider/);
});

test("a limit also reads as one when the text says hit your limit", () => {
  assert.equal(plainFailure("Claude Code: You have hit your limit. Resets at 5pm.").text, LIMIT);
  assert.equal(plainFailure("provider: openai returned 429: hit your limit").text, LIMIT);
});

test("a number is a status only in a status context", () => {
  assert.equal(plainFailure("provider: gateway returned 401: no").text, SIGN_IN);
  assert.equal(plainFailure("provider: upstream status 429 {}").text, LIMIT);
  assert.equal(plainFailure("provider: HTTP 500 {}").text, TROUBLE);
  assert.equal(plainFailure("provider: failed (401) {}").text, SIGN_IN);
  for (const raw of ["provider: read 401 bytes {x}", "provider: line 500 of the reply {x}", "provider: error {429 items}"]) {
    assert.equal(plainFailure(raw).text, GENERIC, raw);
  }
});

test("an unreachable model keeps its words", () => {
  const raw = "provider: http: error sending request for url (http://localhost:11434/api/chat)";
  assert.equal(plainFailure(raw).text, "That model is not available here. Pick another.");
  assert.equal(plainFailure("provider: http: error sending request for url (https://api.example.com/v1)").text, "Could not reach the model. Try again, or pick another.");
});

test("words already written for the person pass through, with or without the provider prefix", () => {
  for (const words of ["Your balance is used up. Add credit to continue.", "No computer of yours is lending ChatGPT right now. Open ARK on your Mac, or choose an AI.", "The disk is full.", "A file over 500 KB cannot be attached.", "Sign in to continue.", "You are rate limited by the clock."]) {
    assert.equal(plainFailure(words), null, words);
    assert.deepEqual(plainFailure(`provider: ${words}`), { text: words }, `provider: ${words}`);
  }
  assert.equal(plainFailure(null), null);
  assert.equal(plainFailure(""), null);
});

test("a plain message never gets the Choose model button, a model message always does", () => {
  assert.equal(plainFailure("provider: A file over 500 KB cannot be attached.").action, undefined);
  assert.deepEqual(plainFailure("provider: Choose a model."), { text: "Choose a model.", action: "model" });
  assert.deepEqual(plainFailure("provider: gpt-4 was retired by openai. Pick another model."), { text: "gpt-4 was retired by openai. Pick another model.", action: "model" });
  assert.equal(plainFailure("Choose a model.").action, "model");
  assert.equal(plainFailure("gpt-4 was retired by OpenAI. Pick another model.").action, "model");
});

const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
const types = { ".js": "text/javascript", ".css": "text/css", ".html": "text/html" };
let browser;
let server;
let base;

before(async () => {
  const { webkit } = createRequire(import.meta.url)("playwright-core");
  browser = await webkit.launch({ headless: true });
  server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://x");
    if (url.pathname === "/t.html") { res.setHeader("content-type", "text/html"); res.end("<!doctype html><link rel=stylesheet href=/app.css><div id=el></div>"); return; }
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

/// What Settings › Devices draws for a `/session` reply, with the browser able to push.
async function devices(session) {
  const context = await browser.newContext();
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/t.html`);
  const out = await page.evaluate(async (session) => {
    window.PushManager ||= function PushManager() {};
    window.Notification ||= Object.assign(function Notification() {}, { permission: "default" });
    if (!navigator.serviceWorker) Object.defineProperty(navigator, "serviceWorker", { value: { getRegistration: async () => null }, configurable: true });
    window.fetch = async () => new Response(JSON.stringify(session), { headers: { "content-type": "application/json" } });
    const { registerDevices } = await import("/js/devices.js");
    let section = null;
    await registerDevices({ setting: (s) => (section = s), call: async () => [], pairCode: async () => ({}) });
    if (!section) return { registered: false };
    const el = document.getElementById("el");
    section.render(el);
    await new Promise((ok) => setTimeout(ok, 100));
    return { registered: true, text: el.innerText };
  }, session);
  await context.close();
  assert.deepEqual(errors, []);
  return out;
}

test("a runtime behind a proxy offers no notifications row and keeps the pairing code (R22)", async () => {
  const own = await devices({ pairing: true });
  assert.match(own.text, /Notifications on this device/);
  assert.match(own.text, /Add a device/);
  const fronted = await devices({ pairing: true, entry: "https://app.example.com/" });
  assert.doesNotMatch(fronted.text, /Notifications on this device/);
  assert.match(fronted.text, /Sign in another device/);
  assert.match(fronted.text, /Add a device/);
});

test("a run ended by one of its limits stops calmly, without the limit's name", () => {
  assert.deepEqual(plainFailure("budget exceeded: silence: nothing for 5400s"), { text: "Nothing new was happening, so it stopped here.", calm: true });
  assert.deepEqual(plainFailure("Daily token limit reached: ceo used 20000001 of 20000000 tokens on scheduled work today."), { text: "It has done its work for today. It goes on tomorrow.", calm: true });
  for (const limit of ["time: 3600s", "time: 24 hours", "tokens: 4000120 of 4000000", "model calls: 251 of 250"]) {
    assert.deepEqual(plainFailure(`budget exceeded: ${limit}`), { text: "It stopped here before it was done.", calm: true });
  }
});
