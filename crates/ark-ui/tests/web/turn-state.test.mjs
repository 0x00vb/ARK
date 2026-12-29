import assert from "node:assert/strict";
import test from "node:test";
import { isAnswered } from "../../web/js/turn-state.js";

test("an ended turn is answered when it gave one and nothing cut it", () => {
  assert.equal(isAnswered({ ok: true }), true);
  assert.equal(isAnswered({ ok: false, answer: "Done." }), true, "a stored turn that keeps only its answer");
  assert.equal(isAnswered({}), false);
  for (const cut of ["cancelled", "error", "unfinished"]) assert.equal(isAnswered({ ok: true, answer: "Half", [cut]: true }), false, cut);
});
