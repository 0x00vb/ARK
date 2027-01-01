import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { resolve } from "node:path";

const root = resolve(process.env.ARK_UI_WEB_ROOT || fileURLToPath(new URL("../../web/", import.meta.url)));
globalThis.document = { hidden: false };
const ahead = await import(pathToFileURL(resolve(root, "js/read-ahead.js")));
const wait = (ms) => new Promise((done) => setTimeout(done, ms));
beforeEach(() => { document.hidden = false; });

test("what is kept is bounded, the oldest goes first, and it is given once", () => {
  const big = { words: "x".repeat(3 * 1024 * 1024) };
  for (const key of ["a", "b", "c"]) ahead.keep(key, big);
  assert.deepEqual(["a", "b", "c"].map(ahead.has), [false, true, true]);
  assert.equal(ahead.take("b").words.length, big.words.length);
  assert.equal(ahead.take("b"), undefined);
  ahead.keep("huge", { words: "x".repeat(9 * 1024 * 1024) });
  assert.deepEqual([ahead.has("huge"), ahead.has("c")], [false, true], "too big to keep drops nothing");
});

test("one read at a time, the newest wish wins, and none while the window is hidden", async () => {
  const read = [];
  let end;
  ahead.intend(() => { read.push(1); return new Promise((done) => { end = done; }); }, 0);
  await wait(20);
  for (const n of [2, 3]) { ahead.intend(async () => read.push(n), 0); await wait(20); }
  assert.deepEqual(read, [1]);
  end();
  await wait(20);
  assert.deepEqual(read, [1, 3]);
  document.hidden = true;
  ahead.intend(async () => read.push(4), 0);
  await wait(20);
  ahead.intend(async () => read.push(5));
  ahead.forget();
  await wait(200);
  assert.deepEqual(read, [1, 3]);
});

test("a read that ends after a chat was opened keeps nothing", async () => {
  let end;
  ahead.intend(async () => { await new Promise((done) => { end = done; }); ahead.keep("late", { words: "x" }); }, 0);
  await wait(20);
  ahead.opened();
  end();
  await wait(20);
  assert.equal(ahead.has("late"), false);
  ahead.keep("after", { words: "x" });
  assert.equal(ahead.take("after").words, "x");
});

test("after a long chat there is no room to read another one unasked", () => {
  for (const key of ["a", "b", "c", "d", "e", "f", "huge"]) ahead.take(key);
  ahead.take("after");
  ahead.keep("short", { words: "x" });
  assert.equal(ahead.full(), false);
  ahead.keep("long", { words: "x".repeat(5 * 1024 * 1024) });
  assert.equal(ahead.full(), true);
  ahead.take("long");
  assert.equal(ahead.full(), false);
});

test("a job of several reads is told to stop: a chat opened, a hidden window", async () => {
  for (const stop of [() => ahead.opened(), () => { document.hidden = true; }]) {
    document.hidden = false;
    let end;
    const seen = [];
    ahead.intend(async () => { seen.push(ahead.stopped()); await new Promise((done) => { end = done; }); seen.push(ahead.stopped()); }, 0);
    await wait(20);
    stop();
    end();
    await wait(20);
    assert.deepEqual(seen, [false, true]);
  }
});

test("a slow read stops reading ahead for a while", async () => {
  const read = [];
  ahead.intend(async () => { await wait(1600); read.push("slow"); }, 0);
  await wait(1700);
  ahead.intend(async () => read.push("next"), 0);
  await wait(50);
  assert.deepEqual(read, ["slow"]);
});
