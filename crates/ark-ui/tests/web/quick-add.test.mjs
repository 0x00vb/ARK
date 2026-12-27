// One line as a task: only words that are clearly a day, a time or an agent are taken.
import assert from "node:assert/strict";
import { test } from "node:test";
import { quickAdd } from "../../web/js/quick-add.js";
import { dayFrom, dueWords, isLate, readDue, writeDue } from "../../web/js/due.js";

const now = new Date(2026, 11, 23, 14, 0); // a Wednesday
const nova = { name: "nova", title: "Nova" }, scout = { name: "price-scout", title: "Price Scout" };
const read = (text) => { const { title, agent, day, at } = quickAdd(text, [nova, scout], now); return [title, agent?.name ?? null, day, at]; };

test("a day, a time and an agent are taken from anywhere in the line", () => {
  assert.deepEqual(read("Call the bank tomorrow 15:00 @nova"), ["Call the bank", "nova", "2026-12-24", "15:00"]);
  assert.deepEqual(read("review the site tomorrow at 9").slice(0, 1), ["review the site"]);
  assert.equal(read("review the site tomorrow at 9")[3], "09:00");
  assert.equal(read("call the bank at 3 friday")[3], "15:00");
  assert.deepEqual(read("look at 9 houses"), ["look at 9 houses", null, null, null]);
  assert.deepEqual(read("@price check rates on friday at 9am"), ["check rates", "price-scout", "2026-12-25", "09:00"]);
  assert.deepEqual(read("wednesday review"), ["review", null, "2026-12-30", null]);
});

test("a time alone is today, or tomorrow when it has passed", () => {
  assert.deepEqual(read("Stand up 16:30").slice(2), ["2026-12-23", "16:30"]);
  assert.deepEqual(read("Stand up 9:30").slice(2), ["2026-12-24", "09:30"]);
  assert.deepEqual(read("Lunch 12pm").slice(2), ["2026-12-24", "12:00"]);
});

test("everything else stays as typed", () => {
  assert.deepEqual(read("Buy 12 monitors for @ada"), ["Buy 12 monitors for @ada", null, null, null]);
  assert.deepEqual(read("Read The Sunday Times"), ["Read The Times", null, "2026-12-27", null]);
  assert.deepEqual(read("Fix 25:99 bug"), ["Fix 25:99 bug", null, null, null]);
});

test("a due date reads back as written; a day is late the day after, a time once it passes", () => {
  assert.equal(readDue(writeDue("2026-12-28", null)).at, null);
  const { day, at } = readDue(writeDue("2026-12-28", "15:00"));
  assert.deepEqual([day, at], ["2026-12-28", "15:00"]);
  assert.equal(isLate(dayFrom(0)), false);
  assert.equal(isLate(dayFrom(-1)), true);
  assert.match(dueWords(dayFrom(1)), /^Tomorrow$/);
});
