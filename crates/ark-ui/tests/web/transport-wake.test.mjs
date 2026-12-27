import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { SourceTextModule, createContext } from "node:vm";

const source = await readFile(new URL("../../web/js/transport.js", import.meta.url), "utf8");

test("back at the window, the page retries its stream at once and wakes the links", async () => {
  const streams = [];
  const calls = [];
  const listeners = {};
  const cleared = [];
  const context = createContext({
    URL,
    URLSearchParams,
    location: { href: "http://127.0.0.1/", protocol: "http:", hostname: "127.0.0.1", pathname: "/", search: "", hash: "", assign() {}, replace() {} },
    history: { replaceState() {} },
    sessionStorage: { getItem() { return null; }, setItem() {} },
    window: { addEventListener(type, run) { listeners[type] = run; } },
    document: { visibilityState: "visible", addEventListener(type, run) { listeners[type] = run; } },
    fetch: async (path, options) => {
      if (path === "/rpc") calls.push(JSON.parse(options.body).method);
      return { ok: true, status: 200, json: async () => ({ ok: true, result: {}, signed_in: true }) };
    },
    EventSource: class { constructor() { streams.push(this); } close() {} },
    setTimeout() { return 7; },
    clearTimeout(timer) { cleared.push(timer); },
  });
  const module = new SourceTextModule(source, { context });
  await module.link(() => { throw new Error("transport should not import dependencies"); });
  await module.evaluate();
  module.namespace.connect().subscribe(() => {});
  const flush = async () => { for (let i = 0; i < 4; i += 1) await new Promise((resolve) => setImmediate(resolve)); };
  await flush();
  streams[0].onopen();
  await streams[0].onerror();
  await flush();
  assert.equal(streams.length, 1, "the next try waits for its backoff");

  listeners.online();
  await flush();
  assert.equal(streams.length, 2, "the network came back: no wait");
  assert.deepEqual(cleared, [7]);
  assert.deepEqual(calls, ["links_wake"]);

  streams[1].onopen();
  listeners.focus();
  listeners.visibilitychange();
  await flush();
  assert.equal(streams.length, 2, "a live stream is left alone");
  assert.deepEqual(calls, ["links_wake"], "wakes close together are one");
});
