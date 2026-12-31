// Draws what a plugin's code describes, with ARK's own components (ADR 0174). The description is
// not trusted: it is read into a closed set first, and what does not fit is refused whole.

import { calendarView } from "./calendar.js";
import { shiftDate } from "./calendar-data.js";
import { figure } from "./chart.js";
import { bindContextMenu } from "./context-menu.js";
import { h, icon } from "./dom.js";
import { lazyFile, queued, watch } from "./lazy-file.js";
import { fileSquares } from "./section-files.js";
import { inputs } from "./section-inputs.js";
import { MOST, drawnAt, mergedFiles, parse, show, showWhole, tooMany } from "./section-values.js";

/// How long after a key the code hears of it.
const TYPING = 120;
/// The most a pressed button waits for the code to draw.
const BUSY = 5000;
/// How long after the last move of a file its order is saved.
const SETTLED = 600;
/// How long until what a computer did not answer is asked again, and until a move the code never
/// showed is forgotten.
const AGAIN = 3000, FORGET = 10000;
const NODES = 2000, DEEP = 6, LONG = 4000, SHORT = 80;
/// What can be on paper: nothing to press or fill in.
const PAPER = ["column", "row", "text", "list", "total"];
// The least each `--w-*` of app.css takes, and the widths under which a list folds there.
const LEAST = { text: 96, number: 56, money: 88, date: 80, file: 44 };
const ROOMS = [432, 560, 920];
const TONES = ["neutral", "good", "waiting", "bad"];
/// A tone said, for one who does not see it.
const TONE_WORDS = { good: "Good", waiting: "Waiting", bad: "Bad" };
const CHARTS = { columns: ["column", 60], bars: ["bar", 60], line: ["line", 400] };
const AS = { title: "h2", plain: "p", quiet: "p" };

/// The code described something that is not a screen.
export class Unreadable extends Error {}

const no = (why) => { throw new Unreadable(why); };
const text = (value, most = SHORT) => (typeof value === "string" && value.length <= most ? value : no("a text"));
const flag = (value) => !!value;
const listOf = (value, most) => (Array.isArray(value) && value.length <= most ? value : no("a list"));

const VALUES = {
  text: (v) => text(v, LONG),
  number: (v) => (typeof v === "string" && /^-?\d{1,14}(\.\d{1,4})?$/.test(v) ? v : no("a number")),
  money: (v) => (Number.isSafeInteger(v) ? v : no("an amount")),
  date: (v) => (typeof v === "string" && /^\d{4}-\d\d-\d\d$/.test(v) && !Number.isNaN(Date.parse(v)) ? v : no("a date")),
  // Whose files: ARK reads them, and the code never has them.
  file: (v) => ({ row: text(v?.row), field: text(v?.field) }),
};
/// One value the person could type or ARK could add up.
const typedKind = (field) => (field.kind === "file" ? no("a kind") : field);

/// What is common to a field, a column and a total: what kind of value it holds.
function kindOf(from) {
  const kind = Object.hasOwn(VALUES, from.kind ?? "text") ? from.kind ?? "text" : no("a kind");
  const currency = kind !== "money" ? undefined : /^[A-Z]{3}$/.test(from.currency) ? from.currency : no("a currency");
  return { id: "value", kind, currency, label: text(from.label ?? "") };
}

/// The kind is known here, so a value may come without it: `"Ana"` for `{ text: "Ana" }`.
const valueOf = ({ kind }, value) => {
  const bare = value && typeof value === "object" ? value[kind] : value;
  if (value == null || bare === "") return null;
  return { [kind]: VALUES[kind](kind === "number" && typeof bare === "number" ? String(+bare.toFixed(4)) : bare) };
};

/// What pressing a button comes to, beside its words.
const amountOf = (from) => { const field = kindOf({ kind: "money", currency: from.currency }); return { field, value: valueOf(field, from.money) }; };

/// The one other look a list or a choice has: large buttons.
const lookOf = (n) => (n.as == null ? null : n.as === "tiles" ? "tiles" : no("a look"));

/// The two other looks of a button: the way back, and one that is not the thing to do now.
const BUTTONS = ["back", "quiet"];

const NODE = {
  column: (n, read) => ({ of: listOf(n.of, NODES).map(read), foot: flag(n.foot), brief: text(n.brief ?? "") }),
  row: (n, read) => ({ of: listOf(n.of, 4).map(read) }),
  text: (n) => ({ text: text(n.text, LONG), as: Object.hasOwn(AS, n.as ?? "plain") ? n.as ?? "plain" : no("a look") }),
  button: (n, _, paper) => ({ text: text(n.text), as: n.as == null ? null : BUTTONS.includes(n.as) ? n.as : no("a look"), amount: n.amount == null ? null : amountOf(n.amount), main: flag(n.main), off: flag(n.off), open: n.open == null ? null : text(n.open), new: flag(n.new), print: n.print == null ? null : { name: text(n.print.name), body: paper(n.print.body) } }),
  field: (n) => { const field = typedKind(kindOf(n)); return { field, value: valueOf(field, n.value), wrong: text(n.wrong ?? "", 200), focus: flag(n.focus), empties: flag(n.empties), inside: flag(n.inside) }; },
  choice: (n) => ({ field: { id: "value", kind: "choice", label: text(n.label), options: listOf(n.options, 50).map((o) => ({ id: text(o.id), label: text(o.label), tone: TONES.includes(o.tone) ? o.tone : null })) }, value: n.value == null ? "" : text(typeof n.value === "object" ? n.value.choice : n.value), as: lookOf(n) }),
  total: (n) => { const field = typedKind(kindOf(n)); return { field, value: valueOf(field, n.value), quiet: flag(n.quiet) }; },
  chart: (n) => {
    const field = kindOf({ ...n, kind: n.kind ?? "number" });
    if (field.kind !== "number" && field.kind !== "money") no("an amount");
    const as = Object.hasOwn(CHARTS, n.as ?? "columns") ? n.as ?? "columns" : no("a look"), most = CHARTS[as][1];
    const points = listOf(n.points, most).map((p) => ({ id: text(p.id), label: text(p.label) }));
    if (new Set(points.map((p) => p.id)).size < points.length) no("each point once");
    const series = listOf(n.series, 4).map((s) => { const values = listOf(s.values, most).map((v) => valueOf(field, v)); return { label: text(s.label ?? ""), values: values.length === points.length ? values : no("a value for each point") }; });
    return { field, as, points, series: series.length ? series : no("a series"), press: flag(n.press) };
  },
  files: (n) => ({ label: text(n.label), row: text(n.row), name: text(n.field), edit: flag(n.edit) }),
  calendar: (n) => {
    const seen = new Set();
    const items = listOf(n.items, 500).flatMap((item) => {
      const id = text(item.id), date = valueOf({ kind: "date" }, item.date)?.date;
      if (seen.has(id)) no("each item once");
      seen.add(id);
      // A row with no day is not in a month.
      return date ? [{ id, date, title: text(item.title ?? "", LONG).slice(0, 240) || "Untitled", tone: TONES.includes(item.tone) ? item.tone : "neutral" }] : [];
    });
    return { label: text(n.label), press: flag(n.press), move: flag(n.move), items };
  },
  list: (n) => {
    const columns = listOf(n.columns, 8).map((c) => { const kind = kindOf(c), file = kind.kind === "file"; return { ...kind, id: text(c.key), edit: !file && flag(c.edit), step: !file && flag(c.step) }; });
    const seen = new Set();
    const rows = listOf(n.rows, 500).map((r) => {
      const id = text(r.id);
      if (seen.has(id)) no("each row once");
      seen.add(id);
      return { id, wrong: text(r.wrong ?? "", 200), values: Object.fromEntries(columns.map((c) => [c.id, valueOf(c, r.values?.[c.id])])) };
    });
    return { label: text(n.label ?? ""), columns, rows, press: flag(n.press), remove: flag(n.remove), empty: text(n.empty ?? "", 200), as: lookOf(n) };
  },
};

/// The description as a tree of only what is known.
export function read(screen) {
  let count = 0, rows = 0;
  const all = (body, kinds, keys = new Set()) => listOf(body, NODES).map(one(0, kinds, keys));
  const paper = (body) => all(body, PAPER);
  const one = (deep, kinds, keys) => (node) => {
    if (++count > NODES || deep > DEEP) no("a smaller screen");
    if (!node || typeof node !== "object" || !kinds.includes(node.is)) no("a component");
    const key = text(node.key);
    if (keys.has(key)) no("each key once");
    keys.add(key);
    if (Array.isArray(node.rows)) rows += node.rows.length;
    if (Array.isArray(node.items)) rows += node.items.length;
    if (Array.isArray(node.points) && Array.isArray(node.series)) rows += Math.max(1, node.points.length * node.series.length);
    if (rows > NODES) no("fewer rows");
    try {
      return { is: node.is, key, side: flag(node.side), ...NODE[node.is](node, one(deep + 1, kinds, keys), paper) };
    } catch (error) {
      if (error instanceof Unreadable && !error.part) { error.part = key; error.message += ` in the ${node.is} with the key "${key}"`; }
      throw error;
    }
  };
  const body = all(screen?.body, Object.keys(NODE));
  return body;
}

/// Puts `wanted` in `el`, moving only what is out of its place: what is moved loses the focus.
function place(el, wanted) {
  for (const child of [...el.children]) if (!wanted.includes(child)) child.remove();
  wanted.forEach((child, i) => { if (el.children[i] !== child) el.insertBefore(child, el.children[i] || null); });
}

/// A control over one value. `sent(value, how)` when the person is done with it: `enter`, or
/// `change` when they leave it. `typing(value)` while they type, once it can be read.
function control(field, by, sent, typing = null) {
  let words = "", held = "", dirty = false, soon = 0;
  const wrong = h("p.sched-why", { role: "alert" });
  const say = (said) => { wrong.textContent = said; element.toggleAttribute("data-wrong", !!said); };
  const { control: element, put } = inputs[field.kind](field, {
    typed: () => words, by, wrong: (said) => say(said),
    set: (now) => { words = now; dirty = words !== held; say(""); if (field.kind === "choice" || field.kind === "date") done("change"); else if (typing && dirty) { clearTimeout(soon); soon = setTimeout(() => { const got = parse(field, words, by); if (!got.wrong) typing(got.value); }, TYPING); } },
  });
  const done = (how) => {
    clearTimeout(soon);
    const got = field.kind === "choice" ? { value: words ? { choice: words } : null } : parse(field, words, by);
    if (got.wrong) return say(got.wrong);
    if (!dirty && how === "change") return;
    held = words; dirty = false;
    sent(got.value, how);
  };
  element.addEventListener("focusout", () => { if (dirty) done("change"); });
  element.addEventListener("keydown", (e) => {
    if (e.isComposing) return;
    if (e.key === "Enter" && !e.target.closest("button, select")) { e.preventDefault(); done("enter"); }
    if (e.key === "Escape" && dirty) { e.preventDefault(); e.stopPropagation(); clearTimeout(soon); words = held; dirty = false; say(""); put(); const back = parse(field, words, by); if (!back.wrong) typing?.(back.value); }
  });
  return {
    element, wrong,
    input: () => element.matches("input, textarea, select") ? element : element.querySelector("input, textarea, select, button"),
    /// What the code says it holds. What is being typed stays.
    take: (value, said = "") => {
      if (!dirty) { held = words = field.kind === "choice" ? value : field.kind === "date" ? value?.date || "" : show(field, value, by); put(); }
      if (said || !dirty) say(said);
      return !dirty;
    },
    clear: () => { clearTimeout(soon); held = words = ""; dirty = false; put(); },
  };
}

/// Prints a part of a description already read, in the system's own window. It stays in the page,
/// where only paper shows it: a window may take it after `print` answers.
async function print({ name, body }, by) {
  document.querySelector(".pl-paper")?.remove();
  const paper = h("div.pl-paper", { "aria-hidden": "true" });
  document.body.append(paper);
  pluginScreen(paper, { ...by, event: () => {} }).show(body);
  // The name of the file when it is saved as one.
  const was = document.title;
  document.title = name;
  try { await window.print(); } finally { document.title = was; }
}

/// The screen of a plugin in `el`. `event` gets what the person did: `{ on, key, row, value }`.
/// `open(role, fresh)` shows the list a table of the plugin is, with a new row when `fresh`.
/// `files` shows and changes the files of a row: `held(row, field)` answers them with `api`, the
/// runtime's calls at their project, and `put(row, rev, field, paths)` is the person's change.
export function pluginScreen(el, { decimals = {}, event, open, files }) {
  const by = { decimals };
  /// What shows files reads them again when rows may be others.
  const reads = new Set();
  /// The month each calendar shows, kept while the code draws something else.
  const months = new Map();
  let parts = new Map(), sender = null;
  /// What the person did last goes back to the field that waits, unless they went elsewhere.
  const send = (what, back) => { if (back) sender = document.activeElement; event(what); };

  const make = {
    column: (n) => {
      const element = h("div.pl-column");
      if (!n.side) return { element, put: (now) => { element.toggleAttribute("data-foot", now.foot); place(element, now.of.map(draw)); } };
      // Where there is no room beside the rest it is a bar under it, that opens.
      const words = h("span");
      const handle = h("button.pl-brief", { type: "button", "aria-expanded": "false", onclick: () => { open(!element.hasAttribute("data-open")); handle.focus(); } }, words, icon("chevron-down"));
      const open = (on) => { element.toggleAttribute("data-open", on); handle.setAttribute("aria-expanded", String(on)); };
      element.addEventListener("keydown", (e) => { if (e.key === "Escape" && !e.defaultPrevented && element.hasAttribute("data-open") && handle.offsetParent) { e.preventDefault(); open(false); handle.focus(); } });
      return { element, put: (now) => {
        words.textContent = now.brief;
        element.toggleAttribute("data-brief", !!now.brief);
        if (!now.brief) open(false);
        place(element, [handle, ...now.of.map(draw)]);
      } };
    },
    row: () => { const element = h("div.pl-row"); return { element, put: (n) => place(element, n.of.map((c) => { const child = draw(c); child.toggleAttribute("data-side", c.side); return child; })) }; },
    text: (n) => { const element = h(`${AS[n.as]}.pl-text`, { "data-as": n.as }); return { element, put: (now) => { if (element.textContent !== now.text) element.textContent = now.text; } }; },
    button: (n) => {
      let busy = 0, off = false, paper = null, list = null, fresh = false;
      const words = h("span"), sum = h("span.pl-sum");
      const back = n.as === "back";
      const element = h(back ? "button.icon-btn.pl-back" : "button.btn", { type: "button", class: n.main ? "primary" : n.as === "quiet" ? "ghost" : "", onclick: () => { if (paper) return void print(paper, by); if (list) return void open(list, fresh); element.disabled = true; clearTimeout(busy); busy = setTimeout(() => { element.disabled = off; }, BUSY); send({ on: "press", key: n.key }, true); } }, back ? icon("arrow-left") : words);
      // Words drawn again under a pressed pointer lose the click in WebKit.
      return { element, put: (now) => { clearTimeout(busy); if (back) { element.title = now.text; element.setAttribute("aria-label", now.text); } else if (words.textContent !== now.text) words.textContent = now.text;
        const comes = now.amount?.value ? showWhole(now.amount.field, now.amount.value, { ...by, short: false }) : "";
        if (sum.textContent !== comes) sum.textContent = comes;
        if (!back && !!comes !== sum.isConnected) comes ? element.append(sum) : sum.remove();
        element.disabled = off = now.off; paper = now.print; list = now.open; fresh = now.new; } };
    },
    field: (n) => {
      let now = n;
      const held = control(n.field, by, (value, how) => { if (how === "enter" && now.empties) held.clear(); send({ on: how, key: n.key, value }, how === "enter"); }, (value) => send({ on: "typing", key: n.key, value }));
      // Its name is in it while it is empty: for the one field a screen turns around.
      if (n.inside) held.input().placeholder = n.field.label;
      const element = h("div.sect-field.pl-field", { "data-inside": n.inside ? "" : null }, h("span.sect-label", { "aria-hidden": "true" }, n.field.label), held.element, held.wrong);
      return { element, input: held.input, put: (next) => {
        now = next;
        const free = held.take(now.value, now.wrong);
        element.toggleAttribute("data-wrong", !!now.wrong);
        if (free && now.wrong && document.activeElement === held.input()) held.input().select?.();
      } };
    },
    choice: (n) => {
      const held = control(n.field, by, (value) => send({ on: "change", key: n.key, value }));
      return { element: h("div.sect-field.pl-field", { "data-as": n.as }, h("span.sect-label", { "aria-hidden": "true" }, n.field.label), held.element), put: (now) => held.take(now.value) };
    },
    total: (n) => { const label = h("span.pl-label"), value = h("output.pl-value"); return { element: h("div.pl-total", { "data-quiet": n.quiet ? "" : null }, label, value), put: (now) => { label.textContent = now.field.label; value.textContent = showWhole(now.field, now.value, { ...by, short: false }); value.setAttribute("aria-label", `${now.field.label} ${value.textContent}`); } }; },
    chart: (n) => {
      const drawn = figure();
      return { element: drawn.element, put: (now) => {
        // Nothing yet is not a chart of nothing.
        drawn.element.hidden = !now.points.length;
        if (!now.points.length) return;
        drawn.put({ title: now.field.label, type: CHARTS[now.as][0], series: now.series.map((s, i) => ({
          name: s.label || String(i + 1), categories: now.points.map((p) => p.label), values: s.values.map((v) => (v ? drawnAt(now.field, v, by) : null)), texts: s.values.map((v) => showWhole(now.field, v, by)) })) },
        now.press ? (i) => send({ on: "press", key: n.key, row: now.points[i].id }) : null);
      } };
    },
    files: (n) => rowFiles(n),
    calendar: (n) => month(n),
    list: (n) => (n.as === "tiles" ? tiles(n) : list(n)),
  };

  /// Items on their days, drawn with the calendar of Tasks, a month at a time.
  function month(n) {
    const nav = h("div"), box = h("div");
    const element = h("div.pl-calendar", { role: "group", "aria-label": n.label }, h("header", nav), box);
    const ark = files?.ark;
    // A move the code has not shown yet, and an Undo that waits for the month of its item. The
    // code may never do either, so both are forgotten.
    let items = new Map(), moved = null, undoing = null, span = null, list = null;
    const waits = (what) => (what && Date.now() - what.at < FORGET ? what : null);
    const words = (day) => new Intl.DateTimeFormat(undefined, { timeZone: "UTC", weekday: "short", day: "numeric", month: "short" }).format(new Date(`${day}T00:00:00Z`));
    const data = (all) => ({ title: n.label, timezone: Intl.DateTimeFormat().resolvedOptions().timeZone, generated_ms: 0, events: all.map(({ id, title, tone, date }) => ({ id, title, tone, date, all_day: true, start: date, end: shiftDate(date, 1), start_ms: Date.parse(date), end_ms: Date.parse(shiftDate(date, 1)), end_known: true, state: "planned", delivery: "event" })) });
    const dot = (tone) => h("span.sect-dot", { "data-tone": tone, "aria-hidden": "true" });
    const shown = (id) => [...element.querySelectorAll(".cal-event")].find((b) => b.dataset.item === id);
    /// The code writes it; it is moved once the code shows it on that day.
    const move = (id, to, back = false) => {
      const item = items.get(id);
      if (!item || item.date === to) return;
      moved = { id, from: item.date, to, back, at: Date.now() };
      event({ on: "move", key: n.key, row: id, value: { date: to } });
    };
    /// The code writes a row it has read: the month of the item is shown first.
    const undo = (id, from, to) => {
      undoing = { id, from, to, at: Date.now() };
      if (items.has(id)) undoNow(); else view.go(to);
    };
    const undoNow = () => {
      const { id, from, to } = undoing;
      undoing = null;
      if (items.get(id).date === to) move(id, from, true); else ark?.toast("Not undone: it was moved again");
    };
    const press = (id) => send({ on: "press", key: n.key, row: id }, true);
    const actions = (id) => () => [
      n.press ? { label: "Open", run: () => { list?.close(); press(id); } } : null,
      n.move ? { label: "Move to a day", run: () => { list?.close(); ask(id); } } : null,
    ].filter(Boolean);
    const bind = (button, { id }) => {
      button.dataset.item = id;
      if (n.press || n.move) bindContextMenu(button, actions(id));
    };
    function ask(id) {
      const item = items.get(id);
      const go = h("button.btn.primary", { type: "submit", disabled: true }, "Move");
      const day = h("input.sched-input", { type: "date", "aria-label": "Day", value: item.date, oninput: () => { go.disabled = !day.value || day.value === item.date; } });
      const form = h("form", { method: "dialog" }, h("h2", item.title), day, h("footer", h("button.btn.ghost", { type: "button", onclick: () => sheet.close() }, "Cancel"), go));
      const sheet = h("dialog.pl-sheet.cal-to", { "aria-label": `Move ${item.title}`, "data-ark-overlay": "" }, form);
      form.onsubmit = () => { if (day.value) move(id, day.value); };
      sheet.onclose = () => { sheet.remove(); shown(id)?.focus(); };
      document.body.append(sheet);
      sheet.showModal();
      day.focus();
    }
    /// The whole of one day, over it.
    function day(at, from) {
      const all = [...items.values()].filter((i) => i.date === at);
      const rows = all.map((i) => { const button = h("button.cal-event", { type: "button", onclick: () => { if (n.press) { list?.close(); press(i.id); } } }, dot(i.tone), h("span.cal-event-title", i.title)); bind(button, i); return button; });
      list = ark?.popover(from, [h("h3", words(at)), ...rows]);
      if (!list) return;
      list.classList.add("cal-day-list");
      list.dataset.holdsMenus = "";
      list.setAttribute("role", "dialog");
      list.setAttribute("aria-label", words(at));
      rows[0]?.focus();
    }
    const view = calendarView(box, { data: data([]) }, "", {
      head: nav,
      face: ({ tone }) => dot(tone),
      select: ({ id }) => { if (n.press) press(id); },
      date: months.get(n.key),
      words: ({ tone }) => TONE_WORDS[tone] || "",
      range: (from, to) => {
        span = [from, shiftDate(to, -1)];
        // The person went to another month: a move not shown yet no longer takes them to its own.
        if (moved && (moved.to < span[0] || moved.to > span[1])) moved = null;
        // The seventh day of the grid is always of the month shown.
        months.set(n.key, shiftDate(from, 7));
        event({ on: "range", key: n.key, from, to: span[1] });
      },
      drag: n.move ? ({ id }) => ({
        target: (under) => { const on = under.closest?.(".cal-date-group[data-date]"); return on && element.contains(on) ? { element: on, value: on.dataset.date } : null; },
        drop: (to) => move(id, to),
      }) : () => null,
      bind,
      more: day,
    });
    return { element, put: (now) => {
      const before = [...items.keys()];
      const held = element.contains(document.activeElement) ? document.activeElement.dataset.item : null;
      items = new Map(now.items.map((i) => [i.id, i]));
      view.update({ data: data(now.items) });
      // What went leaves the focus on the one that was after it.
      if (held && !items.has(held)) shown(before.slice(before.indexOf(held) + 1).find((id) => items.has(id)) ?? before.slice(0, before.indexOf(held)).reverse().find((id) => items.has(id)))?.focus();
      undoing = waits(undoing);
      if (undoing && items.has(undoing.id)) undoNow();
      moved = waits(moved);
      if (!moved) return;
      const { id, from, to, back } = moved, item = items.get(id);
      if (item && item.date !== to) return;
      // Gone from this month, or there on a day out of sight: the month it went to is shown.
      if (to < span[0] || to > span[1]) return view.go(to);
      if (!item) return;
      moved = null;
      shown(id)?.focus();
      if (!back) ark?.toast(`Moved to ${words(to)}`, { action: { label: "Undo", run: () => undo(id, from, to) } });
    } };
  }

  /// The `files` part: the squares of one field of a row.
  function rowFiles(n) {
    const holder = h("div"), why = h("p.sched-why", { role: "alert" });
    const element = h("div.sect-field.pl-field", { "data-kind": "file" }, h("span.sect-label", { "aria-hidden": "true" }, n.label), holder, why);
    let squares = null, held = null, shown = [], pending = null, later = 0, saving = false, turn = 0;
    const draw = (how) => squares?.set(pending || shown, { edit: n.edit && !!held?.edit, why: n.edit && held?.trial ? "Add the plugin to add photos" : "", ...how });
    const read = async () => {
      const mine = ++turn;
      const got = await files?.held(n.row, n.name).catch(() => null);
      if (mine !== turn) return;
      if (!got?.api) retry();
      // What was known stays, dimmed.
      if (!got) return draw({ away: true });
      // What the person is changing stays until it is saved.
      if (pending && held) shown = got.files;
      else { held = got; shown = got.files; }
      if (!squares) {
        squares = fileSquares({ ark: files.ark, files: got.api, label: n.label, media: true, change: (paths) => { pending = paths; clearTimeout(later); later = setTimeout(save, SETTLED); } });
        holder.append(squares.element);
      }
      draw({ away: !got.api, api: got.api });
    };
    const retry = again(element, () => read());
    /// One save for all the moves before it, over what someone else changed meanwhile.
    const save = async () => {
      if (saving || !pending) return;
      saving = true;
      why.textContent = "";
      const mine = pending, from = held;
      let failed = false, over = 0;
      try {
        let list = mine;
        for (let at = from, again = 0; ; again++) {
          try { await files.put(n.row, at.rev, n.name, list); break; }
          catch (error) {
            if (error.refused?.code !== "stale" || again) throw error;
            at = await files.held(n.row, n.name);
            const all = mergedFiles(from.files, mine, at.files);
            over = Math.max(0, all.length - MOST);
            list = all.slice(0, MOST);
          }
        }
        if (pending === mine) pending = null;
        held = { ...held, files: list };
        shown = list;
        if (over) why.textContent = tooMany(over);
      } catch (error) {
        // No answer, or changed again under us: what the person did is kept and sent again.
        failed = [undefined, "away", "stale"].includes(error.refused?.code);
        if (failed) { clearTimeout(later); later = setTimeout(save, AGAIN); }
        else pending = null;
        why.textContent = failed ? "Not saved yet. Trying again." : "Not saved.";
      }
      saving = false;
      await read();
      if (pending && !failed) void save();
    };
    reads.add({ element, read });
    return { element, put: () => void read() };
  }

  /// Nothing to show yet, or no way to read it: asked again, quietly, while `element` is shown.
  function again(element, read) {
    let timer = 0;
    return () => { clearTimeout(timer); timer = setTimeout(() => { if (element.isConnected) void read(); }, AGAIN); };
  }

  /// The first picture of a row's files, read once it is in sight.
  function firstPicture(cell) {
    let of = null, path, near = false, old = true, turn = 0;
    /// One out of sight is read when it is seen.
    const read = () => {
      old = true;
      const mine = ++turn, wanted = of;
      if (!near || !wanted || !files) return;
      queued(async () => {
        const got = await files.held(wanted.row, wanted.field).catch(() => null);
        if (mine !== turn) return;
        if (!got?.api) return retry();
        old = false;
        if (got.files[0] === path) return;
        path = got.files[0];
        const next = h("span.pl-first");
        cell.replaceChildren(next);
        if (path) lazyFile(next, got.api, path);
      });
    };
    const retry = again(cell, read);
    watch(cell, (seen) => { near = seen; if (seen && old) read(); });
    reads.add({ element: cell, read });
    return (value) => {
      const next = value?.file || null;
      if (next?.row === of?.row && next?.field === of?.field) return;
      of = next;
      path = undefined;
      cell.replaceChildren();
      read();
    };
  }

  /// A part for each row, the one it had when it was drawn before: what is typed or focused stays.
  function keyed(make_) {
    let held = new Map();
    return (now) => {
      held = new Map(now.map((r) => [r.id, held.get(r.id) || make_(r)]));
      for (const r of now) held.get(r.id).put(r);
      return [...held.values()].map((part) => part.element);
    };
  }

  /// Each row a large button: its first column, then the others under it.
  function tiles(n) {
    const pictured = n.columns.some((c) => c.kind === "file"), named = n.columns.find((c) => c.kind !== "file");
    const element = h("div.pl-tiles", { role: "group", "aria-label": n.label, "data-pictures": pictured ? "" : null });
    const empty = h("p.pl-empty");
    const tiles_ = keyed((r) => {
      const cells = n.columns.map((c) => h(c.kind === "file" ? "span.pl-tile-picture" : c === named ? "span.pl-tile-name" : "span.pl-tile-more", { "data-kind": c.kind }));
      const first = n.columns.map((c, i) => c.kind === "file" && firstPicture(cells[i]));
      // The pictures above the words, whatever order the columns come in.
      const inOrder = [...cells.filter((_, i) => first[i]), ...cells.filter((_, i) => !first[i])];
      const wrong = h("span.pl-tile-wrong");
      // As in a list, one that cannot be chosen says nothing when pressed.
      const tile = n.press
        ? h("button.pl-tile", { type: "button", "data-row": r.id, "data-picture": pictured ? "" : null, onclick: () => send({ on: "press", key: n.key, row: r.id }, true) }, inOrder, wrong)
        : h("div.pl-tile", { "data-row": r.id, "data-still": "", "data-picture": pictured ? "" : null }, inOrder, wrong);
      return { element: tile, put: (now) => {
        n.columns.forEach((c, i) => { if (first[i]) return first[i](now.values[c.id]); const words = show(c, now.values[c.id], by); if (cells[i].textContent !== words) cells[i].textContent = words; });
        wrong.textContent = now.wrong;
      } };
    });
    return { element, put: (now) => {
      const drawn = tiles_(now.rows);
      empty.textContent = now.empty;
      place(element, now.rows.length ? drawn : now.empty ? [empty] : []);
    } };
  }

  function list(n) {
    const cols = [...n.columns.map((c) => `var(--w-${c.kind})`), ...(n.remove ? ["32px"] : [])].join(" ");
    const heads = h("div.sect-heads", { role: "row" }, n.columns.map((c) => h("span.sect-cell", { role: "columnheader", "data-kind": c.kind }, c.label)));
    const need = n.columns.reduce((sum, c) => sum + LEAST[c.kind] + 12, n.remove ? 56 : 12);
    const under = n.columns.length === 5 ? 2 : Math.min(n.columns.length - 1, 3);
    const empty = h("p.pl-empty");
    const table = h("div.pl-list", { role: "grid", "aria-label": n.label, "data-room": n.columns.length > 2 ? ROOMS.find((room) => room >= need) : null, "data-remove": n.remove ? "" : null, "data-step": n.columns.some((c) => c.step) ? "" : null, "data-pairs": under === 2 ? "" : null, style: { "--cols": cols, "--under": under } });
    const rowOf = (r) => {
      const cells = new Map();
      const wrong = h("p.sched-why.pl-why", { role: "alert" });
      const element = h("div.sect-row", { role: "row", "data-row": r.id, tabindex: n.press ? "0" : null, "data-still": n.press ? null : "" }, n.columns.map((c) => {
        if (!c.edit) { const cell = h("span.sect-cell", { role: "gridcell", "data-kind": c.kind, "data-name": c.label || null }); cells.set(c.id, c.kind === "file" ? firstPicture(cell) : (v) => { cell.textContent = show(c, v, by); }); return cell; }
        const change = (value, how) => send({ on: "change", key: n.key, row: r.id, column: c.id, value }, how === "enter");
        const held = control(c, by, change);
        held.element.dataset.column = c.id;
        let now = null;
        // Minus and plus say what typing the number would.
        const step = c.step && c.kind === "number" ? [-1, 1].map((by_) => h("button.pl-step", { type: "button", "data-step": String(by_), onclick: () => { held.clear(); change({ number: String(+(Number(now?.number ?? 0) + by_).toFixed(4)) }); } }, by_ < 0 ? "\u2212" : "+")) : null;
        cells.set(c.id, (v) => { now = v; held.take(v); });
        return h("span.pl-edit", { role: "gridcell", "data-kind": c.kind, "data-name": c.label || null, "data-step": step ? "" : null }, step?.[0], held.element, step?.[1]);
      }), n.remove ? h("button.icon-btn.pl-remove", { type: "button", onclick: () => send({ on: "remove", key: n.key, row: r.id }, true) }, icon("x")) : null, wrong);
      if (n.press) {
        const press = () => send({ on: "press", key: n.key, row: r.id }, true);
        element.onclick = (e) => { if (!e.target.closest("button, input, textarea")) press(); };
        element.onkeydown = (e) => { if ((e.key === "Enter" || e.key === " ") && e.target === element) { e.preventDefault(); press(); } };
      }
      return { element, put: (now) => {
        for (const c of n.columns) cells.get(c.id)(now.values[c.id]);
        wrong.textContent = now.wrong;
        const first = n.columns.find((c) => c.kind !== "file") || { kind: "text" };
        const name = show(first, now.values[first.id], by);
        element.querySelector(".pl-remove")?.setAttribute("aria-label", `Remove ${name}`);
        for (const button of element.querySelectorAll(".pl-step")) button.setAttribute("aria-label", `${button.dataset.step < 0 ? "One less" : "One more"} ${name}`);
      } };
    };
    const rows_ = keyed(rowOf);
    // Up and Down keep to the column.
    table.onkeydown = (e) => {
      if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
      const row = e.target.closest(".sect-row"), column = e.target.closest("[data-column]")?.dataset.column;
      const next = e.key === "ArrowUp" ? row?.previousElementSibling : row?.nextElementSibling;
      if (!next?.matches(".sect-row")) return;
      const to = column ? [...next.querySelectorAll("[data-column]")].find((c) => c.dataset.column === column) : n.press ? next : null;
      const input = to?.querySelector("input, textarea") || to;
      if (input) { e.preventDefault(); input.focus(); input.select?.(); }
    };
    return { element: table, put: (now) => {
      const drawn = rows_(now.rows);
      empty.textContent = now.empty;
      place(table, now.rows.length ? [...(n.columns.some((c) => c.label) ? [heads] : []), ...drawn] : now.empty ? [empty] : []);
    } };
  }

  /// What cannot change in a part: another of these is another part.
  const shape = ({ is, side, field, as, main, inside, quiet, columns, press, remove, row, name, edit, label, move }) => JSON.stringify([is, side, field && { ...field, label: is === "total" || is === "button" ? "" : field.label }, as, main, inside, quiet, columns, press, remove, row, name, edit, move, (is === "files" || is === "calendar") && label]);
  let next = null;
  function draw(node) {
    const key = `${node.key}\n${shape(node)}`;
    const part = parts.get(key) || make[node.is](node);
    next.set(key, part);
    part.put(node);
    return part.element;
  }

  const put = (body) => {
    const first = !parts.size, active = document.activeElement;
    next = new Map();
    const made = body.map((n) => { const part = draw(n); part.toggleAttribute("data-side", n.side); return part; });
    place(el, made);
    parts = next;
    const flat = (nodes) => nodes.flatMap((n) => [n, ...flat(n.of || [])]);
    const target = flat(body).find((n) => n.focus);
    const asked = sender && (active === sender || active === document.body || !active?.isConnected);
    sender = null;
    // On a touch screen the focus opens the keyboard over the page.
    if (!target || matchMedia("(pointer: coarse)").matches) return;
    if (asked || (first && (active === document.body || !active))) parts.get(`${target.key}\n${shape(target)}`).input()?.focus();
  };

  return {
    /// Draws a description, or throws `Unreadable` and leaves what is there.
    draw: (screen) => put(read(screen)),
    /// Draws one that was read.
    show: put,
    /// Rows may be others: what shows their files reads them again.
    refresh: () => { for (const r of reads) if (r.element.isConnected) r.read(); else reads.delete(r); },
  };
}
