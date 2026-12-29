import assert from "node:assert/strict";
import { test } from "node:test";

const { destination, goToChat, latestRun, liveChat } = await import("../../web/js/destination.js");

const runs = { a: { owner: "Writer", thread: "c-old", state: "done" }, b: { owner: "Writer", thread: "c-now", state: "running" }, c: { owner: "Writer", state: "failed" } };
const task = (id) => runs[id];

test("the run that goes on speaks for a task, else its last one", () => {
  assert.equal(latestRun({ tasks: ["b", "a"] }, task), runs.b);
  assert.equal(latestRun({ tasks: ["a", "c"] }, task), runs.c);
  assert.equal(latestRun({ tasks: ["gone"] }, task), null);
});

test("a click on work leads to the chat it is in, and to its details when it has none", () => {
  const work = { owner: "Writer", conversation: "work-1", tasks: ["a", "b"] };
  assert.deepEqual(destination(work, latestRun(work, task)), { to: "agent", agent: "Writer", conversation: "c-now", fallback: "work-1" });
  assert.deepEqual(destination(work, runs.c), { to: "agent", agent: "Writer", fallback: "work-1" }, "a run in the default chat names none");
  assert.deepEqual(destination({ owner: "user", conversation: "work-2" }), { to: "session", session: "work-2" });
  assert.deepEqual(destination({ owner: "Writer" }), { to: "details" });
  assert.deepEqual(destination({}), { to: "details" });
});

test("going to a destination opens that chat and nothing else", () => {
  const calls = [];
  const ark = { openAgentChat: (...args) => calls.push(["agent", ...args]), openSession: (id) => calls.push(["session", id]) };
  assert.equal(goToChat(ark, { to: "details" }), false);
  assert.equal(goToChat(ark, { to: "agent", agent: "Writer", conversation: "c" }, { project: "p" }), true);
  assert.equal(goToChat(ark, { to: "session", session: "s" }), true);
  assert.deepEqual(calls, [["agent", "Writer", { project: "p", conversation: "c" }], ["session", "s"]]);
});

test("a working agent's row opens the chat that works", () => {
  const agent = { live: [{ id: "q", asking: true }, { id: "w", asking: false }] };
  assert.equal(liveChat(agent), "w");
  assert.equal(liveChat(agent, true), "q");
  assert.equal(liveChat({ live: [{ id: "d", default: true }] }), undefined);
});
