// The Terminal on the real page's modules, in the real xterm (ADR 0052, amendment): a
// program's copy reaches the clipboard only from the Terminal in focus, and a dropped file is
// typed at the prompt and not entered.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { after, before, test } from "node:test";
import { createRequire } from "node:module";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { resolve, sep } from "node:path";

const { webkit } = createRequire(import.meta.url)("playwright-core");
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
const types = { js: "text/javascript", css: "text/css", html: "text/html" };
let browser, server, base;
before(async () => {
  server = createServer(async (req, res) => {
    if (req.url === "/") {
      res.setHeader("content-type", "text/html");
      return res.end('<!doctype html><link rel="stylesheet" href="vendor/xterm/xterm.css"><script src="vendor/xterm/xterm.js"></script><textarea id="other"></textarea><div id="queue"></div><div id="term"></div>');
    }
    const file = resolve(root, `.${new URL(req.url, "http://x").pathname}`);
    if (!file.startsWith(root + sep)) return res.writeHead(404).end();
    try {
      res.setHeader("content-type", types[file.split(".").pop()] || "application/octet-stream");
      res.end(await readFile(file));
    } catch { res.writeHead(404).end(); }
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  base = `http://127.0.0.1:${server.address().port}/`;
  browser = await webkit.launch({ headless: true });
});
after(async () => { await browser?.close(); server?.close(); });

/// A page with a Terminal, the clipboard replaced by a list (never the person's), and `refuse`
/// for a browser that writes it on a click only.
async function page() {
  const p = await browser.newPage();
  await p.addInitScript(() => {
    window.copied = [];
    window.reads = 0;
    window.refuse = false;
    Object.defineProperty(navigator, "clipboard", { value: {
      writeText: (t) => window.refuse ? Promise.reject(new Error("NotAllowedError")) : (window.copied.push(t), Promise.resolve()),
      readText: () => { window.reads += 1; return Promise.resolve("secret"); },
    } });
  });
  await p.goto(base);
  await p.evaluate(async () => {
    const local = await import("./js/term-local.js");
    const term = new window.Terminal();
    term.open(document.getElementById("term"));
    window.sent = [];
    term.onData((d) => window.sent.push(d));
    const button = local.copyButton();
    document.body.append(button);
    window.local = local;
    window.term = term;
    window.past = local.clipboardWrites(term, button);
    window.write = (s) => new Promise((ok) => term.write(s, ok));
    window.osc = (text, pc = "c") => write(`\x1b]52;${pc};${btoa(String.fromCharCode(...new TextEncoder().encode(text)))}\x07`);
    term.focus();
  });
  return p;
}

test("a copy from the Terminal in focus reaches the clipboard, and nothing is ever read", async () => {
  const p = await page();
  const got = await p.evaluate(async () => {
    await osc("ñandú\nline two");
    await write("\x1b]52;c;?\x07");
    await write("\x1b]52;c;not base64!\x07");
    return { copied, reads, sent };
  });
  assert.deepEqual(got.copied, ["ñandú\nline two"]);
  assert.equal(got.reads, 0);
  assert.deepEqual(got.sent, [], "a read is not answered");
  const told = p.getByRole("button", { name: "Copied" });
  await told.waitFor();
  assert.ok(await told.isDisabled());
  await told.waitFor({ state: "hidden" });
  await p.close();
});

test("a copy is refused without focus, when too large, and when it is history", async () => {
  const p = await page();
  const got = await p.evaluate(async () => {
    document.getElementById("other").focus();
    await osc("while the person types elsewhere");
    term.focus();
    await osc("x".repeat(local.CLIPBOARD_BYTES + 1));
    past(`\x1b]52;c;${btoa("an old copy")}\x07`);
    await write("");
    await osc("y".repeat(local.CLIPBOARD_BYTES));
    return copied.map((t) => t.length);
  });
  assert.deepEqual(got, [100 * 1024]);
  await p.close();
});

test("where the browser copies on a click only, one button does it", async () => {
  const p = await page();
  await p.evaluate(async () => { window.refuse = true; await osc("from vim"); });
  const button = p.getByRole("button", { name: "Copy" });
  await button.waitFor();
  await p.evaluate(() => { window.refuse = false; });
  await button.click();
  await button.waitFor({ state: "hidden" });
  assert.deepEqual(await p.evaluate(() => copied), ["from vim"]);
  await p.close();
});

const awkward = ["a b.txt", "it's \"quoted\".md", "two\nlines; rm -rf x", "$(id) `id` \\n", "-n", "tab\there\x1b[31m"];

test("a path is one word at a shell's prompt and holds no Enter", async () => {
  const p = await page();
  const typed = await p.evaluate((added) => local.typedPaths({ root: "/home/me/my project", added }), awkward);
  assert.ok(!/[\x00-\x1f]/.test(typed), "no control character is typed");
  for (const shell of ["/bin/bash", "/bin/zsh"]) {
    const out = execFileSync(shell, ["-c", `printf '%s\\0' ${typed}`], { encoding: "utf8" });
    assert.deepEqual(out.split("\0").slice(0, -1), awkward.map((n) => `/home/me/my project/${n}`), shell);
  }
  const rest = await p.evaluate(() => ({
    old: local.typedPaths({ added: ["a b"] }),
    windows: local.typedPaths({ root: "C:\\Users\\me\\p", added: ["it's $x.txt"] }),
  }));
  assert.equal(rest.old, "'./a b' ");
  assert.equal(rest.windows, "'C:\\Users\\me\\p\\it''s $x.txt' ");
  await p.close();
});

test("a dropped file is uploaded and its path typed, not entered", async () => {
  const p = await page();
  const got = await p.evaluate(async () => {
    const calls = [];
    const api = {
      toast: (t) => calls.push(["toast", t]),
      call: async (method, params) => {
        calls.push([method, (params.parts || []).map((part) => part.path)]);
        return method === "upload_add" ? { root: "/srv/p", added: ["notes 2.txt"] } : {};
      },
    };
    const zone = document.getElementById("term");
    let outer = 0;
    document.body.addEventListener("drop", () => { outer += 1; });
    local.dropOnTerminal(zone, () => ({ api, term }));
    const data = new DataTransfer();
    data.items.add(new File(["hi"], "notes.txt"));
    zone.dispatchEvent(new DragEvent("drop", { dataTransfer: data, bubbles: true, cancelable: true }));
    for (let i = 0; i < 100 && !sent.length; i++) await new Promise((ok) => setTimeout(ok, 20));
    return { calls, sent, outer };
  });
  assert.deepEqual(got.calls.map((c) => c[0]), ["upload_parts", "upload_parts", "upload_add"]);
  assert.deepEqual(got.calls[1][1], ["notes.txt"]);
  assert.deepEqual(got.sent, ["'/srv/p/notes 2.txt' "]);
  assert.equal(got.outer, 0, "the conversation does not take it too");
  await p.close();
});
