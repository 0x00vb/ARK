// The window and `client/v1` changes each decide which files of a turn are opened and which are
// read as changes. Both answer the same cases (client.rs reads this file too).

import assert from "node:assert/strict";
import { test } from "node:test";
import { readFile } from "node:fs/promises";
import { setFileKinds } from "../../web/js/file.js";
import { deliverable } from "../../web/js/turn-changes.js";

test("a file to open is told as client/v1 tells it", async () => {
  const { kinds, cases } = JSON.parse(await readFile(new URL("./deliverable.json", import.meta.url), "utf8"));
  // What the host tells the window at startup; client.rs holds it to the host's own table.
  setFileKinds(kinds);
  for (const [path, isNew, want] of cases) assert.equal(deliverable(path, isNew), want, `${path} new=${isNew}`);
});
