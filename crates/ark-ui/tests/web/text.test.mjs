// Words another computer or the team gave: one line, capped (ADR 0147).

import assert from "node:assert/strict";
import { test } from "node:test";
import { cap } from "../../web/js/text.js";

test("control and direction characters become spaces and long text is cut with an ellipsis", () => {
  assert.equal(cap("a\nb‮c", 10), "a b c");
  assert.equal(cap("x".repeat(100), 10), `${"x".repeat(9)}…`);
  assert.equal(cap(undefined, 5), "");
  assert.equal(cap("short", 5), "short");
  assert.equal([...cap("😀".repeat(50), 4)].length, 4, "counts letters, not code units");
});
