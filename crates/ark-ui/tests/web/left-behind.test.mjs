import assert from "node:assert/strict";
import test from "node:test";
import { leftBehind } from "../../web/js/places.js";

test("a send names the key files that stayed: the first 3, then how many more", () => {
  assert.equal(leftBehind("vps", "Mac", { keys_stayed: [], refused: [] }), "");
  assert.equal(leftBehind("vps", "Mac", {}), "");
  assert.equal(leftBehind("vps", "Mac", { keys_stayed: [".env", "deploy/.env.local"] }),
    "Files with keys stayed on Mac: .env, deploy/.env.local");
  assert.equal(leftBehind("vps", "Mac", { keys_stayed: ["a.pem", "b.pem", "c.pem", "d.pem", "e.pem"], refused: [["x", "why"]] }),
    "Files with keys stayed on Mac: a.pem, b.pem, c.pem and 2 more. Not copied to vps: x (why)");
});
