// The sections of every computer of the person, each asked where it lives.
import assert from "node:assert/strict";
import { test } from "node:test";

const kept = {};
globalThis.localStorage = { getItem: (k) => kept[k] ?? null, setItem: (k, v) => { kept[k] = v; }, removeItem: (k) => { delete kept[k]; } };
const { SectionStore } = await import("../../web/js/section-store.js");

const section = (id, title) => ({ section: { id, title, fields: [], rev: 0 }, rows: 1 });
const far = { project: "p", place: "studio", session: "s", location: { runtime: "far", project: "p-far", session: "s" } };

function made({ agents = [far], answer } = {}) {
  const asked = [];
  const store = new SectionStore({
    runtime: () => "here", hidden: () => [], loadAgents: async () => agents,
    call: async (method, params) => {
      if (method === "projects") return [{ id: "p" }];
      asked.push(params);
      return answer ? answer(params) : { sections: [params.place ? section("b", "Far") : section("a", "Here")], offers: [] };
    },
  });
  return { store, asked };
}

test("a section on another computer is read, written and given files there", async () => {
  const { store, asked } = made();
  await store.refresh();
  const b = store.find("b");
  assert.equal(store.find("a").place, "");
  assert.deepEqual([b.place, b.location], ["studio", far.location]);
  await store.write(b, [], "k");
  assert.deepEqual(asked.at(-1), { project: "p", place: "studio", op: "write", input: { key: "k", ops: [] } });
  await store.write(store.find("a"), [], "k");
  assert.equal("place" in asked.at(-1), false);
});

test("a computer that does not answer keeps what it last said, as old", async () => {
  let up = true;
  const { store } = made({ answer: ({ place }) => { if (place && !up) throw new Error("away"); return { sections: [place ? section("b", "Far") : section("a", "Here")], offers: [] }; } });
  await store.refresh();
  assert.equal(store.find("b").away, false);
  up = false;
  await store.refresh();
  assert.deepEqual([store.find("a").away, store.find("b").away], [false, true]);
  up = true;
  await store.refresh();
  assert.equal(store.find("b").away, false);
});

test("a project reached by two names lists its sections once", async () => {
  const { store } = made({ agents: [far, { ...far, project: "q" }], answer: () => ({ sections: [section("a", "One")], offers: [] }) });
  await store.refresh();
  assert.equal(store.list().length, 1);
});

test("a change on another computer reads that computer again, and only it", async () => {
  const { store, asked } = made();
  await store.refresh();
  asked.length = 0;
  store.heard({ ref: {}, event: { type: "sections", project: "p-far" } });
  await new Promise((done) => setTimeout(done, 120));
  assert.deepEqual(asked.map((a) => a.place), ["studio"]);
});
