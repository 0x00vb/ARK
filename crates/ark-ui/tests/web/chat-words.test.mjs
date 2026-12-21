// Live-use findings (product audit 2026-11-29): what the chat says in plain node, no browser.
import assert from "node:assert/strict";
import { test } from "node:test";
import { markdown } from "../../web/js/md.js";
import { registry } from "../../web/js/ext.js";
import { greetingFor, personName } from "../../web/js/greeting.js";

test("a numbered list with blank lines between items stays one list (L4)", () => {
  assert.equal(markdown("1. One\n\n2. Two\n\n3. Three"), "<ol><li>One</li><li>Two</li><li>Three</li></ol>");
  assert.equal(markdown("Steps:\n\n1. One\n\n2. Two\n\nDone."), "<p>Steps:</p><ol><li>One</li><li>Two</li></ol><p>Done.</p>");
});

test("a numbered list keeps its first number (L4)", () => {
  assert.equal(markdown("3. Three\n4. Four"), '<ol start="3"><li>Three</li><li>Four</li></ol>');
});

test("a paragraph or another kind of list still ends a list (L4)", () => {
  assert.equal(markdown("- a\n\nText\n\n- b"), "<ul><li>a</li></ul><p>Text</p><ul><li>b</li></ul>");
  assert.equal(markdown("1. a\n\n- b"), "<ol><li>a</li></ol><ul><li>b</li></ul>");
});

test("the greeting never uses an email as a name and every chat gets the same line (L5)", () => {
  registry.profile = () => ({ name: "someone@example.com" });
  assert.equal(personName(), "");
  assert.doesNotMatch(greetingFor("a"), /@/);
  assert.equal(greetingFor("a"), greetingFor("b"));
  registry.profile = () => ({ name: "Ana García" });
  assert.equal(greetingFor("a"), "Hi Ana. What are we working on today?");
  assert.equal(greetingFor("a"), greetingFor("b"));
  registry.profile = null;
  assert.equal(greetingFor("c"), "Hi. What are we working on today?");
});

test("Settings › Permissions says it has none, in one line with no explainer or runtime words (L1)", async () => {
  const { NO_GRANTS } = await import("../../web/js/grants.js");
  assert.doesNotMatch(NO_GRANTS, /ask before they change anything/i);
  assert.equal(NO_GRANTS, "No saved permissions.");
  assert.doesNotMatch(NO_GRANTS, /\b(tool|session|mode|auto|process|runtime|harness)\b/i);
});
