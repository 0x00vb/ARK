// The `/` commands of an agent's chat (`ark.chatView` with `agent`): the list the runtime sends,
// page commands on the page's own controls, runtime commands as `agent_command` with their report
// in the thread, and everything else to the agent.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createRequire } from "node:module";
import { createServer } from "node:http";
import { mkdir, readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { join, resolve, sep } from "node:path";

const { webkit } = createRequire(import.meta.url)("playwright-core");
const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
let browser;
before(async () => { browser = await webkit.launch({ headless: true }); });
after(async () => { await browser?.close(); });

// `ark_interact::agent_commands`, as `hello` carries it (the Rust test holds the names).
const row = (name, summary, { aliases = [], run = null, program = false } = {}) => ({ name, aliases, summary, run, program });
const COMMANDS = [
  row("new", "Start a new chat", { aliases: ["clear"] }),
  row("resume", "Open an earlier chat", { aliases: ["history"] }),
  row("model", "Change the model", { program: true }),
  row("compact", "Shorten what this chat remembers", { run: "compact" }),
  row("skills", "See its skills", { run: "skills" }),
  row("stop", "Stop the work in this chat", { program: true }),
];

async function fixture(run, { width = 1180, scheme = "light" } = {}) {
  const project = { id: "a", name: "Notes", workspace: "/notes" };
  const chat = { id: "chat-a", title: "First draft", project: "a" };
  const summary = () => ({ name: "Notes", tagline: "", model: "mock", grants: [], project, session: { ...chat, turns: 0 }, location: { runtime: "fixture", project: "a", session: chat.id }, execution_mode: "auto", execution_mode_revision: 0 });
  const errors = [], commands = [];
  let answer = () => ({ report: { blocks: [{ type: "text", text: "Nothing was deleted.", tone: "muted" }] } });
  const rpc = (method, params) => {
    if (method === "hello") return { summary: summary(), ui: {}, commands: [], agent_commands: COMMANDS, seq: 0, working: [], approvals: [], runtime: "fixture" };
    if (method === "summary") return summary();
    if (method === "resource" && params.operation.kind === "agent_command") {
      commands.push(params.operation.input);
      return answer(params.operation.input);
    }
    if (method === "resource") return params.operation.kind === "board" ? null : [];
    if (method === "projects") return [{ ...project, current: true }];
    if (method === "folder_sections") return { sections: [], offers: [] };
    if (method === "folder_plugins") return { plugins: [] };
    if (method === "sessions") return [];
    if (method === "places") return { here: "This computer", places: [] };
    if (method === "attention_all") return { items: [], notes: [], away: [] };
    if (method === "dictation_status") return { status: "unavailable" };
    if (method === "context") return { total: 0, budget: 64000 };
    return [];
  };
  const server = createServer(async (req, res) => {
    try {
      if (req.url === "/manifest.webmanifest") { res.setHeader("content-type", "application/manifest+json"); res.end(JSON.stringify({ name: "Fixture" })); return; }
      if (req.url === "/events") { res.writeHead(200, { "content-type": "text/event-stream" }); res.write(": ready\n\n"); return; }
      if (req.url === "/session") { res.setHeader("content-type", "application/json"); res.end(JSON.stringify({ signed_in: true, pairing: false })); return; }
      if (req.url === "/rpc") {
        let body = ""; for await (const chunk of req) body += chunk;
        const { method, params } = JSON.parse(body);
        res.setHeader("content-type", "application/json");
        try { res.end(JSON.stringify({ ok: true, result: rpc(method, params) })); }
        catch (error) { res.end(JSON.stringify({ ok: false, error: error.message })); }
        return;
      }
      const pathname = new URL(req.url, "http://fixture").pathname;
      const path = resolve(root, `.${pathname === "/" ? "/index.html" : pathname}`);
      assert.ok(path.startsWith(root.endsWith(sep) ? root : root + sep));
      res.setHeader("content-type", path.endsWith(".js") ? "text/javascript" : path.endsWith(".css") ? "text/css" : "text/html");
      res.end(await readFile(path));
    } catch { res.writeHead(404); res.end(); }
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const context = await browser.newContext({ viewport: { width, height: 760 }, colorScheme: scheme });
  const page = await context.newPage();
  page.setDefaultTimeout(5000);
  page.on("pageerror", (error) => errors.push(error.message));
  try {
    await page.goto(`http://127.0.0.1:${server.address().port}/index.html`);
    await page.locator("#input").waitFor();
    await page.waitForFunction(() => window.ark?.agentCommands().length > 0);
    // A chat view as an app mounts one for an agent, over the whole window.
    await page.evaluate(async () => {
      const { chatView } = await import("/js/chat-view.js");
      const mount = document.createElement("div");
      mount.id = "agent";
      mount.style.cssText = "position:fixed;inset:0;z-index:50;background:var(--bg);display:flex;flex-direction:column";
      document.body.append(mount);
      window.did = [];
      window.sent = [];
      window.chatWith = { name: "Writer", chat: { id: "c1" }, model: () => window.did.push("model") };
      const base = Object.assign(Object.create(window.ark), {
        newSession: () => window.did.push("new"),
        history: (words) => window.did.push(`history ${words}`.trim()),
      });
      window.view = chatView(mount, base, {
        submit: (text) => window.sent.push(text),
        stop: () => window.did.push("stop"),
        agent: () => window.chatWith,
        placeholder: "Ask Writer",
      });
      window.view.render([]);
    });
    await run(page, { commands, answer: (next) => { answer = next; } });
    assert.deepEqual(errors, []);
  } finally {
    await context.close();
    server.closeAllConnections();
    await new Promise((ok) => server.close(ok));
  }
}

const field = (page) => page.locator("#agent textarea");
const rows = (page) => page.locator("#agent .slash-item:visible .slash-name").allTextContents();
const say = async (page, text) => { await field(page).fill(text); await field(page).press("Enter"); };
const did = (page) => page.evaluate(() => window.did.splice(0));
const sent = (page) => page.evaluate(() => window.sent.splice(0));

test("/ lists what works in this chat now, and Escape closes the list", async () => {
  await fixture(async (page) => {
    await field(page).fill("/");
    assert.deepEqual(await rows(page), ["/new", "/resume", "/model", "/compact", "/skills"]);
    await field(page).press("Escape");
    assert.deepEqual(await rows(page), []);
    await field(page).fill("");
    await page.evaluate(() => window.view.setComposer({ running: true }));
    await field(page).fill("/");
    assert.deepEqual(await rows(page), ["/new", "/resume", "/model", "/compact", "/skills", "/stop"]);
  });
});

test("page commands use the page's own controls, by Enter, click, alias and arrows", async () => {
  await fixture(async (page) => {
    await say(page, "/clear");
    await say(page, "/ne");
    await field(page).fill("/");
    await field(page).press("ArrowDown");
    await field(page).press("Enter");
    await field(page).fill("/mo");
    await page.locator("#agent .slash-item").first().click();
    await say(page, "/resume last week");
    await page.evaluate(() => window.view.setComposer({ running: true }));
    await say(page, "/stop");
    assert.deepEqual(await did(page), ["new", "new", "history", "model", "history last week", "stop"]);
    assert.deepEqual(await sent(page), []);
    assert.equal(await field(page).inputValue(), "");
  });
});

test("Tab completes without running", async () => {
  await fixture(async (page) => {
    await field(page).fill("/com");
    await field(page).press("Tab");
    assert.equal(await field(page).inputValue(), "/compact ");
    assert.deepEqual(await did(page), []);
  });
});

test("a slash word that is not a command here goes to the agent", async () => {
  await fixture(async (page, { commands }) => {
    await say(page, "/etc is full");
    await say(page, "/context");
    await say(page, "/new ideas for the menu");
    await say(page, "/stop");
    assert.deepEqual(await sent(page), ["/etc is full", "/context", "/new ideas for the menu", "/stop"]);
    assert.deepEqual(commands, []);
  });
});

test("a runtime command draws its report in the chat and sends nothing to the agent", async () => {
  await fixture(async (page, { commands }) => {
    await say(page, "/compact");
    const report = page.locator("#agent .sysmsg");
    await report.getByText("Nothing was deleted.").waitFor();
    assert.equal(await report.locator(".sysmsg-cmd").textContent(), "/compact");
    assert.deepEqual(commands, [{ agent: "Writer", chat: { id: "c1" }, command: "compact" }]);
    assert.deepEqual(await sent(page), []);
    // It stays in a chat with no message, and then before the turn that comes after it.
    await page.evaluate(() => window.view.render([]));
    assert.equal(await report.count(), 1);
    await page.evaluate(() => window.view.render([{ key: "t1", input: "Hello", output: "Hi.", ok: true, steps: [] }]));
    const order = await page.evaluate(() => [...document.querySelector("#agent .thread").children].map((el) => el.classList[0]));
    assert.deepEqual(order, ["sysmsg", "turn"]);
    await page.evaluate(() => window.view.reset());
    assert.equal(await report.count(), 0);
  });
});

test("a command the computer cannot run says why", async () => {
  await fixture(async (page, { answer }) => {
    answer(() => { throw new Error("Update ARK on studio to do this from here"); });
    await say(page, "/skills");
    await page.getByText("Update ARK on studio to do this from here").waitFor();
    assert.equal(await page.locator("#agent .sysmsg").count(), 0);
  });
});

test("an agent on another program lists only what reaches it, and a chat without an agent keeps /new", async () => {
  await fixture(async (page) => {
    await page.evaluate(() => { window.chatWith = { ...window.chatWith, program: true }; });
    await field(page).fill("/");
    assert.deepEqual(await rows(page), ["/model"]);
    await page.evaluate(() => { window.chatWith = null; });
    await field(page).fill("/n");
    assert.deepEqual(await rows(page), []);
    await say(page, "/new");
    assert.deepEqual(await did(page), ["new"]);
  });
});

/// `ARK_UI_SHOTS=<folder>` keeps pictures of the list.
test("the list fits light, dark, wide and phone", async () => {
  for (const scheme of ["light", "dark"]) {
    for (const width of [1180, 390]) {
      await fixture(async (page) => {
        await page.evaluate(() => window.view.setComposer({ running: true }));
        await field(page).fill("/");
        const box = await page.locator("#agent .palette.slash").boundingBox();
        const input = await page.locator("#agent form.composer").boundingBox();
        assert.ok(box.x >= 0 && box.x + box.width <= width, `${scheme} ${width}: ${box.x} ${box.width}`);
        assert.ok(box.y >= 0 && box.y + box.height <= input.y, `${scheme} ${width}: clear of the message box`);
        assert.ok(Math.abs(box.x - input.x) <= 1 && Math.abs(box.width - input.width) <= 2, `${scheme} ${width}: as wide as the message box`);
        if (!process.env.ARK_UI_SHOTS) return;
        await mkdir(process.env.ARK_UI_SHOTS, { recursive: true });
        await page.screenshot({ path: join(process.env.ARK_UI_SHOTS, `slash-${width}-${scheme}.png`) });
      }, { width, scheme });
    }
  }
});
