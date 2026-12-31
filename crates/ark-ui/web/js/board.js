// The project's boards, one per goal: To do, In progress, Done. The person and the agents change
// the same items (ark-orchestrate's `board`); the page draws them and follows the orchestrator's
// `board` and `work` events.
//
//   panel    "board" in the side pane: one board, and one item of it with its owner, note and
//            the work done on it. It opens when the chat of this window makes a board, when the
//            agent presents one (`present {view: "board", locator}`), from Tasks in the side pane
//            menu, or from the project's list
//   section  "boards" in the current project in the sidebar: its boards, when it has any
//
// At rest a card is a status circle, a title and its owner. Two marks only: "Needs you" (an agent
// waits for the person on it) and a live dot while its agent works. Everything else is in the
// panel. A drag moves a card; an agent's move glides so the person sees what changed.

import { stepWords, stepTime, onceEach } from "./work-story.js";
import { h, icon, clear, clip, agentFace } from "./dom.js";
import { bindContextMenu } from "./context-menu.js";
import { markdown } from "./md.js";
import { registry } from "./ext.js";
import { ticketShell, ticketProperty, ticketMenu } from "./ticket.js";
import { emptyState } from "./empty.js";
import { asking as askingOn, running as runningOn, openTask as openTaskOn, needsYou as needsYouOn, viewOf } from "./state.js";
import { dayFrom, dueWords, isLate, readDue } from "./due.js";
import { destination, goToChat, latestRun } from "./destination.js";
import { removeTask } from "./task-form.js";

const COLUMNS = [
  { state: "todo", label: "To do" },
  { state: "doing", label: "In progress" },
  { state: "done", label: "Done" },
];
const PERSON = "user";
const ticketDrafts = new Map();
const DONE_SHOWN = 5;

export function boardColumn(state, label, count = h("span.bd-count")) {
  const list = h("div.bd-list", { "data-state": state });
  const element = h("section.bd-col", { "data-state": state, "aria-label": label },
    h("header.bd-col-head", h("span", label), count), list);
  return { element, list, count };
}

export function boardCard(attrs, ...children) {
  const card = h("div.bd-card", { tabindex: "0", role: "button", ...attrs }, ...children);
  bindContextMenu(card, () => [{ label: "Open task", run: () => card.click() }]);
  return card;
}

// ---- the shared state: the view and the panel draw from it ------------------------------------

const sharedStore = {
  ark: null,
  boards: [],
  items: [],
  tasks: {},
  agents: [],
  project: null,
  removing: new Set(), // deleted, waiting for undo to pass
  listeners: new Set(),
  changed(opts = {}) {
    for (const fn of this.listeners) fn(opts);
  },
};

const store = sharedStore;
const item = (id) => store.items.find((w) => w.id === id);
const task = (id) => store.tasks[id];
const openTask = (w) => openTaskOn(w, task);
const running = (w) => runningOn(w, task);
const asking = (w) => askingOn(w, task);
export const needsYou = (w) => needsYouOn(w, task, PERSON);
/// The agent's own name for itself (its title), as the sidebar shows it; the id when it has none.
const agentOf = (owner) => sharedStore.agents.find((agent) => agent.name === owner);
const ownerName = (o) => (o === PERSON ? "You" : agentOf(o)?.title || o || "");
const byName = (b) => (b === PERSON ? "You" : b === "chat" ? store.ark?.summary?.()?.name || "Chat" : b);
const reduced = () => matchMedia("(prefers-reduced-motion: reduce)").matches;

async function load() {
  try {
    const b = await store.ark.call("board");
    if (!b) return;
    store.boards = b.boards || [];
    store.items = b.items || [];
    store.tasks = b.tasks || {};
    store.agents = b.agents || [];
    store.changed();
  } catch {}
}

let reloadTimer;
function reloadSoon() {
  clearTimeout(reloadTimer);
  reloadTimer = setTimeout(load, 250);
}

/// An item as the runtime has it now; it keeps its place in the board's order.
function upsert(w) {
  const i = store.items.findIndex((x) => x.id === w.id);
  if (i === -1) store.items.push(w);
  else store.items[i] = w;
  store.items = ordered(store.items);
}

/// The runtime's order: by column, then by place; Done latest first.
function ordered(items) {
  const col = (s) => COLUMNS.findIndex((c) => c.state === s);
  return [...items].sort((a, b) => col(a.state) - col(b.state)
    || (a.state === "done" ? (b.done_ms || 0) - (a.done_ms || 0) : (a.rank - b.rank) || (a.created_ms - b.created_ms)));
}

/// The store Tasks and Notes use: a ticket is changed and deleted there, on the computer that keeps it.
let plan;

async function held(id) {
  const find = () => plan.items(true).find((w) => w.id === id);
  if (!find()) await plan.refresh();
  if (!find()) await plan.readOne(store.project);
  return find();
}

/// The board on screen, for a ticket the shared store does not reach: the chat's computer keeps
/// it, and has no agent of this folder.
function onScreen(ark) {
  const location = ark.summary()?.location;
  return (op, input) => (location ? ark.at(location) : ark).call(op, input);
}

/// True, or the ticket as made anew when its new owner is on another computer.
async function change(id, ch) {
  const { ark } = store, there = onScreen(ark);
  const w = await held(id);
  const done = w ? await plan.change(w, ch)
    : await there("board_change", { item: id, change: ch }).then(() => true, (error) => { ark.toast(error.message); });
  await load();
  return done;
}

async function remove(id) {
  const there = onScreen(store.ark), shown = item(id);
  const w = await held(id) || { ...shown, project: store.project, ask: (op, input) => there(`board_${op}`, input) };
  removeTask(plan, store.ark, w);
}

/// A board as the runtime has it now: in its place, or first when it is new.
function upsertBoard(b) {
  const i = store.boards.findIndex((x) => x.id === b.id);
  if (i === -1) store.boards = [b, ...store.boards];
  else store.boards[i] = b;
}

const boardOf = (id) => store.boards.find((b) => b.id === id);
const itemsOn = (id) => store.items.filter((w) => w.board === id);

export function registerBoard(ark, shared) {
  store.ark = ark;
  plan = shared;
  store.removing = plan.removing;
  plan.on(() => store.changed());
  ark.on("ark:orch", (m) => {
    const ev = m.event || {};
    if (m.ref || (ev.project && store.project && ev.project !== store.project)) return;
    if (ev.type === "board") {
      const made = !boardOf(ev.board.id);
      upsertBoard(ev.board);
      store.changed();
      // A board this window's chat made opens beside it: the person sees the plan at once.
      if (made && ev.board.chat && ev.board.chat === ark.summary?.()?.session?.id) {
        ark.openPanel("board", { board: ev.board.id });
      }
    } else if (ev.type === "board_removed") {
      store.boards = store.boards.filter((b) => b.id !== ev.board);
      store.items = store.items.filter((w) => w.board !== ev.board);
      store.changed();
    } else if (ev.type === "work") {
      upsert(ev.item);
      store.changed({ by: ev.by, id: ev.item.id });
      if ((ev.item.tasks || []).some((t) => !task(t))) reloadSoon();
    } else if (ev.type === "work_removed") {
      store.items = store.items.filter((w) => w.id !== ev.item);
      store.changed();
    } else if (ev.task && store.items.some((w) => (w.tasks || []).includes(ev.task))) {
      reloadSoon();
    } else if (ev.type === "agent_spawned" || ev.type === "agent_state") {
      reloadSoon();
    }
  });
  ark.on("ark:orch_lagged", load);
  ark.on("ark:connected", load);
  ark.on("ark:summary", (m) => {
    const p = m.summary?.project?.id;
    if (p && p !== store.project) {
      store.project = p;
      load();
    }
  });
  store.project = ark.summary?.()?.project?.id || null;
  (async () => {
    let first;
    try {
      first = await ark.call("board");
    } catch {
      return;
    }
    // Only an app that runs agents has boards; an app's own "board" view or panel comes first.
    if (!first || registry.views.has("board") || registry.panels.has("board")) return;
    store.boards = first.boards || [];
    store.items = first.items || [];
    store.tasks = first.tasks || {};
    store.agents = first.agents || [];
    ark.panel({ id: "board", title: "Tasks", nav: true, icon: "board", builtin: true, presents: ["board"], wide: true, fill: true, closesWithProject: true, render: (el, params) => boardView(el, params) });
    // With no project list in the sidebar, search (⇧⌘F) is where a person finds a board again.
    // Board calls reach the shown folder only, so other folders list none.
    ark.searchSource({
      id: "boards",
      load: (project) => project.id !== store.project ? [] : store.boards.map((b) => {
        const on = itemsOn(b.id).filter((w) => !store.removing.has(w.id));
        const done = on.filter((w) => w.state === "done").length;
        const waiting = on.filter(needsYou).length;
        return { id: b.id, title: b.goal, description: waiting ? `Board, ${waiting} waiting for you` : `Board, ${done}/${on.length}`, updated_at: b.updated_at };
      }),
      open: (entry, scoped) => scoped.openPanel("board", { board: entry.id }),
    });
    store.changed();
  })();
}

// ---- what waits for the person, for the sidebar -----------------------------------------------

/// `fn(count)` with the number of the shown folder's board items that wait for the person, now
/// and after each change. Returns a function that stops it.
export function boardWaiting(fn) {
  const report = () => fn(store.items.filter((w) => !store.removing.has(w.id) && needsYou(w)).length);
  store.listeners.add(report);
  report();
  return () => store.listeners.delete(report);
}

// ---- small pieces ---------------------------------------------------------------------------------

export function avatar(owner, size = 20) {
  if (!owner) return null;
  if (owner !== PERSON) return agentFace(owner, size, agentOf(owner)?.look || "");
  return h("span.bd-avatar", { title: "You", "data-you": "true" }, "Y");
}

/// The status circle: empty (to do), half (in progress), filled with a check (done).
export function statusMark(state) {
  const svg = {
    todo: '<circle cx="8" cy="8" r="6"/>',
    doing: '<circle cx="8" cy="8" r="6"/><path d="M8 2a6 6 0 0 1 0 12z" fill="currentColor" stroke="none"/>',
    done: '<circle cx="8" cy="8" r="6.6" fill="currentColor" stroke="none"/><path d="M5.2 8.3l1.9 1.9 3.7-4.1" stroke="var(--card)"/>',
  }[state];
  const span = h("span.bd-mark", { "data-state": state });
  span.innerHTML = `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">${svg}</svg>`;
  return span;
}

function ago(ms) {
  const s = Math.max(0, (Date.now() - ms) / 1000);
  if (s < 60) return "now";
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return `${Math.floor(s / 86400)}d`;
}

/// Grow a textarea with its text.
function autosize(t) {
  const fit = () => {
    t.style.height = "auto";
    t.style.height = `${t.scrollHeight}px`;
  };
  t.addEventListener("input", fit);
  requestAnimationFrame(fit);
  return fit;
}

// ---- the board --------------------------------------------------------------------------------

export function boardView(el, params, context = null) {
  const store = context || sharedStore;
  const aggregate = !!params?.aggregate;
  const item = id => store.items.find(w => w.id === id);
  const task = id => store.tasks[id];
  const running = w => runningOn(w, task);
  const needsYou = w => needsYouOn(w, task, PERSON);
  const boardOf = id => store.boards.find(b => b.id === id);
  const itemsOn = id => store.items.filter(w => w.board === id);
  const upsert = w => { const at = store.items.findIndex(x => x.id === w.id); if (at < 0) store.items.push(w); else store.items[at] = w; };
  const ark = store.ark;
  el.classList.add("bd");
  const v = {
    board: params?.board || params?.locator || store.boards[0]?.id || null,
    known: false, // its board was seen: once gone, the panel closes
    filter: false, // only what needs you
    allDone: false,
    adding: false,
    drag: null,
    pending: false, // a render waits for the drag to end
    seen: new Set(store.items.map((w) => w.id)),
    detail: null, // the open item's panel
    focus: null, // the card to focus after a render
  };
  const needsChip = h("button.bd-needs", { type: "button", onclick: () => { v.filter = !v.filter; render({ animate: false }); } });
  const goal = h("input.bd-goal", { type: "text", "aria-label": "Goal", spellcheck: "false" });
  goal.addEventListener("keydown", (e) => {
    if (e.key === "Enter") { e.preventDefault(); goal.blur(); }
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); goal.value = boardOf(v.board)?.goal || ""; goal.blur(); }
  });
  goal.addEventListener("blur", async () => {
    const b = boardOf(v.board);
    const text = goal.value.trim();
    if (!b || !text || text === b.goal) { goal.value = b?.goal || ""; return; }
    try {
      upsertBoard(await ark.call("board_rename", { board: b.id, goal: text }));
      store.changed();
    } catch (e) {
      goal.value = b.goal;
      ark.toast(e.message);
    }
  });
  const moreBtn = h("button.bd-menu", { type: "button", title: "More", "aria-label": "More" }, icon("more"));
  moreBtn.onclick = () => {
    const b = boardOf(v.board);
    if (!b) return;
    const n = itemsOn(b.id).length;
    const menu = ark.popover(moreBtn, [
      h("button.menu-item", { type: "button", onclick: () => {
        menu.close();
        ark.call("board_delete", { board: b.id }).then(() => ark.closePanel("board")).catch((e) => ark.toast(e.message));
      } }, h("span", n ? `Delete the board and its ${n === 1 ? "item" : `${n} items`}` : "Delete the board")),
    ], { end: true });
  };
  const head = h("div.bd-head", aggregate ? null : goal, needsChip, aggregate ? null : moreBtn);
  const cols = h("div.bd-cols");
  // No item yet: the pet over the input, in place of three mostly blank columns.
  const stage = emptyState({ pose: "organizes" });
  stage.hidden = true;
  const main = h("div.bd-main", head, stage, cols);
  const detail = h("div.bd-detail");
  detail.hidden = true;
  el.append(main, detail);
  // Cards are kept by id and redrawn only when what they show changes, so a card being
  // pressed or a title being typed is never swapped out by an agent's change.
  const cards = new Map(); // id -> { node, sig }
  const lists = new Map(); // state -> list element
  const counts = new Map(); // state -> count element
  for (const c of COLUMNS) {
    const { element, list, count } = boardColumn(c.state, c.label);
    lists.set(c.state, list);
    counts.set(c.state, count);
    cols.append(element);
  }
  const more = h("button.bd-more", { type: "button", onclick: () => { v.allDone = !v.allDone; render({ animate: false }); } });
  const addBtn = h("button.bd-add", { type: "button", onclick: () => { v.adding = true; render({ animate: false }); input.focus(); } }, icon("plus"), "Add");
  const input = h("textarea.bd-input", { rows: 1, placeholder: "What needs doing?", "aria-label": "New item" });
  const fitInput = autosize(input);

  // ---- drawing ----

  const current = (id) => item(id);
  const sigOf = (w) => [w.title, w.state, w.owner, w.blocked, w.due, needsYou(w), running(w), openId() === w.id].join("\u0001");

  function card(w) {
    const id = w.id;
    const needs = needsYou(w);
    const mark = h("button.bd-check", {
      type: "button",
      "aria-label": w.state === "done" ? "Mark as not done" : "Mark as done",
      onclick: (e) => { e.stopPropagation(); const x = current(id); if (x) toggleDone(x); },
    }, statusMark(w.state));
    const title = h("div.bd-title", w.title);
    const tags = [];
    if (needs) tags.push(h("span.bd-tag.you", "Needs you"));
    else if (w.blocked && w.state !== "done") tags.push(h("span.bd-tag.blocked", { title: w.blocked }, "Blocked"));
    if (w.due && w.state !== "done") tags.push(h("span.bd-tag.due", { "data-late": isLate(w.due) ? "true" : null }, dueWords(w.due)));
    const who = avatar(w.owner);
    const node = boardCard({
      tabindex: "0",
      role: "button",
      "data-id": id,
      "data-state": w.state,
      "aria-label": w.title,
      "aria-current": openId() === id ? "true" : null,
      // "Open task" of the card's menu: the details, also of a task that has a chat.
      onclick: (e) => { const x = current(id); if (x && e.detail === 0) open(x); },
    },
    mark,
    h("div.bd-body", title, tags.length ? h("div.bd-tags", tags) : null),
    who ? h("span.bd-who", who, running(w) ? h("span.bd-live", { title: `${ownerName(w.owner)} is working on it` }) : null) : null);
    node.addEventListener("pointerdown", (e) => { const x = current(id); if (x) press(e, x, node); });
    node.addEventListener("keydown", (e) => { const x = current(id); if (x) cardKeys(e, x); });
    return node;
  }

  const closeAdder = () => {
    v.adding = false;
    input.value = "";
    render({ animate: false });
  };
  input.addEventListener("keydown", async (e) => {
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); closeAdder(); }
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      const title = input.value.trim();
      if (!title) return closeAdder();
      input.value = "";
      fitInput();
      v.adding = true;
      try {
        const added = await ark.call("board_add", { title, board: aggregate ? undefined : v.board || undefined, owner: v.filter ? PERSON : undefined });
        upsert(added);
        if (!aggregate && !v.board) { v.board = added.board; load(); }
        v.mine = title;
        render();
      } catch (err) {
        input.value = title;
        ark.toast(err.message);
      }
    }
  });
  input.addEventListener("blur", () => setTimeout(() => {
    if (document.activeElement !== input && !input.value.trim() && v.adding) closeAdder();
  }, 0));

  /// Put `nodes` in `list` in this order, moving only when the order differs.
  function sync(list, nodes) {
    const now = [...list.children].filter((c) => !c.classList.contains("bd-line"));
    if (now.length === nodes.length && now.every((c, i) => c === nodes[i])) return;
    list.replaceChildren(...nodes);
  }

  /// Draw the board. `animate`: cards that moved glide to their new place, new ones fade in.
  /// `from`: where a dropped card was let go, so it settles from there.
  function render({ animate = true, from = null } = {}) {
    if (v.drag || v.pressing) { v.pending = true; return; }
    v.pending = false;
    const before = new Map();
    if (animate) for (const [id, c] of cards) before.set(id, c.node.getBoundingClientRect());
    const hadFocus = document.activeElement?.closest?.(".bd-card")?.dataset.id;
    const typing = document.activeElement === input;
    const b = boardOf(v.board);
    // Removed by someone else: nothing is left to show.
    if (!aggregate && v.board && !b && v.known) return ark.closePanel("board");
    v.known ||= !!b;
    if (!aggregate && store.shown !== (b?.id || null)) {
      store.shown = b?.id || null;
      queueMicrotask(() => store.changed());
    }
    if (document.activeElement !== goal) goal.value = b?.goal || "";
    if (!aggregate && b) ark.setPanelTitle("board", clip(b.goal, 28));
    const visible = store.items.filter((w) => (aggregate || w.board === v.board) && !store.removing.has(w.id));
    const mine = visible.filter(needsYou);
    const blank = !visible.length && !v.filter && !store.archived;
    main.dataset.blank = String(blank);
    stage.hidden = !blank;
    needsChip.hidden = !mine.length;
    if (!mine.length) v.filter = false;
    needsChip.textContent = `Needs you · ${mine.length}`;
    needsChip.setAttribute("aria-pressed", v.filter ? "true" : "false");
    const keep = new Set();
    for (const c of COLUMNS) {
      let col = visible.filter((w) => w.state === c.state && (!v.filter || needsYou(w)));
      const total = col.length;
      if (c.state === "done" && !v.allDone) col = col.slice(0, DONE_SHOWN);
      const nodes = col.map((w) => {
        const sig = sigOf(w);
        let e = cards.get(w.id);
        if (!e || e.sig !== sig) {
          e = { node: card(w), sig };
          cards.set(w.id, e);
        }
        keep.add(w.id);
        return e.node;
      });
      if (c.state === "done" && total > DONE_SHOWN) {
        more.textContent = v.allDone ? "Show less" : `${total - DONE_SHOWN} more`;
        nodes.push(more);
      }
      if (c.state === "todo" && !v.filter && !store.archived) {
        // An empty board offers the input at once.
        nodes.push(v.adding || !visible.length ? input : addBtn);
      }
      sync(lists.get(c.state), nodes);
      counts.get(c.state).textContent = total ? String(total) : "";
    }
    for (const id of [...cards.keys()]) if (!keep.has(id)) cards.delete(id);
    // Moving the box in the list blurs it: give the focus back so typing goes on.
    if (typing && input.isConnected) input.focus({ preventScroll: true });
    const refocus = v.focus || hadFocus;
    v.focus = null;
    if (refocus && cards.has(refocus) && document.activeElement !== input) cards.get(refocus).node.focus({ preventScroll: true });
    if (!animate) {
      for (const id of cards.keys()) v.seen.add(id);
      return;
    }
    const still = reduced();
    for (const [id, { node: c }] of cards) {
      const was = id === from?.id ? from.rect : before.get(id);
      if (!was) {
        if (!v.seen.has(id)) {
          // New: fade in. One from an agent or another window is marked for a moment.
          c.animate([{ opacity: 0, transform: still ? "none" : "translateY(6px)" }, { opacity: 1, transform: "none" }], { duration: 200, easing: "cubic-bezier(0.23, 1, 0.32, 1)" });
          if (current(id)?.title !== v.mine) {
            c.classList.add("fresh");
            setTimeout(() => c.classList.remove("fresh"), 1200);
          }
        }
        continue;
      }
      const now = c.getBoundingClientRect();
      const dx = was.left - now.left;
      const dy = was.top - now.top;
      if (Math.abs(dx) < 1 && Math.abs(dy) < 1) continue;
      if (still) continue;
      const dropped = id === from?.id;
      c.animate([{ transform: `translate(${dx}px, ${dy}px)` }, { transform: "none" }], {
        duration: dropped ? 150 : 250,
        easing: dropped ? "cubic-bezier(0.23, 1, 0.32, 1)" : "cubic-bezier(0.77, 0, 0.175, 1)",
      });
    }
    for (const id of cards.keys()) v.seen.add(id);
  }

  // ---- actions ----

  const openId = () => (v.detail && store.openItem) || null;

  /// A click on a card: the chat of its work, or its details when it has none.
  function choose(w) {
    const to = destination(w, latestRun(w, task));
    const agent = to.to === "agent" && store.agents.find((a) => a.name === to.agent && (!a.project || a.project === w.project));
    if (!goToChat(ark, to, { project: w.project, ...(agent?.place ? { session: agent.session } : {}) })) open(w);
  }

  /// The item, in place of the board; Back or Escape returns to its card.
  function open(w) {
    close();
    store.openItem = w.id;
    const back = h("button.bd-back", { type: "button" }, icon("arrow-left"), h("span", aggregate ? "Work" : boardOf(v.board)?.goal || "Board"));
    back.onclick = () => close({ refocus: true });
    const body = h("div.bd-detail-body");
    detail.replaceChildren(back, body);
    v.detail = itemPanel(body, { id: w.id }, ark, () => close(), store);
    main.hidden = true;
    detail.hidden = false;
    back.focus({ preventScroll: true });
    ark.reportFocus();
  }

  function close({ refocus = false } = {}) {
    if (!v.detail) return;
    v.detail.dispose?.();
    v.detail = null;
    const was = store.openItem;
    store.openItem = null;
    detail.hidden = true;
    clear(detail);
    main.hidden = false;
    if (refocus && was) v.focus = was;
    render({ animate: false });
    ark.reportFocus();
  }
  detail.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !e.target.closest("textarea, input")) { e.preventDefault(); e.stopPropagation(); close({ refocus: true }); }
  });

  function toggleDone(w) {
    const to = w.state === "done" ? "todo" : "done";
    move(w, to, null, { animate: true });
  }

  /// Move `w` to column `state`, before item `before` (or at the end; Done at the top).
  function move(w, state, before, { animate = true, from = null } = {}) {
    if (running(w)) { ark.toast("Wait for this execution to finish before moving it"); return; }
    const rest = store.items.filter((x) => x.id !== w.id);
    const moved = { ...w, state, done_ms: state === "done" ? (w.state === "done" ? w.done_ms : Date.now()) : null };
    let at = before ? rest.findIndex((x) => x.id === before) : -1;
    if (at === -1) {
      if (state === "done") at = rest.findIndex((x) => x.state === "done");
      else {
        const last = rest.map((x) => x.state).lastIndexOf(state);
        at = last === -1 ? rest.findIndex((x) => COLUMNS.findIndex((c) => c.state === x.state) > COLUMNS.findIndex((c) => c.state === state)) : last + 1;
      }
    }
    if (at === -1) at = rest.length;
    rest.splice(at, 0, moved);
    store.items = rest;
    v.focus = w.id;
    render({ animate, from });
    const ch = { state };
    if (before) ch.before = before;
    change(w.id, ch);
  }

  // Keys on a card. Moves made with keys do not animate: they are repeated often.
  function cardKeys(e, w) {
    if (e.target.closest("textarea, input")) return;
    const col = [...(lists.get(w.state)?.querySelectorAll(".bd-card") || [])];
    const i = col.findIndex((c) => c.dataset.id === w.id);
    const ci = COLUMNS.findIndex((c) => c.state === w.state);
    if (e.key === "Enter") { e.preventDefault(); return choose(w); }
    if (e.key === " ") { e.preventDefault(); return toggleDone(w); }
    if (e.key === "Backspace" || e.key === "Delete") { e.preventDefault(); return remove(w.id); }
    if (e.shiftKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
      e.preventDefault();
      const to = COLUMNS[ci + (e.key === "ArrowLeft" ? -1 : 1)];
      if (to) move(w, to.state, null, { animate: false });
      return;
    }
    if (e.shiftKey && (e.key === "ArrowUp" || e.key === "ArrowDown") && w.state !== "done") {
      e.preventDefault();
      const up = e.key === "ArrowUp";
      if (up && i > 0) move(w, w.state, col[i - 1].dataset.id, { animate: false });
      if (!up && i < col.length - 1) move(w, w.state, col[i + 2]?.dataset.id || null, { animate: false });
      return;
    }
    if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      e.preventDefault();
      col[i + (e.key === "ArrowUp" ? -1 : 1)]?.focus();
      return;
    }
    if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
      e.preventDefault();
      const to = COLUMNS[ci + (e.key === "ArrowLeft" ? -1 : 1)];
      const other = to && [...(lists.get(to.state)?.querySelectorAll(".bd-card") || [])];
      other?.[Math.min(i, other.length - 1)]?.focus();
    }
  }

  // ---- dragging: the card follows the pointer, a line shows where it lands ----

  function press(e, w, el) {
    if (e.button !== 0 || e.target.closest(".bd-check")) return;
    const start = { x: e.clientX, y: e.clientY };
    let drag = null;
    v.pressing = true;
    el.setPointerCapture(e.pointerId);
    const onMove = (ev) => {
      if (!drag) {
        if (Math.hypot(ev.clientX - start.x, ev.clientY - start.y) < 4) return;
        drag = lift(w, el, start);
      }
      drag.move(ev);
    };
    const end = (ev, cancelled) => {
      el.removeEventListener("pointermove", onMove);
      el.removeEventListener("pointerup", onUp);
      el.removeEventListener("pointercancel", onCancel);
      removeEventListener("keydown", onKey, true);
      v.pressing = false;
      if (drag) return drag.drop(ev, cancelled);
      if (!cancelled) choose(w);
      if (v.pending) render({ animate: false });
    };
    const onUp = (ev) => end(ev, false);
    const onCancel = (ev) => end(ev, true);
    const onKey = (ev) => { if (ev.key === "Escape" && drag) { ev.preventDefault(); ev.stopPropagation(); end(null, true); } };
    el.addEventListener("pointermove", onMove);
    el.addEventListener("pointerup", onUp);
    el.addEventListener("pointercancel", onCancel);
    addEventListener("keydown", onKey, true);
  }

  function lift(w, el, start) {
    const r = el.getBoundingClientRect();
    const ghost = el.cloneNode(true);
    ghost.classList.add("bd-ghost");
    Object.assign(ghost.style, { left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px` });
    document.body.append(ghost);
    el.classList.add("lifted");
    const line = h("div.bd-line");
    v.drag = { id: w.id };
    let target = null; // { state, before }
    return {
      move(ev) {
        const dx = ev.clientX - start.x;
        const dy = ev.clientY - start.y;
        ghost.style.transform = `translate(${dx}px, ${dy}px)`;
        const under = document.elementFromPoint(ev.clientX, ev.clientY);
        const list = under?.closest?.(".bd-list") || under?.closest?.(".bd-col")?.querySelector(".bd-list");
        if (!list || !cols.contains(list)) { line.remove(); target = null; return; }
        const state = list.dataset.state;
        // Near the top or bottom of a long column, it scrolls.
        const lr = list.getBoundingClientRect();
        if (ev.clientY < lr.top + 36) list.scrollTop -= 8;
        else if (ev.clientY > lr.bottom - 36) list.scrollTop += 8;
        const others = [...list.querySelectorAll(".bd-card")].filter((c) => c.dataset.id !== w.id);
        // Done keeps the latest first: a card dropped there goes to the top.
        const next = state === "done" ? others[0] : others.find((c) => {
          const cr = c.getBoundingClientRect();
          return ev.clientY < cr.top + cr.height / 2;
        });
        target = { state, before: state === "done" ? null : next?.dataset.id || null };
        if (next) list.insertBefore(line, next);
        else list.insertBefore(line, list.querySelector(".bd-more, .bd-add, .bd-input"));
      },
      drop(ev, cancelled) {
        const rect = ghost.getBoundingClientRect();
        ghost.remove();
        line.remove();
        el.classList.remove("lifted");
        v.drag = null;
        const same = target && target.state === w.state && (target.before === w.id || (() => {
          const ids = store.items.filter((x) => x.board === w.board && x.state === w.state).map((x) => x.id);
          const i = ids.indexOf(w.id);
          return target.before ? ids[i + 1] === target.before : i === ids.length - 1;
        })());
        if (cancelled || !target || same) {
          if (v.pending) render({ animate: false });
          // Back to where it was, from where it was let go.
          if (!reduced()) {
            const now = el.getBoundingClientRect();
            el.animate([{ transform: `translate(${rect.left - now.left}px, ${rect.top - now.top}px)` }, { transform: "none" }], { duration: 150, easing: "cubic-bezier(0.23, 1, 0.32, 1)" });
          }
          return;
        }
        move(w, target.state, target.before, { animate: true, from: { id: w.id, rect } });
      },
    };
  }

  const off = () => render();
  store.listeners.add(off);
  render({ animate: false });

  return {
    update(p) {
      const next = p?.board || p?.locator;
      if (!next || next === v.board) return;
      close();
      v.board = next;
      v.known = false;
      v.filter = false;
      v.allDone = false;
      cards.clear();
      render({ animate: false });
    },
    refresh: () => load(),
    openItem(id) { const w = item(id); if (w) open(w); },
    focus: () => {
      const w = openId() && item(store.openItem);
      const b = boardOf(v.board);
      return { surface: { kind_tag: "board", title: w ? w.title : b?.goal || "Board", locator: w ? w.id : b?.id } };
    },
    dispose: () => {
      close();
      store.shown = null;
      store.listeners.delete(off);
      store.changed();
    },
  };
}

// ---- one item, in the board's place ------------------------------------------------------------

function itemPanel(el, params, ark, gone, store = sharedStore) {
  const panel = { items: store.items, tasks: store.tasks, agents: store.agents };
  const item = (key) => panel.items.find((work) => work.id === key);
  const task = (key) => panel.tasks[key];
  const openTask = (work) => openTaskOn(work, task);
  const running = (work) => runningOn(work, task);
  const asking = (work) => askingOn(work, task);
  const byName = (by) => (by === PERSON ? "You" : by === "chat" ? "Chat" : by);
  async function loadPanel() {
    const own = ++generation;
    try {
      const board = await ark.call("board");
      if (!alive || own !== generation) return;
      panel.items = board?.items || [];
      panel.tasks = board?.tasks || {};
      panel.agents = board?.agents || [];
      draw();
    } catch (error) {
      if (alive && own === generation) ark.toast(error.message);
    }
  }
  // Moved to another computer, it is no longer on this board.
  const edit = async (key, update) => { if ((await change(key, update))?.id) gone(); };
  el.classList.add("bd-panel");
  let alive = true, generation = 0;
  let id = params?.id;
  let editing = null; // a field being typed in keeps its text while the item changes
  const opened = new Set(); // runs whose whole answer the person opened

  const title = h("textarea.bd-p-title", { rows: 1, "aria-label": "Title" });
  const fitTitle = autosize(title);
  title.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); title.blur(); } });
  title.addEventListener("focus", () => (editing = "title"));
  title.addEventListener("blur", () => {
    editing = null;
    const w = item(id);
    const t = title.value.trim();
    if (w && t && t !== w.title) edit(id, { title: t });
    else if (w) title.value = w.title;
  });
  const note = h("textarea.bd-p-note", { rows: 2, placeholder: "Add a note", "aria-label": "Note" });
  const fitNote = autosize(note);
  note.addEventListener("focus", () => (editing = "note"));
  note.addEventListener("blur", () => {
    editing = null;
    const w = item(id);
    if (w && note.value !== (w.note || "")) edit(id, { note: note.value });
  });
  const segs = h("div.bd-p-states");
  // Each chip is a part of its own, so a change of one leaves the others and their menus alone.
  const ownerPart = h("div.bd-p-meta"), duePart = h("div.bd-p-meta"), busyPart = h("div.bd-p-meta");
  const blocked = h("div.bd-p-blocked");
  const work = h("div.bd-p-work");
  const history = h("details.bd-p-history");
  const del = h("button.menu-item.bd-p-delete", { type: "button" }, "Delete");
  const shell = ticketShell(el);
  const more = h("button.icon-btn", { type: "button", "aria-label": "More work actions", "aria-haspopup": "menu", onclick: () => ticketMenu(ark, more, [del]) }, icon("more"));
  shell.head.append(title, more);
  const chat = h("section.bd-p-chat");
  shell.content.append(blocked, note, work, chat, history);
  shell.properties.append(segs, ownerPart, duePart, busyPart);
  // The pane can change width: the text boxes follow.
  const resized = new ResizeObserver(() => { fitTitle(); fitNote(); });
  resized.observe(el);

  del.onclick = () => { if (item(id)) { void remove(id); gone(); } };

  const drawn = new Map();
  /// Draws `part` again only when what it shows changed: a menu stays on its chip, a press lands and
  /// the scroll stays. A control in use that is drawn again gets the focus back.
  function redraw(part, shows, build) {
    const seen = JSON.stringify(shows);
    if (drawn.get(part) === seen) return;
    drawn.set(part, seen);
    const controls = () => [...part.querySelectorAll("button, summary, textarea")];
    const at = controls().indexOf(document.activeElement);
    clear(part);
    build();
    controls()[at]?.focus({ preventScroll: true });
  }

  function draw() {
    if (!alive) return;
    const focusedMessage = document.activeElement?.matches(".bd-p-message") && el.contains(document.activeElement);
    const messageSelection = focusedMessage ? [document.activeElement.selectionStart, document.activeElement.selectionEnd] : null;
    const w = item(id);
    if (!w) {
      for (const x of [segs, ownerPart, duePart, busyPart, blocked, work, history]) clear(x);
      drawn.clear();
      title.value = "";
      return;
    }
    // Fitting a box that did not change would move the scroll.
    if (editing !== "title" && title.value !== w.title) { title.value = w.title; fitTitle(); }
    if (editing !== "note" && note.value !== (w.note || "")) { note.value = w.note || ""; fitNote(); }

    redraw(segs, w.state, () => segs.append(ticketProperty(ark, { label: "Status", value: COLUMNS.find(column => column.state === w.state)?.label || w.state, mark: statusMark(w.state), entries: COLUMNS.map(column => ({ label: column.label, current: w.state === column.state, run: () => w.state !== column.state && edit(id, { state: column.state }) })) })));

    // Who has it, and handing it to an agent: the one action here that starts work.
    const busy = openTask(w);
    const pendingDraft = ticketDrafts.get(`${ark.location?.runtime || ""}:${ark.location?.project || w.project}:${w.id}`);
    const pendingSend = pendingDraft?.attempt || pendingDraft?.sending;
    const owner = [w.owner, ownerName(w.owner), agentOf(w.owner)?.look, busy?.[1].owner, !!pendingSend, panel.agents.map(agent => [agent.name, agent.title, agent.role])];
    redraw(ownerPart, owner, () => ownerPart.append(ticketProperty(ark, { label: "Assigned to", value: w.owner ? ownerName(w.owner) : "No owner", mark: avatar(w.owner) || h("span.bd-avatar.none"), disabled: !!busy || !!pendingSend, title: pendingSend ? "Retry the pending message before changing owner" : busy ? `${busy[1].owner} is working on it` : "Change owner", entries: [
      { label: "No owner", current: !w.owner, run: () => edit(id, { owner: "" }) },
      { label: "You", current: w.owner === PERSON, run: () => edit(id, { owner: PERSON }) },
      ...panel.agents.map(agent => ({ label: agent.title || agent.name, sub: clip(agent.role, 40), current: w.owner === agent.name, run: () => edit(id, { owner: agent.name }) })),
    ] })));
    redraw(duePart, [w.due, dayFrom(0)], () => {
      const due = ticketProperty(ark, { label: "Due", value: w.due ? dueWords(w.due) : "No due date", mark: icon("schedule"), entries: [
        { label: "No due date", current: !w.due, run: () => edit(id, { due: "" }) },
        ...[["Today", 0], ["Tomorrow", 1], ["In a week", 7]].map(([label, days]) => ({ label, sub: dueWords(dayFrom(days), true), current: w.due === dayFrom(days), run: () => edit(id, { due: dayFrom(days) }) })),
        { label: "Pick a date", run: () => setTimeout(() => {
          const input = h("input.sched-input", { type: "date", value: readDue(w.due)?.day || dayFrom(0), "aria-label": "Due date" });
          const menu = ark.popover(due.firstElementChild, [input], { end: true });
          input.onkeydown = (e) => { if (e.key === "Enter" && input.value) { menu.close(); edit(id, { due: input.value }); } };
          input.onblur = () => { if (input.value && input.value !== (readDue(w.due)?.day || dayFrom(0))) edit(id, { due: input.value }); };
          input.focus();
        }) },
      ] });
      duePart.append(due);
    });
    redraw(busyPart, busy && [busy[0], busy[1].state, busy[1].waits, running(w)], () => {
      if (busy) {
        const [tid, t] = busy;
        busyPart.append(h("span.bd-p-busy", running(w) ? h("span.bd-live") : null, t.waits || (t.state === "running" ? "Working" : t.state === "waiting" ? "Waiting on its helpers" : "Queued")),
          h("button.btn.ghost.small", { type: "button", onclick: () => ark.call("cancel_task", { task: tid }).catch((e) => ark.toast(e.message)) }, "Stop"));
      }
    });

    redraw(blocked, [w.state, w.blocked, asking(w) && ownerName(w.owner)], () => {
      blocked.hidden = !(w.blocked && w.state !== "done") && !asking(w);
      if (asking(w)) blocked.append(h("div.bd-p-ask", icon("alert"), h("span", `${ownerName(w.owner)} is waiting for your answer`)));
      if (w.blocked && w.state !== "done") {
        blocked.append(h("div.bd-p-why", h("span", w.blocked),
          h("button.bd-p-x", { type: "button", title: "Not blocked", "aria-label": "Not blocked", onclick: () => edit(id, { blocked: "" }) }, icon("x"))));
      }
    });

    // The work done on it: each task, its answer and what it made.
    const runs = [...(w.tasks || [])].reverse().map((t) => [t, task(t)]).filter(([, t]) => t);
    const shown = runs.map(([tid, t]) => [tid, t.owner, ownerName(t.owner), agentOf(t.owner)?.look, viewOf(t), t.state, t.result, t.error, t.outputs, t.finished_ms && ago(t.finished_ms)]);
    redraw(work, shown, () => {
      work.hidden = !runs.length;
      for (const [tid, t] of runs) {
        const said = t.result || t.error || "";
        // The answer as the conversation shows it; a long one opens on a click.
        const body = h("div.bd-p-said.prose", { title: tid, html: markdown(said) });
        if (said.length > 280 && !opened.has(tid)) {
          body.classList.add("more");
          body.onclick = () => { body.classList.remove("more"); opened.add(tid); };
        }
        work.append(h("div.bd-p-run", { "data-tone": viewOf(t).tone },
          h("div.bd-p-run-head", avatar(t.owner, 18), h("span", ownerName(t.owner)), h("span.bd-p-state", viewOf(t).word || t.state), t.finished_ms ? h("span.bd-p-ago", ago(t.finished_ms)) : null),
          said ? body : null,
          (t.outputs || []).length ? h("div.bd-p-files", t.outputs.map((a) =>
            h("button.bd-p-file", { type: "button", title: a.name, onclick: () => ark.openArtifact(a.id) }, icon("file"), clip(a.name, 32)))) : null));
      }
    });

    const chatAt = destination(w, latestRun(w, task));
    const draftKey = `${ark.location?.runtime || ""}:${ark.location?.project || w.project}:${w.id}`;
    const draft = ticketDrafts.get(draftKey) || { text: "", attempt: null, receipt: null, sending: false };
    ticketDrafts.set(draftKey, draft);
    redraw(chat, [w.id, w.project, w.owner, w.title, chatAt, draft.sending, !!draft.attempt], () => {
      const message = h("textarea.bd-p-message", { rows: 1, "aria-label": "Message", placeholder: "Message…", oninput: event => { draft.text = event.target.value; fitMessage(); send.disabled = unavailable || !draft.text.trim(); } });
      message.value = draft.text;
      const send = h("button.btn.ghost", { type: "submit", "aria-label": "Send message", title: "Send message" }, icon("arrow-up"));
      const form = h("form.bd-p-chat-compose", message, send);
      const unavailable = draft.sending;
      send.disabled = unavailable || !draft.text.trim();
      message.addEventListener("keydown", event => {
        if (event.key === "Enter" && !event.shiftKey && !event.isComposing) { event.preventDefault(); form.requestSubmit(); }
      });
      const fitMessage = autosize(message);
      if (draft.attempt) { message.readOnly = true; send.setAttribute("aria-label", "Retry sending"); send.title = "Retry sending"; }
      form.onsubmit = async event => {
        event.preventDefault();
        const text = message.value.trim();
        if (!text || send.disabled) return;
        if (draft.attempt && text !== draft.attempt.task.objective) { shell.status.textContent = "Retry the pending message before changing it"; return; }
        send.disabled = true; draft.sending = true;
        draw();
        try {
          if (!draft.attempt) {
            const selected = await ark.call("work_get", { work: w.id, receipt: null });
            const target = w.owner && w.owner !== PERSON ? { kind: "agent", name: w.owner } : null;
            const compatible = target && selected.item.target?.kind === "agent" && selected.item.target.name === target.name;
            const request = crypto.randomUUID();
            draft.attempt = { request_id: request, receipt: compatible ? selected.active_receipt || null : null, target, task: { objective: text, item: w.id } };
            if (!target) draft.creation = { request_id: request, spec: { name: `agent-${request.slice(0, 8)}`, role: w.title.slice(0, 500), allow_mutate: true } };
          }
          if (!draft.attempt.target) {
            const agent = await ark.call("create_agent", draft.creation);
            await ark.call("board_change", { item: w.id, change: { owner: agent.name } });
            draft.attempt.target = { kind: "agent", name: agent.name };
          }
          draft.receipt ||= await ark.call("work_admit", draft.attempt);
          const executed = await ark.call("work_execute", { receipt: draft.receipt.id });
          ticketDrafts.delete(draftKey);
          if (alive) await ark.openAgentChat(draft.attempt.target.name, { project: w.project, fallback: executed.conversation || draft.receipt.conversation });
        } catch (error) { shell.status.textContent = error.message; }
        finally { draft.sending = false; if (alive) draw(); }
      };
      if (chatAt.to !== "details") chat.append(h("button.bd-p-chat-open", { type: "button", onclick: () => goToChat(ark, chatAt, { project: w.project }) }, icon("chat"), h("span", "Conversation")));
      chat.append(form);
      if (focusedMessage) { message.focus({ preventScroll: true }); message.setSelectionRange(...messageSelection); }
    });

    const steps = onceEach(w.log || []).reverse().map((s) => [s.by === PERSON || s.by === "chat" ? byName(s.by) : ownerName(s.by), stepWords(s, ownerName), s.at_ms]);
    redraw(history, steps, () => history.append(h("summary", `History · ${steps.length}`),
      steps.map(([by, words, at]) => h("div.bd-p-step", h("span.bd-p-by", by), h("span", words), h("span.bd-p-ago", stepTime(at))))));
  }

  const sync = () => {
    generation++;
    panel.items = store.items;
    panel.tasks = store.tasks;
    panel.agents = store.agents;
    draw();
  };
  store.listeners.add(sync);
  const off = ark.on("ark:orch", () => loadPanel());
  draw();
  loadPanel();
  return {
    update(p) {
      if (p?.id && p.id !== id) {
        id = p.id;
        editing = null;
        opened.clear();
        drawn.clear();
        draw();
      }
    },
    refresh: () => loadPanel(),
    focus: () => {
      const w = item(id);
      return w ? { surface: { kind_tag: "board", title: w.title, locator: w.id } } : null;
    },
    dispose() {
      alive = false;
      generation++;
      store.listeners.delete(sync);
      resized.disconnect();
      off?.();
    },
  };
}
