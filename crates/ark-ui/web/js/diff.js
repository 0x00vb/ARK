// A file's unified diff as lines, each able to take a comment. Comments belong to the chat the
// person is in and go with its next message (one chip, `setChip`): `path:line`, the line as a
// quote, so its text never reads as the person's words, and the comment. An app draws its own
// diffs with the same view (`ark.diff`).

import { h, icon } from "./dom.js";

const PAGE = 2000;
/// Chat id -> line key -> `{ path, line, quote, text, away }`. Kept while the window lives; `away`
/// while a message carries it.
const notes = new Map();
const listeners = new Set();

export function onNotes(fn) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}
const changed = () => { for (const fn of listeners) fn(); };

/// The lines of one file's unified diff: `{ kind: "hunk" | "add" | "del" | "same", old, new, text }`.
/// Empty when the text has no hunk (a binary file, a mode change).
export function diffLines(text) {
  const out = [];
  let old = 0, next = 0, inside = false;
  const all = String(text || "").split("\n");
  if (all.at(-1) === "") all.pop();
  for (const line of all) {
    const hunk = /^@@+ -(\d+)(?:,\d+)? .*?\+(\d+)(?:,\d+)? @@/.exec(line);
    if (hunk) {
      [old, next, inside] = [Number(hunk[1]), Number(hunk[2]), true];
      out.push({ kind: "hunk", text: line });
    } else if (inside && line.startsWith("diff --git ")) inside = false;
    else if (!inside || line.startsWith("\\")) continue;
    else if (line.startsWith("+")) out.push({ kind: "add", new: next++, text: line.slice(1) });
    else if (line.startsWith("-")) out.push({ kind: "del", old: old++, text: line.slice(1) });
    else out.push({ kind: "same", old: old++, new: next++, text: line.slice(1) });
  }
  return out;
}

const QUOTE = 300;
const oneLine = (text) => String(text).replace(/[\p{C}\p{Zl}\p{Zp}]+/gu, " ").trim();

export function commentText({ path, line, quote, text }) {
  const said = [...oneLine(quote)];
  return `${oneLine(path)}:${line}\n> ${said.length > QUOTE ? `${said.slice(0, QUOTE).join("")}…` : said.join("") || "(empty line)"}\n\n${text}`;
}

function publish(chat) {
  const sent = [...(notes.get(chat) || [])].filter(([, note]) => !note.away);
  window.ark.setChip(chat, "changes", sent.length ? {
    label: `${sent.length} comment${sent.length > 1 ? "s" : ""}`,
    text: sent.map(([, note]) => commentText(note)).join("\n\n"),
    taken() { for (const [, note] of sent) note.away = true; },
    kept() {
      for (const [, note] of sent) note.away = false;
      publish(chat);
    },
    sent() {
      for (const [key, note] of sent) if (notes.get(chat)?.get(key) === note) notes.get(chat).delete(key);
      publish(chat);
      changed();
    },
    removed() {
      for (const [key, note] of sent) if (notes.get(chat)?.get(key) === note) notes.get(chat).delete(key);
      changed();
    },
  } : null);
}

export function diffView({ path, text, location }) {
  const lines = diffLines(text);
  const el = h("div.git-lines", { role: "group", "aria-label": `Changes in ${path}` });
  let limit = PAGE;
  let editing = null;
  let typed = "";
  let at = null;

  /// The chat a comment would go to: one of this folder, on this computer.
  const chat = () => {
    const current = window.ark?.setChip && window.ark.currentChat?.();
    return current && current.runtime === location?.runtime && current.project === location?.project ? current.id : null;
  };
  const lineKey = (line) => `${path}\n${line.kind === "del" ? "o" : "n"}\n${line.kind === "del" ? line.old : line.new}`;

  function focusLine(key) {
    [...el.querySelectorAll("button.git-ln")].find((b) => b.dataset.key === key)?.focus();
  }

  function open(key, note) {
    editing = editing === key ? null : key;
    typed = note?.text || "";
    draw();
    el.querySelector(".git-note input")?.focus();
  }

  function save(line, key, to) {
    const value = typed.trim();
    const all = notes.get(to) || new Map();
    if (value) all.set(key, { path, line: line.kind === "del" ? line.old : line.new, quote: line.text, text: value });
    else all.delete(key);
    notes.set(to, all);
    editing = null;
    publish(to);
    draw();
    focusLine(key);
  }

  function editor(line, key, to) {
    const input = h("input.git-message", { value: typed, "aria-label": "Comment", placeholder: "What should change?" });
    input.addEventListener("input", () => { typed = input.value; });
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.isComposing) {
        e.preventDefault();
        save(line, key, to);
      } else if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        editing = null;
        draw();
        focusLine(key);
      }
    });
    return h("div.git-note", input, h("button.btn.primary.small", { type: "button", onclick: () => save(line, key, to) }, "Add"));
  }

  function draw() {
    const to = chat();
    const kept = to ? notes.get(to) : null;
    const focused = el.contains(document.activeElement) ? document.activeElement : null;
    const nodes = [];
    const keys = lines.slice(0, limit).filter((l) => l.kind !== "hunk").map(lineKey);
    const stop = keys.includes(at) ? at : keys[0];
    for (const line of lines.slice(0, limit)) {
      if (line.kind === "hunk") {
        nodes.push(h("div.git-hunk", { role: "separator" }));
        continue;
      }
      const key = lineKey(line);
      const note = kept?.get(key);
      const row = h(to ? "button.git-ln" : "div.git-ln", { "data-kind": line.kind, "data-key": key, ...(to ? { type: "button", tabindex: key === stop ? "0" : "-1", onclick: () => open(key, note) } : {}) },
        h("span.git-n", line.old ?? ""), h("span.git-n", line.new ?? ""),
        h("span.sr-only", { add: "Added", del: "Removed", same: "" }[line.kind]), h("span.git-code", line.text));
      nodes.push(row);
      if (to && editing === key) nodes.push(editor(line, key, to));
      else if (note) nodes.push(h("div.git-note", icon("chat"), h("span", note.text)));
    }
    if (lines.length > limit) nodes.push(h("button.btn.ghost.small.git-more", { type: "button", onclick: () => { limit += PAGE; draw(); } }, "Show more"));
    const key = focused?.dataset.key;
    const inInput = focused?.matches("input");
    el.replaceChildren(...nodes);
    if (inInput) el.querySelector(".git-note input")?.focus();
    else if (key) focusLine(key);
  }

  el.addEventListener("focusin", (e) => {
    if (!e.target.matches("button.git-ln")) return;
    for (const b of el.querySelectorAll("button.git-ln")) b.tabIndex = b === e.target ? 0 : -1;
    at = e.target.dataset.key;
  });
  el.addEventListener("keydown", (e) => {
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (!step || !e.target.matches("button.git-ln")) return;
    e.preventDefault();
    const all = [...el.querySelectorAll("button.git-ln")];
    all[all.indexOf(e.target) + step]?.focus();
  });

  draw();
  return { el, draw };
}

const CONTEXT = 3;
/// Past this many changed lines, or lines compared while looking for them, the whole changed
/// part shows as removed and added: the page stays responsive on the largest file read.
const EDITS = 1000;
const STEPS = 4_000_000;

/// The hunks that turn `before` into `after` (null: there is no such file), as `git diff` words
/// them. Empty when nothing differs.
export function unified(before, after) {
  const split = (text) => {
    const lines = String(text ?? "").split("\n");
    if (lines.at(-1) === "") lines.pop();
    return lines;
  };
  const a = split(before), b = split(after);
  let head = 0, tail = 0;
  while (head < a.length && head < b.length && a[head] === b[head]) head++;
  while (tail < a.length - head && tail < b.length - head && a.at(-1 - tail) === b.at(-1 - tail)) tail++;
  const ops = [
    ...a.slice(0, head).map((line) => [" ", line]),
    ...edits(a.slice(head, a.length - tail), b.slice(head, b.length - tail)),
    ...a.slice(a.length - tail).map((line) => [" ", line]),
  ];
  const out = [];
  let old = 1, next = 1, i = 0;
  while (i < ops.length) {
    if (ops[i][0] === " ") {
      old++, next++, i++;
      continue;
    }
    const from = Math.max(0, i - CONTEXT);
    let end = i;
    for (let j = i; j < ops.length && j <= end + CONTEXT * 2 + 1; j++) if (ops[j][0] !== " ") end = j;
    const hunk = ops.slice(from, Math.min(ops.length, end + CONTEXT + 1));
    const was = hunk.filter(([sign]) => sign !== "+").length, is = hunk.filter(([sign]) => sign !== "-").length;
    const oldAt = old - (i - from), nextAt = next - (i - from);
    out.push(`@@ -${was ? oldAt : oldAt - 1},${was} +${is ? nextAt : nextAt - 1},${is} @@`);
    for (const [sign, line] of hunk) out.push(sign + line);
    i = from + hunk.length;
    old = oldAt + was;
    next = nextAt + is;
  }
  return out.join("\n");
}

/// Myers' shortest edit script, as `[" " | "-" | "+", line]`.
function edits(a, b) {
  const whole = () => [...a.map((line) => ["-", line]), ...b.map((line) => ["+", line])];
  if (!a.length || !b.length) return whole();
  const max = Math.min(a.length + b.length, EDITS);
  const v = new Int32Array(2 * max + 3), zero = max + 1;
  const trace = [];
  let steps = 0;
  for (let d = 0; d <= max; d++) {
    trace.push(v.slice(zero - d, zero + d + 1));
    for (let k = -d; k <= d; k += 2) {
      let x = k === -d || (k !== d && v[zero + k - 1] < v[zero + k + 1]) ? v[zero + k + 1] : v[zero + k - 1] + 1;
      let y = x - k;
      const from = x;
      while (x < a.length && y < b.length && a[x] === b[y]) x++, y++;
      steps += x - from + 1;
      if (steps > STEPS) return whole();
      v[zero + k] = x;
      if (x >= a.length && y >= b.length) return walk(a, b, trace, d);
    }
  }
  return whole();
}

/// The script read back from the end: `trace[d]` holds the furthest points before step `d`,
/// diagonal `k` at index `k + d`.
function walk(a, b, trace, last) {
  const out = [];
  let x = a.length, y = b.length;
  for (let d = last; d > 0; d--) {
    const at = (k) => trace[d][k + d];
    const k = x - y;
    const down = k === -d || (k !== d && at(k - 1) < at(k + 1));
    const prevK = down ? k + 1 : k - 1;
    const prevX = at(prevK), prevY = prevX - prevK;
    while (x > prevX && y > prevY) out.push([" ", a[--x]]), y--;
    if (down) out.push(["+", b[--y]]);
    else out.push(["-", a[--x]]);
  }
  while (x > 0) out.push([" ", a[--x]]), y--;
  return out.reverse();
}
