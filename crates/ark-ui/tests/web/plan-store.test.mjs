// The tasks and notes a window shows: a change shows at once, and a refusal never undoes a later one.
import assert from "node:assert/strict";
import { test } from "node:test";

globalThis.localStorage = { getItem: () => null, setItem() {}, removeItem() {} };
const { PlanStore } = await import("../../web/js/plan-store.js");

/// A store over one project; `server(op, input)` answers the calls.
async function open(server) {
  const said = [];
  const store = new PlanStore({
    call: async (method, params) => method === "projects" ? [{ id: "p", name: "P", current: true }] : server(params.op, params.input),
    runtime: () => "r", loadAgents: async () => [], hidden: () => [], picked: () => null, scopeFilter: () => () => true, toast: (words) => said.push(words),
  });
  await store.refresh();
  return { store, said, title: () => store.items()[0].title };
}
const task = (title) => ({ id: "w", title, state: "todo", board: "b", owner: "user" });

test("a refusal that comes after a later change keeps the later one", async () => {
  let refuse, saved = task("A");
  const { store, title } = await open((op, input) => {
    if (op === "list") return { boards: [], items: [{ ...saved }] };
    if (input.change.title === "B") return new Promise((_, no) => { refuse = () => no(new Error("no")); });
    saved = { ...saved, ...input.change };
    return { ...saved };
  });
  const first = store.change(store.items()[0], { title: "B" });
  assert.equal(title(), "B");
  await store.change(store.items()[0], { title: "C" });
  refuse();
  assert.equal(await first, false);
  assert.equal(title(), "C");
});

test("a refused change goes back and is read again", async () => {
  let reads = 0;
  const { store, said, title } = await open((op) => {
    if (op === "list") { reads++; return { boards: [], items: [task("A")] }; }
    throw new Error("macbook did not answer in time");
  });
  assert.equal(await store.change(store.items()[0], { title: "B" }), false);
  assert.equal(title(), "A");
  assert.deepEqual(said, ["Not saved. Try again."]);
  assert.equal(reads, 2);
});

test("a task that ended on an older runtime, with no view, does not make its item wait for you", async () => {
  const ended = { state: "done", question: { id: "q", title: "Which?" } };
  const { store } = await open(() => ({ boards: [], items: [{ ...task("A"), tasks: ["t"] }], tasks: { t: ended } }));
  assert.equal(store.items()[0].status, "todo");
  const open2 = await open(() => ({ boards: [], items: [{ ...task("A"), tasks: ["t"] }], tasks: { t: { ...ended, state: "running" } } }));
  assert.equal(open2.store.items()[0].status, "ask");
});
