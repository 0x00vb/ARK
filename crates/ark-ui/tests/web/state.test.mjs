// What a row means, read from the runtime's `view` or, for an older runtime, from its `state`.
import assert from "node:assert/strict";
import { test } from "node:test";

const { asking, openTask, running, viewOf } = await import("../../web/js/state.js");

const view = (extra) => ({ word: "x", tone: "normal", needs_you: false, ended: false, working: false, ...extra });
const ask = { id: "q", title: "Which?" };

test("the view the runtime sent wins over the state name", () => {
  assert.deepEqual(viewOf({ state: "done", view: view({ working: true }) }), view({ working: true }));
});

test("a row from an older runtime has no view and is read from its state", () => {
  for (const state of ["done", "failed", "cancelled"]) assert.equal(viewOf({ state }).ended, true, state);
  for (const state of ["pending", "queued", "running", "waiting", "suspended"]) assert.equal(viewOf({ state }).ended, false, state);
  assert.equal(viewOf({ state: "running" }).working, true);
  assert.equal(viewOf({ state: "waiting" }).working, false);
  assert.equal(viewOf({ state: "asking" }).needs_you, true);
  assert.deepEqual(viewOf(undefined), { ended: false, working: false, needs_you: false });
});

test("an item's tasks, with and without a view", () => {
  const tasks = {
    old: { state: "done", question: ask },
    next: { state: "running", question: ask },
    fresh: { state: "done", view: view({ ended: true }), question: ask },
    live: { state: "running", view: view({ working: true }), question: ask },
  };
  const task = (id) => tasks[id];
  assert.equal(asking({ tasks: ["old"] }, task), false, "an ended task asks nothing");
  assert.equal(asking({ tasks: ["next"] }, task), true);
  assert.equal(asking({ tasks: ["fresh"] }, task), false);
  assert.equal(asking({ tasks: ["live"] }, task), true);
  assert.equal(running({ tasks: ["old"] }, task), false);
  assert.equal(running({ tasks: ["old", "next"] }, task), true);
  assert.equal(running({ tasks: ["fresh", "live"] }, task), true);
  assert.equal(openTask({ tasks: ["next", "old"] }, task)[0], "next");
  assert.equal(openTask({ tasks: ["old", "fresh"] }, task), undefined);
});
