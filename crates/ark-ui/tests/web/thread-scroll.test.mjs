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

before(async () => {
  browser = await webkit.launch({ headless: true });
  server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://x");
    if (url.pathname === "/t.html") {
      res.setHeader("content-type", "text/html");
      res.end(`<!doctype html><link rel="stylesheet" href="/app.css"><body>
<div style="width:600px"><div id="scroller" style="height:400px;overflow:auto"><div id="thread" class="thread"></div></div></div>
<script type="module">
import { Thread } from "/js/conversation.js";
const api = { call: async () => ({}), toast() {} };
const thread = new Thread(document.getElementById("thread"), document.getElementById("scroller"), api, { inspect: false });
const lines = [];
for (let i = 0; i < 20; i++) lines.push("Earlier paragraph " + i + ".");
thread.renderStored([{ input: "Hello", index: 0, answer: lines.join("\\n\\n") }]);
window.thread = thread;
window.scroller = document.getElementById("scroller");
// A live turn streams a chunk every 60 ms until stopped.
window.stream = () => {
  thread.begin("Go");
  window.chunks = 0;
  window.timer = setInterval(() => thread.event({ kind: "text", text: "Streaming sentence " + window.chunks++ + ". " }), 60);
};
window.stopStream = () => { clearInterval(window.timer); thread.finish({ index: 1 }); };
window.ready = true;
</script>`);
      return;
    }
    const file = resolve(root, "." + url.pathname);
    if (!file.startsWith(root + sep)) { res.writeHead(403).end(); return; }
    try {
      const ext = file.slice(file.lastIndexOf("."));
      res.setHeader("content-type", types[ext] || "application/octet-stream");
      res.end(await readFile(file));
    } catch { res.writeHead(404).end(); }
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  base = `http://127.0.0.1:${server.address().port}`;
});
after(async () => {
  await browser?.close();
  server?.close();
});

async function streaming() {
  const page = await browser.newPage({ viewport: { width: 700, height: 600 } });
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  await page.evaluate(() => window.stream());
  // Live and following: several chunks in, the page sits on the end.
  await page.waitForFunction(() => window.chunks > 5 && window.thread.stick && scroller.scrollTop > 1000);
  await page.mouse.move(300, 200);
  return page;
}
const gap = (page) => page.evaluate(() => scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight);

test("a small scroll up while text streams stays where the person put it", async () => {
  const page = await streaming();
  const top = await page.evaluate(() => scroller.scrollTop);
  await page.mouse.wheel(0, -30);
  await page.waitForFunction((t) => scroller.scrollTop < t, top);
  await page.waitForTimeout(500);
  assert.ok(await gap(page) >= 30, `still near the bottom: gap ${await gap(page)}`);
  await page.close();
});

test("a long scroll up reaches older content and stays while text streams", async () => {
  const page = await streaming();
  await page.mouse.wheel(0, -600);
  await page.waitForTimeout(100);
  const at = await page.evaluate(() => scroller.scrollTop);
  await page.waitForTimeout(500);
  assert.equal(await page.evaluate(() => scroller.scrollTop), at);
  await page.close();
});

test("scrolling back to the bottom follows the stream again, and a new message always does", async () => {
  const page = await streaming();
  await page.mouse.wheel(0, -200);
  await page.waitForTimeout(200);
  await page.evaluate(() => { scroller.scrollTop = scroller.scrollHeight; });
  await page.waitForTimeout(400);
  const before = await page.evaluate(() => scroller.scrollHeight);
  await page.waitForTimeout(300);
  assert.ok(await page.evaluate(() => scroller.scrollHeight) > before, "still streaming");
  assert.ok(await gap(page) < 4, `follows again: gap ${await gap(page)}`);
  await page.mouse.wheel(0, -200);
  await page.waitForTimeout(100);
  await page.evaluate(() => { window.stopStream(); window.thread.begin("Again"); });
  await page.waitForTimeout(200);
  assert.ok(await gap(page) < 4, "a new turn scrolls to its start");
  await page.close();
});

test("a wheel over a code block that scrolls itself does not stop the stream following", async () => {
  const page = await streaming();
  // A block at the end of the thread with its own scroll, already scrolled down a little.
  await page.evaluate(() => {
    const inner = document.createElement("div");
    inner.id = "inner";
    inner.style.cssText = "height:60px;overflow:auto";
    inner.innerHTML = '<div style="height:600px">code</div>';
    window.thread.root.append(inner);
    inner.scrollTop = 100;
    scroller.scrollTop = scroller.scrollHeight;
  });
  await page.waitForFunction(() => window.thread.stick);
  const box = await page.locator("#inner").boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(0, -30);
  await page.waitForFunction(() => document.querySelector("#inner").scrollTop < 100);
  await page.waitForTimeout(300);
  assert.equal(await page.evaluate(() => window.thread.stick), true, "the thread still follows");
  await page.close();
});

test("a click in the margin beside the thread does not stop the stream following", async () => {
  const page = await streaming();
  await page.evaluate(() => { document.getElementById("thread").style.maxWidth = "300px"; });
  await page.mouse.click(20, 200);
  await page.waitForTimeout(300);
  assert.equal(await page.evaluate(() => window.thread.stick), true);
  await page.close();
});

test("a conversation opens at its newest message, with no arrow", async () => {
  const page = await browser.newPage({ viewport: { width: 700, height: 600 } });
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  await page.waitForFunction(() => scroller.scrollTop > 0);
  assert.ok(await gap(page) < 4, `at the end: gap ${await gap(page)}`);
  const arrow = page.locator(".jump-end");
  assert.equal(await arrow.getAttribute("data-show"), "false");
  assert.equal(await arrow.isVisible(), false);
  assert.equal(await arrow.evaluate((b) => b.tabIndex), -1);
  await page.close();
});

test("away from the newest message an arrow appears, and it takes the person back and follows", async () => {
  const page = await streaming();
  const arrow = page.locator(".jump-end");
  assert.equal(await arrow.isVisible(), false, "no arrow while following");
  await page.mouse.wheel(0, -600);
  await page.waitForFunction(() => document.querySelector(".jump-end").dataset.show === "true");
  await page.waitForTimeout(250);
  assert.equal(await arrow.isVisible(), true);
  assert.equal(await arrow.evaluate((b) => b.tabIndex), 0);
  assert.equal(await page.evaluate(() => window.thread.stick), false);
  // It sits over the bottom of the conversation, centred.
  const box = await arrow.boundingBox();
  const area = await page.locator("#scroller").boundingBox();
  assert.ok(box.y + box.height <= area.y + area.height && box.y + box.height > area.y + area.height - 60, `near the bottom: ${JSON.stringify(box)}`);
  assert.ok(Math.abs(box.x + box.width / 2 - (area.x + area.width / 2)) < 2, "centred");
  await arrow.click();
  await page.waitForFunction(() => window.thread.stick && scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 4);
  await page.waitForFunction(() => document.querySelector(".jump-end").dataset.show === "false");
  // Still streaming: it keeps following after the jump.
  const before = await page.evaluate(() => scroller.scrollHeight);
  await page.waitForFunction((b) => scroller.scrollHeight > b, before);
  await page.waitForTimeout(150);
  assert.ok(await gap(page) < 4, `follows: gap ${await gap(page)}`);
  await page.close();
});

test("content that grows on its own keeps the end in view while following", async () => {
  const page = await browser.newPage({ viewport: { width: 700, height: 600 } });
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready && scroller.scrollTop > 0);
  await page.evaluate(() => {
    const late = document.createElement("div");
    late.style.height = "1px";
    window.thread.root.append(late);
    setTimeout(() => { late.style.height = "500px"; }, 50);
  });
  await page.waitForTimeout(300);
  assert.ok(await gap(page) < 4, `at the end: gap ${await gap(page)}`);
  await page.close();
});

test("with reduced motion the arrow jumps to the end at once", async () => {
  const page = await browser.newPage({ viewport: { width: 700, height: 600 }, reducedMotion: "reduce" });
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready && scroller.scrollTop > 0);
  await page.evaluate(() => { scroller.scrollTop = 0; });
  await page.waitForFunction(() => document.querySelector(".jump-end").dataset.show === "true");
  await page.evaluate(() => document.querySelector(".jump-end").click());
  assert.ok(await gap(page) < 4, `at once: gap ${await gap(page)}`);
  await page.close();
});

test("a closed conversation stops following its size", async () => {
  const page = await browser.newPage({ viewport: { width: 700, height: 600 } });
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready && scroller.scrollTop > 0);
  const top = await page.evaluate(() => scroller.scrollTop);
  await page.evaluate(() => {
    window.thread.dispose();
    const late = document.createElement("div");
    late.style.height = "500px";
    window.thread.root.append(late);
  });
  await page.waitForTimeout(200);
  assert.equal(await page.evaluate(() => scroller.scrollTop), top);
  await page.close();
});

test("text drawn again at the same height does not let go of the end", async () => {
  const page = await browser.newPage({ viewport: { width: 700, height: 600 } });
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready && window.thread.stick && scroller.scrollTop > 100);
  await page.waitForTimeout(200);
  // Drawn after the frame's snap to the end: the view is cut to the short height for a moment.
  await page.evaluate(() => new Promise((ok) => requestAnimationFrame(() => {
    const last = window.thread.root.querySelector(".prose");
    const html = last.innerHTML;
    last.innerHTML = "<p>short</p>";
    void scroller.scrollTop;
    last.innerHTML = html;
    ok();
  })));
  await page.waitForTimeout(200);
  assert.equal(await page.evaluate(() => window.thread.stick), true, "the thread still follows");
  assert.ok(await gap(page) < 4, `at the end: gap ${await gap(page)}`);
  await page.close();
});

// Older turns by themselves: thirty turns from `from`, and a read that arrives when the test says.
async function paged(from, run) {
  const page = await browser.newPage();
  await page.goto(`${base}/t.html`);
  await page.waitForFunction(() => window.ready);
  await page.evaluate((from) => {
    const turns = (a, b) => Array.from({ length: b - a }, (_, i) => ({ index: a + i, input: `Question ${a + i}.`, answer: `Answer ${a + i}.\n\nIt has a second line.` }));
    window.turns = turns;
    window.asked = [];
    thread.api.loadEarlier = (before) => {
      asked.push(before);
      return thread.readEarlier(() => new Promise((done, fail) => {
        window.arrive = () => done(turns(before - 30, before));
        window.fail = () => fail(new Error("away"));
      })).catch(() => {});
    };
    thread.clear();
    thread.renderStored(turns(from, from + 30), { hasMore: true });
    thread.scroll(true);
  }, from);
  await page.waitForTimeout(200);
  try { await run(page); } finally { await page.close(); }
}
// The person scrolls up to `top`.
const up = async (page, top) => {
  await page.evaluate((top) => { scroller.dispatchEvent(new WheelEvent("wheel", { deltaY: -200 })); scroller.scrollTop = top; }, top);
  await page.waitForTimeout(100);
};
const asked = (page) => page.evaluate(() => window.asked);
const placeOf = (page, words) => page.getByText(words, { exact: true }).evaluate((el) => el.getBoundingClientRect().top);
async function arrives(page, words) {
  const before = await placeOf(page, words);
  await page.evaluate(() => arrive());
  await page.waitForTimeout(200);
  const now = await placeOf(page, words);
  assert.ok(Math.abs(now - before) < 2, `the line read moved from ${before} to ${now}`);
}

test("older turns load as the person scrolls near the top, once a page, and what is read stays", () => paged(60, async (page) => {
  assert.deepEqual(await asked(page), [], "a draw asks for nothing");
  await up(page, 1500);
  assert.deepEqual(await asked(page), [], "far from the top");
  await up(page, 300);
  await up(page, 100);
  assert.deepEqual(await asked(page), [60], "one read while one is out");
  await arrives(page, "Question 62.");
  assert.equal(await page.locator(".turn").count(), 60);
  await up(page, 100);
  assert.deepEqual(await asked(page), [60, 30]);
  await arrives(page, "Question 31.");
  assert.equal(await page.locator(".load-earlier").count(), 0, "nothing older is left");
}));

test("a read that fails is not asked again by itself; the button asks", () => paged(60, async (page) => {
  await up(page, 100);
  await page.evaluate(() => fail());
  await up(page, 20);
  assert.deepEqual(await asked(page), [60]);
  await page.getByRole("button", { name: "Show earlier turns" }).click();
  assert.deepEqual(await asked(page), [60, 60]);
}));

test("older turns of a chat that left the screen are not put into the next one", () => paged(60, async (page) => {
  await up(page, 100);
  await page.evaluate(() => { thread.clear(); thread.renderStored(turns(0, 3)); arrive(); });
  await page.waitForTimeout(100);
  assert.equal(await page.locator(".turn").count(), 3);
}));

test("the button reached by keyboard stays to be pressed", () => paged(60, async (page) => {
  await page.getByRole("button", { name: "Show earlier turns" }).focus();
  await page.waitForTimeout(150);
  assert.deepEqual(await asked(page), []);
  await page.keyboard.press("Enter");
  assert.deepEqual(await asked(page), [60]);
}));

test("a press and the scroll beside it ask once", () => paged(60, async (page) => {
  await page.evaluate(() => { thread.api.loadEarlier = (before) => asked.push(before); thread.renderStored(turns(0, 0), { hasMore: true }); });
  await page.evaluate(() => { scroller.scrollTop = 0; document.querySelector(".load-earlier").click(); });
  await up(page, 20);
  await up(page, 10);
  assert.deepEqual(await asked(page), [60]);
}));
