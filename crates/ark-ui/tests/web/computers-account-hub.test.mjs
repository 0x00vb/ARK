// Settings › Computers is offered only while the signed-in account does not list the computers
// and the team itself (ADR 0147). A Mac whose account has no team still shows its own list.

import assert from "node:assert/strict";
import { test } from "node:test";

globalThis.document ??= { createElement: () => ({}), createElementNS: () => ({}), createTextNode: () => ({}) };

const { registerComputers } = await import("../../web/js/computers.js");

const offered = async (answer) => {
  const registered = [];
  await registerComputers({ call: async () => answer, setting: (s) => registered.push(s.id) });
  return registered;
};

test("a Mac without a team lists its own computers", async () => {
  assert.deepEqual(await offered({ can_add: true, account_hub: false, computers: [] }), ["computers"]);
});

test("a Mac whose account lists them does not list them a second time", async () => {
  assert.deepEqual(await offered({ can_add: true, account_hub: true, computers: [] }), []);
});

test("an app that cannot add computers offers nothing", async () => {
  assert.deepEqual(await offered({ can_add: false, account_hub: false, computers: [] }), []);
});
