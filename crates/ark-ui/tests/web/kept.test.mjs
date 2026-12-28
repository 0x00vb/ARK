// The sidebar's own rows: what a plugin took to its page, and what the person hid themselves.

import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";

const kept_ = new Map();
globalThis.localStorage = { getItem: (key) => kept_.get(key) ?? null, setItem: (key, value) => kept_.set(key, value) };
const { Kept } = await import("../../web/js/kept.js");
const row = (id) => ({ kind: "section", id });
let there;
const make = () => new Kept({ runtime: () => "r", standing: () => there, failed: () => {} });
beforeEach(() => { kept_.clear(); there = [row("a"), row("b"), row("c")]; });
const ids = (rows) => rows.map((r) => r.id);

test("a list hidden before it is read stays hidden, and the others keep their place", () => {
  const kept = make();
  kept.move(row("c"), row("a"));
  assert.ok(kept.show(row("new"), false, "p/desk"));
  there.push(row("new"));
  assert.equal(kept.shown(row("new")), false);
  assert.deepEqual(ids(kept.order()), ["c", "a", "b", "new"]);
});

test("a plugin gives back only what it took", () => {
  const kept = make();
  kept.show(row("a"), false);
  kept.show(row("b"), false, "p/desk");
  kept.show(row("c"), false, "p/other");
  assert.deepEqual(ids(kept.takenBy("p/desk")), ["b"]);
  // The person shows it and hides it again: now it is theirs.
  kept.show(row("b"), true);
  kept.show(row("b"), false);
  assert.deepEqual(kept.takenBy("p/desk"), []);
});
