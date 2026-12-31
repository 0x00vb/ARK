// Words another computer or the team gave: one line, capped (ADR 0147).

import assert from "node:assert/strict";
import { test } from "node:test";
import { markdown } from "../../web/js/md.js";
import { cap } from "../../web/js/text.js";

test("control and direction characters become spaces and long text is cut with an ellipsis", () => {
  assert.equal(cap("a\nb‮c", 10), "a b c");
  assert.equal(cap("x".repeat(100), 10), `${"x".repeat(9)}…`);
  assert.equal(cap(undefined, 5), "");
  assert.equal(cap("short", 5), "short");
  assert.equal([...cap("😀".repeat(50), 4)].length, 4, "counts letters, not code units");
});

test("a list inside an item is drawn inside it, and the outer list goes on after it", () => {
  assert.equal(markdown("- a\n- b:\n  - c\n    1. d\n- e"),
    "<ul><li>a</li><li>b:<ul><li>c<ol><li>d</li></ol></li></ul></li><li>e</li></ul>");
  assert.equal(markdown("1. a\n\n   - x\n\n2. b"), "<ol><li>a<ul><li>x</li></ul></li><li>b</li></ol>");
  assert.equal(markdown("- a\n1. b"), "<ul><li>a</li></ul><ol><li>b</li></ol>", "side by side stay apart");
});
