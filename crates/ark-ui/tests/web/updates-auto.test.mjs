import assert from "node:assert/strict";
import { test } from "node:test";

const calls = [];
globalThis.location = { protocol: "tauri:", hostname: "tauri.localhost", href: "tauri://localhost/" };
globalThis.window = {
  __TAURI__: {
    core: {
      invoke: async (name, args) => (calls.push([name, args]), name === "ark_update_auto" ? true : null),
      Channel: class {},
    },
  },
};
globalThis.document = { addEventListener() {} };

const { connect, reportInput } = await import("../../web/js/transport.js");
const { registerUpdates } = await import("../../web/js/settings.js");

test("a hold is given back once, by the function it returns", () => {
  calls.length = 0;
  const release = connect().updates.hold();
  release();
  release();
  assert.deepEqual(calls, [["ark_update_hold", { on: true }], ["ark_update_hold", { on: false }]]);
});

test("input is reported at most once every 30 seconds", () => {
  const heard = {};
  const target = { addEventListener: (kind, run) => (heard[kind] = run) };
  const sent = [];
  let time = 100000;
  reportInput({ input: async () => sent.push(time) }, target, () => time);
  assert.deepEqual(Object.keys(heard).sort(), ["keydown", "pointerdown", "wheel"]);
  heard.keydown();
  heard.wheel();
  time += 29000;
  heard.pointerdown();
  assert.equal(sent.length, 1);
  time += 1000;
  heard.keydown();
  assert.equal(sent.length, 2);
});

test("the switch is offered only where the app can restart itself", async () => {
  const sections = [];
  const ark = (updates) => ({ updates, setting: (section) => sections.push(section) });
  await registerUpdates(ark(undefined));
  await registerUpdates(ark({ auto: async () => null }));
  assert.equal(sections.length, 0, "a browser, development and Windows show nothing");
  await registerUpdates(ark({ auto: async () => false }));
  assert.equal(sections.length, 1);
  assert.equal(sections[0].page, "general");
  assert.equal(sections[0].builtin, true);
});
