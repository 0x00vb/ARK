// The sidebar's own rows: what stands there, and what the person showed or hid themselves.

import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";

const kept_ = new Map();
globalThis.localStorage = { getItem: (key) => kept_.get(key) ?? null, setItem: (key, value) => kept_.set(key, value) };
const { Kept, keptItems } = await import("../../web/js/kept.js");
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

test("a list a plugin works with is there only once the person shows it", () => {
  const kept = make();
  there = [row("a"), row("c")];
  assert.equal(kept.shown(row("b")), false);
  assert.equal(kept.item(row("b")).label, "Show in sidebar");
  assert.ok(kept.move(row("c"), row("a")));
  assert.equal(kept.shown(row("b")), false, "arranging the others stores nothing about it");
  kept.show(row("b"), true);
  assert.equal(kept.shown(row("b")), true);
});

test("what installing once hid is no choice of the person's", () => {
  localStorage.setItem("ark-rows:r", JSON.stringify([{ kind: "section", id: "a", out: true, by: "p/desk" }]));
  assert.equal(make().shown(row("a")), true);
});

test("an app's view is in the rail once it is added, and leaves it by the same menu", () => {
  const kept = make(), studio = { kind: "view", id: "studio" };
  const items = () => keptItems(kept, { sections: () => [], plugin: () => null, note: () => null, view: (id) => ({ studio: { title: "Studio", icon: "pencil" } })[id], open: { view: () => {} } });
  assert.deepEqual([kept.shown(studio), items()], [false, []]);
  kept.show(studio, true);
  const [item] = items();
  assert.deepEqual([item.label, item.icon, item.view, item.rail], ["Studio", "pencil", "studio", true]);
  item.menu().find((entry) => entry?.label === "Hide from sidebar").run();
  assert.deepEqual([kept.shown(studio), items()], [false, []]);
  kept.show({ kind: "view", id: "gone" }, true);
  assert.deepEqual(items(), [], "a view that is not there now is not drawn");
});
