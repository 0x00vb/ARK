import assert from "node:assert/strict";
import { beforeEach, mock, test } from "node:test";
import { terminalKeys } from "../../web/js/term-write.js";

// No test waits for, or leaves behind, the time limit of a write.
beforeEach(() => { mock.timers.reset(); mock.timers.enable({ apis: ["setTimeout"] }); });

/// A far terminal: each write is answered when the test says.
function far() {
  const sent = [];
  const send = (write) => new Promise((answer, fail) => sent.push({ write, answer, fail }));
  return { sent, send };
}
const settle = () => new Promise((resolve) => setImmediate(resolve));

test("once the far side orders writes, keys do not wait for each other's answers", async () => {
  const { sent, send } = far();
  const keys = terminalKeys(send, assert.fail);
  keys.write("a");
  keys.write("b");
  assert.equal(sent.length, 1, "until it says it orders, one at a time");
  sent[0].answer({ ordered: true });
  await settle();
  for (const key of "cdefghijklmnop") keys.write(key);
  assert.equal(sent.length, 1 + 8, "eight on their way at most");
  assert.deepEqual(sent.map((s) => s.write.sequence), [1, 2, 3, 4, 5, 6, 7, 8, 9]);
  assert.equal(new Set(sent.map((s) => s.write.stream)).size, 1);
  for (let i = 1; i < sent.length; i += 1) sent[i].answer({ ordered: true });
  await settle();
  assert.equal(sent.map((s) => s.write.data).join(""), "abcdefghijklmnop", "in order, each once");
});

test("an older runtime gets one write at a time", async () => {
  const { sent, send } = far();
  const keys = terminalKeys(send, assert.fail);
  keys.write("a");
  keys.write("b");
  keys.write("c");
  sent[0].answer(null);
  await settle();
  assert.deepEqual(sent.map((s) => s.write.data), ["a", "bc"]);
});

test("a write that fails drops what waited and starts a new run", async () => {
  const { sent, send } = far();
  const failures = [];
  const keys = terminalKeys(send, (error) => failures.push(error.message));
  keys.write("a");
  sent[0].answer({ ordered: true });
  await settle();
  keys.write("b");
  keys.write("c");
  sent[1].fail(new Error("gone"));
  sent[2].fail(new Error("gone"));
  await settle();
  assert.deepEqual(failures, ["gone"], "said once");
  keys.write("d");
  assert.equal(sent.length, 4);
  assert.equal(sent[3].write.sequence, 1);
  assert.notEqual(sent[3].write.stream, sent[0].write.stream);
});

test("a write nobody answers fails, and the keys after it are not kept", async () => {
  const { sent, send } = far();
  const errors = [];
  const keys = terminalKeys(send, (error) => errors.push(error.message));
  keys.write("a");
  keys.write("rm b");
  mock.timers.tick(20001);
  await settle();
  assert.deepEqual(errors, ["The Terminal is not answering"]);
  assert.equal(sent.length, 1, "what waited is dropped");
  keys.write("c");
  assert.equal(sent.at(-1).write.data, "c");
  assert.equal(sent.at(-1).write.sequence, 1);
});
