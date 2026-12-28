// Plan: the person's tasks, what runs on a schedule and their connected calendar, in one place.
// The same tasks show as a list, a board, or on the week and the month. One form makes and
// changes them; dragging one onto a day, a column or an agent changes that alone.
//
// A folder or computer that cannot be read is not the person's to fix: what it last said stays,
// and it is asked again until it answers. Only this computer's own folders, still failing after
// a few tries, are named with Try again.

import { h, clear, agentFace } from "./dom.js";
import { emptyState } from "./empty.js";
import { calendarView } from "./calendar.js";
import { openOutside } from "./links.js";
import { dateInZone, joinCalendars, minuteOfDay, startOfDate } from "./calendar-data.js";
import { dayFrom, readDue, writeDue } from "./due.js";
import { scheduleTone, viewOf } from "./state.js";
import { firstHour, taskCard, taskForm, taskRow, timeFields, STATES } from "./task-form.js";

// Minutes a run may work: up to what an unattended run may have (ADR 0154).
const LIMITS = [15, 30, 60, 90];
// Same as UNATTENDED_MINUTES in crates/ark-orchestrate/src/spec.rs: keep the two equal.
const CEILING = 90;
// Deletes still in their Undo time, or whose window closed before the host heard: sent again at
// the next load so a deleted schedule never comes back paused.
const PENDING = "ark.schedules.deleting";
const UNDO_MS = 6000;
const VIEW = "ark.plan.view";
const VIEWS = [["list", "List"], ["board", "Board"], ["day", "Day"], ["week", "Week"], ["month", "Month"]];
const CALENDAR = ["month", "week", "day"];
const DONE_SHOWN = 8;
// What each computer last said, so its schedules show while it is away.
const LAST = "ark.schedules.last";
const TRIES_BEFORE_WORDS = 3;
const RANGES_KEPT = 12;
const DAY_MS = 86400000;
// Deletes inside their Undo time in this window: not sent yet.
const undoing = new Set();

const pending = () => { try { return JSON.parse(localStorage.getItem(PENDING) || "[]"); } catch { return []; } };
const savePending = (list) => localStorage.setItem(PENDING, JSON.stringify(list));
const readLast = () => { try { return JSON.parse(localStorage.getItem(LAST) || "{}"); } catch { return {}; } };
const sameRow = (a, b) => a.runtime === b.runtime && a.project === b.project && a.id === b.id;

/// The form's time from a schedule's `when`: a time of day (every day, weekdays or days), a
/// repeat, or once on a date. Anything else (a cron line) has no shape here.
export function formWhen(when) {
  if (!when) return { kind: "daily", at: "09:00", days: [] };
  if (when.cron) return null;
  if (when.every_minutes) return { kind: "every", every: when.every_minutes };
  if (when.date) return { kind: "once", date: when.date, at: when.at || "09:00" };
  if (when.at) return { kind: "daily", at: when.at, days: when.days || [] };
  return null;
}

/// The `when` a form's time is written as, in the person's zone.
export function writeWhen(form, tz) {
  if (form.kind === "every") return { every_minutes: form.every, tz };
  if (form.kind === "once") return { at: form.at, date: form.date, once: true, tz };
  return { at: form.at, days: form.days, tz };
}

/// Running or waiting first, then the soonest next run, paused last.
export function order(rows) {
  const rank = (r) => (viewOf(r).working || viewOf(r).needs_you) ? 0 : r.paused ? 2 : 1;
  return [...rows].sort((a, b) => rank(a) - rank(b) || (a.next_ms ?? Infinity) - (b.next_ms ?? Infinity) || a.objective.localeCompare(b.objective));
}

export function registerPlan(ark, deps) {
  void flushPending(ark, deps);
  ark.view({ id: "plan", title: "Plan", icon: "board", nav: "Plan", when: () => deps.hasAgents(), render: (el, params) => plan(el, ark, deps, params) });
}

function plan(el, ark, deps, params) {
  const store = deps.store;
  el.classList.add("schedules", "plan-view");
  const tz = Intl.DateTimeFormat().resolvedOptions().timeZone;
  const list = h("div.sched-list", { role: "list", "aria-label": "Plan" });
  const lanes = h("div.plan-lanes", { hidden: true });
  const tray = h("aside.plan-tray", { "aria-label": "No time yet", hidden: true });
  const add = h("button.btn.primary.small", { type: "button" }, "New");
  // With nothing to list, the action lives in the empty state and the header has none. A folder
  // that did not answer is not "nothing": the header stays, so a person can still create.
  const stage = () => emptyState({ pose: "organizes", line: downPlaces.size ? "Nothing planned on this computer" : "Nothing planned", action: { label: "New task", run: () => create() } });
  const actionNow = () => list.querySelector(".empty-action") || add;
  const nav = h("div.sched-nav");
  const connect = h("button.btn.ghost.small", { type: "button", hidden: true });
  const views = h("div.segs", { role: "group", "aria-label": "View" }, VIEWS.map(([id, label]) => h("button.seg", { type: "button", "data-shows": id, onclick: () => setView(id) }, label)));
  const panel = h("div.sched-panel", { hidden: true });
  const board = h("div.sched-calendar", { hidden: true });
  const body = h("div.plan-body", list, lanes, board, tray, panel);
  el.append(h("div.sched-head", nav, connect, views, add), body);
  const starts = new Map();
  let rows = [], agents = [], down = new Set(), downPlaces = new Set(), open = null, loaded = false, alive = true, gen = 0;
  let view = "list", calendar = null, folders = false, shown = null, opener = null, painted = "[]", fails = 0, retry = null;
  const ranges = new Map(), last = new Map(Object.entries(readLast()[deps.runtime()] || {}));
  const noteStarts = (list) => { for (const s of list) if (s.item) starts.set(s.id, s.item); };

  // New makes a schedule for an agent of this computer: the far computer has no call to make one.
  const own = () => agents.filter((a) => !a.place);
  const call = (project, kind, input, place) => deps.folder(project, OPS[kind], input, place);

  /// The latest load wins; on the first one, rows appear as each folder answers.
  async function load() {
    const mine = ++gen;
    const hidden = new Set(ark.hiddenFolders());
    const all = await deps.loadAgents();
    if (mine !== gen) return;
    const everyone = all.filter((a) => !a.program && !hidden.has(a.project));
    agents = everyone.filter(deps.scopeFilter ? deps.scopeFilter() : () => true);
    const folders = [...new Set(agents.filter((a) => !a.place).map((a) => a.project))];
    // An agent on another computer keeps its schedules there: read through this computer, one ask per folder and computer.
    const far = [...new Map(agents.filter((a) => a.place && a.session).map((a) => [`${a.project}\n${a.place}`, a])).values()];
    const next = [], gone = new Set(), goneFar = new Set();
    // A top folder holds agents of other projects too (their own folders): theirs stay out.
    const elsewhere = (s) => everyone.some((a) => a.project === s.project && a.name === s.agent) && !agents.some((a) => a.project === s.project && a.name === s.agent);
    const said = (key, got) => { last.set(key, got); noteStarts(got); next.push(...got); };
    // What a source said before, for one that does not answer now.
    const before = (key) => next.push(...(last.get(key) || []).map((s) => ({ ...s, away: true })));
    const kept = (s) => !s.item && !undoing.has(s.id) && !pending().some((p) => p.id === s.id) && !elsewhere(s);
    const early = () => { if (alive && !loaded && mine === gen && !open && next.length) { rows = order(next.filter(kept)); redraw(); } };
    await Promise.all([
      ...folders.map(async (project) => {
        try {
          const got = await call(project, "schedules", {});
          said(sourceKey(project), got.map((s) => ({ ...s, project, look: agents.find((a) => a.project === project && a.name === s.agent)?.look || "" })));
        } catch { gone.add(project); before(sourceKey(project)); }
        early();
      }),
      ...far.map(async (a) => {
        const key = sourceKey(a.project, a.place);
        if (a.online === false) { goneFar.add(a.place); before(key); return; }
        try {
          const got = await call(a.project, "schedules", {}, a.place);
          said(key, got.map((s) => ({ ...s, project: a.project, place: a.place, look: agents.find((x) => x.project === a.project && x.name === s.agent)?.look || "" })));
        } catch { goneFar.add(a.place); before(key); }
        early();
      }),
    ]);
    if (!alive || mine !== gen) return;
    rows = order(next.filter(kept)); down = gone; downPlaces = goneFar; loaded = true;
    const known = new Set([...folders.map((project) => sourceKey(project)), ...far.map((a) => sourceKey(a.project, a.place))]);
    for (const key of last.keys()) if (!known.has(key)) last.delete(key);
    try { localStorage.setItem(LAST, JSON.stringify({ ...readLast(), [deps.runtime()]: Object.fromEntries(last) })); } catch { localStorage.removeItem(LAST); }
    fails = gone.size || goneFar.size ? fails + 1 : 0;
    again();
    redraw();
    void loadCalendar();
  }

  /// Asks again while something did not answer, further apart each time. An open editor is
  /// left alone: nothing redraws under the person's words.
  function again() {
    clearTimeout(retry);
    if (!fails || !alive) return;
    retry = setTimeout(() => {
      if (!alive || el.hidden) return;
      if (open || document.hidden) again(); else void refresh();
    }, Math.min(60000, 500 * 2 ** fails));
  }

  // ---- calendar ------------------------------------------------------------------------------

  function setView(next) {
    view = VIEWS.some(([id]) => id === next) ? next : "list";
    localStorage.setItem(VIEW, view);
    const onCalendar = CALENDAR.includes(view);
    el.dataset.shows = onCalendar ? "calendar" : view;
    for (const b of views.children) b.setAttribute("aria-pressed", String(b.dataset.shows === view));
    list.hidden = view !== "list"; lanes.hidden = view !== "board"; board.hidden = !onCalendar; nav.hidden = !onCalendar;
    open = null;
    if (onCalendar && !calendar) {
      calendar = calendarView(board, { data: joinCalendars([], tz, "Plan") }, "", {
        head: nav, mode: view, range: (from, to) => { shown = { from, to }; queueMicrotask(() => void loadCalendar()); },
        onMode: (mode) => { if (mode !== view) setView(mode); },
        select: (event, button) => { opener = button; pick(event); },
        slot: (date, at) => create({ date, at }),
        face: (event) => event.agent ? agentFace(event.agent, 16, lookOf(event)) : null,
        drag: (event) => { const task = taskOf(event); return task && !task.place ? { target: dropTarget, drop: (to) => void moved(task, to) } : null; },
      });
    } else if (onCalendar) calendar.setMode(view);
    redraw();
  }

  // ---- tasks ---------------------------------------------------------------------------------

  const taskById = (id) => store.items().find((w) => w.id === id);
  /// The task an event on the calendar is: its day or time, or the start an agent makes of it.
  const taskOf = (event) => event.delivery === "deadline" ? taskById(event.source_record)
    : event.delivery === "agent_run" ? taskById(starts.get(event.source_record)) : null;

  /// Where a dragged task may land: a day (and an hour of it), a column, an agent, or no date.
  function dropTarget(under, point) {
    const agent = deps.agentAt?.(under);
    if (agent) return { element: agent.element, value: { agent: agent.agent } };
    if (!el.contains(under)) return null;
    const lane = under.closest(".plan-lane[data-state]");
    if (lane) return lane.dataset.state === "ask" ? null : { element: lane, value: { state: lane.dataset.state } };
    if (under.closest(".plan-tray")) return { element: tray, value: { day: null } };
    const day = under.closest("[data-date]");
    if (!day) return null;
    const box = day.getBoundingClientRect();
    const minutes = day.closest(".cal-hours") ? Math.max(0, Math.min(1410, Math.floor((point.y - box.top) / box.height * 48) * 30)) : null;
    return { element: day, value: { day: day.dataset.date, at: minutes == null ? null : `${String(Math.floor(minutes / 60)).padStart(2, "0")}:${String(minutes % 60).padStart(2, "0")}` } };
  }

  async function moved(task, to) {
    if (to.agent) {
      if (to.agent.project !== task.project || to.agent.place) return ark.toast(`${to.agent.title || to.agent.name} works in another project.`);
      if (await store.give(task, to.agent)) ark.toast(`${to.agent.title || to.agent.name} has it`);
      return void loadCalendar();
    }
    const change = {};
    if (to.state) {
      if (to.state === task.state) return;
      change.state = to.state;
    } else {
      const owned = task.owner && store.agent(task.project, task.owner);
      const at = to.day && (to.at || readDue(task.due)?.at || (owned ? firstHour(to.day) : null));
      change.due = writeDue(to.day, at);
      if (change.due === (task.due || "")) return;
    }
    const before = to.state ? { state: task.state } : { due: task.due || "" };
    if (!await store.change(task, change)) return;
    void loadCalendar();
    ark.toast("Moved", { action: { label: "Undo", run: () => void store.change(task, before).then(loadCalendar) } });
  }

  const dropping = { target: dropTarget, on: (task, to) => void moved(task, to) };
  const openTask = (task) => { opener = document.activeElement; open = { task }; draw(); if (!task.place) focusWords(); };

  /// The list by when: today and late, next, no date, what repeats, and the latest done.
  function groups() {
    const all = store.items(), today = dayFrom(0);
    const left = all.filter((w) => w.state !== "done");
    const day = (w) => readDue(w.due)?.day;
    const soonest = (a, b) => readDue(a.due).ms - readDue(b.due).ms;
    const row = (task) => taskRow({ store, ark, task, open: openTask, drop: dropping });
    const early = left.filter((w) => w.status === "ask" || w.status === "doing" && !day(w) || day(w) && day(w) <= today);
    const rest = left.filter((w) => !early.includes(w));
    return [
      ["Today", early.sort((a, b) => (b.status === "ask") - (a.status === "ask") || (readDue(a.due)?.ms ?? 0) - (readDue(b.due)?.ms ?? 0)), row],
      ["Next", rest.filter(day).sort(soonest), row],
      ["No date", rest.filter((w) => !day(w)), row],
      ["Scheduled", rows, (r) => rowOrForm(r)],
      ["Done", all.filter((w) => w.state === "done").sort((a, b) => (b.done_ms || 0) - (a.done_ms || 0)).slice(0, DONE_SHOWN), row],
    ].filter(([, list]) => list.length);
  }

  function drawLanes() {
    const all = store.items();
    const scroll = [...lanes.querySelectorAll(".plan-cards")].map((x) => x.scrollTop);
    const focused = lanes.contains(document.activeElement) ? document.activeElement.dataset.id : null;
    clear(lanes);
    for (const [state, label] of STATES) {
      const cards = all.filter((w) => w.status === state);
      if (state === "done") cards.sort((a, b) => (b.done_ms || 0) - (a.done_ms || 0));
      lanes.append(h("section.plan-lane", { "data-state": state, "aria-label": label }, h("h2", h("span.task-glyph", { "data-status": state, "aria-hidden": "true" }), label, h("span.plan-count", cards.length || "")),
        h("div.plan-cards", cards.slice(0, state === "done" ? DONE_SHOWN * 2 : 200).map((task) => taskCard({ store, task, open: openTask, drop: dropping })))));
    }
    lanes.querySelectorAll(".plan-cards").forEach((x, i) => { x.scrollTop = scroll[i] || 0; });
    if (focused) lanes.querySelector(`[data-id="${CSS.escape(focused)}"]`)?.focus({ preventScroll: true });
  }

  function drawTray() {
    const waiting = view === "week" ? store.items().filter((w) => w.state !== "done" && !readDue(w.due)?.at && w.status !== "doing") : [];
    tray.hidden = view !== "week" || !waiting.length;
    clear(tray);
    if (!tray.hidden) tray.append(h("h2", "No time yet"), ...waiting.map((task) => taskCard({ store, task, open: openTask, drop: dropping })));
  }

  const lookOf = (event) => agents.find((a) => a.name === event.agent && a.project === event.origin?.project)?.look || "";

  /// A source's events in a range. One with too many for one answer is asked in halves.
  async function eventsOf(read, from, to) {
    try { return (await read(from, to)).events || []; } catch (error) {
      if (!/shorter period/i.test(error?.message || "") || to - from <= DAY_MS) throw error;
      const middle = from + Math.floor((to - from) / 2);
      return (await Promise.all([eventsOf(read, from, middle), eventsOf(read, middle, to)])).flat();
    }
  }

  async function loadCalendar() {
    if (!calendar || !shown || !loaded) return;
    const id = `${shown.from}:${shown.to}`;
    const got = ranges.get(id) || new Map();
    ranges.delete(id); ranges.set(id, got);
    if (ranges.size > RANGES_KEPT) ranges.delete(ranges.keys().next().value);
    const current = () => alive && shown && `${shown.from}:${shown.to}` === id;
    const from = startOfDate(shown.from, tz), to = startOfDate(shown.to, tz);
    const sources = [...new Map(agents.map((a) => [sourceKey(a.project, a.place), { project: a.project, place: a.place }])).values()];
    const wanted = new Set(sources.map((s) => sourceKey(s.project, s.place)));
    const paint = () => {
      if (!current()) return;
      // A source not read for these dates yet shows what the dates before them had of it.
      const known = new Map([...ranges.values()].flatMap((range) => range === got ? [] : [...range]).map(([key, part]) => [key, part]));
      const parts = ["connected", ...wanted].map((key) => got.get(key) || known.get(key)).filter(Boolean);
      const data = joinCalendars(parts, tz, "Plan");
      data.events = data.events.filter((e) => !undoing.has(e.source_record) && !pending().some((p) => p.id === e.source_record)
        && (!e.agent || !e.origin?.project || agents.some((a) => a.project === e.origin.project && a.name === e.agent)));
      // Each source paints as it answers: the same events are not drawn again under a click.
      const drawn = JSON.stringify(data.events);
      if (drawn === painted) return;
      painted = drawn;
      calendar.update({ data });
    };
    paint();
    const ask = async (key, origin, read) => {
      try { got.set(key, { origin, value: { events: await eventsOf(read, from, to) } }); } catch { return; }
      paint();
    };
    await Promise.all([
      ...sources.filter((s) => !s.place || !downPlaces.has(s.place)).map((s) => ask(sourceKey(s.project, s.place), s,
        (from_ms, to_ms) => call(s.project, "calendar", { from_ms, to_ms, timezone: tz }, s.place))),
      ask("connected", {}, async (a, b) => {
        const answer = await ark.call("calendar_events", { from: new Date(a).toISOString(), to: new Date(b).toISOString() });
        connect.hidden = answer.state !== "connect";
        connect.textContent = `Connect ${answer.provider || ""} Calendar`;
        connect.onclick = () => void signIn(answer.capability);
        return answer;
      }),
    ]);
  }

  async function signIn(capability) {
    connect.disabled = true;
    try {
      const { url } = await ark.call("capability_connect", { id: capability });
      openOutside(url);
    } catch {
      ark.toast("The sign-in page did not open. Try again.");
    } finally { connect.disabled = false; }
  }
  // Back from the sign-in page, or from the calendar app: read it again.
  const onFocus = () => { if (view !== "list" && !el.hidden && !open) void loadCalendar(); };
  window.addEventListener("focus", onFocus);

  function pick(event) {
    const task = taskOf(event);
    if (task) { open = { task }; draw(); if (!task.place) focusWords(); return; }
    const row = event.delivery === "agent_run" && rows.find((r) => r.id === event.source_record && r.project === event.origin.project);
    open = row ? editing(row) : { event };
    draw();
    panel.querySelector("button, textarea")?.focus();
  }

  /// What is not a schedule: when it is, and the one thing to do with it.
  function card(event) {
    const ahead = event.all_day ? event.end > today() : event.start_ms > Date.now();
    const date = event.all_day ? (event.start > today() ? event.start : today()) : dateInZone(event.start_ms, tz);
    const minutes = event.all_day ? 9 * 60 : minuteOfDay(event.start_ms, tz);
    const at = `${String(Math.floor(minutes / 60)).padStart(2, "0")}:${String(minutes % 60).padStart(2, "0")}`;
    const agent = event.agent && agents.find((a) => a.name === event.agent && a.project === event.origin?.project);
    const action = event.delivery === "event"
      ? ahead && own().length ? ["Ask an agent", () => create({ date, at, words: `Prepare for "${event.title}"` })] : null
            : agent ? ["Open chat", () => void ark.openAgentChat(agent.name, { project: agent.project, ...(agent.place ? { session: agent.session } : {}) })] : null;
    const box = h("div.sched-form.sched-event", { role: "group", "aria-label": event.title },
      event.agent ? h("div.sched-who", agentFace(event.agent, 28, lookOf(event)), h("span", event.agent)) : null,
      h("p.sched-title", event.title),
      h("p.sched-says", calendar.when(event)),
      event.place ? h("p.sched-says", event.place) : null,
      h("div.sched-actions", h("div.sched-left"), h("div.sched-right",
        h("button.btn.ghost.small", { type: "button", onclick: leave }, "Close"),
        action ? h("button.btn.primary.small", { type: "button", onclick: action[1] }, action[0]) : null)));
    box.onkeydown = (e) => { if (e.key === "Escape") { e.preventDefault(); leave(); } };
    return box;
  }

  function leave() {
    const id = open?.row?.id;
    open = null; draw();
    if (view !== "list") (opener?.isConnected ? opener : nav.querySelector("h2") || add)?.focus();
    else (list.querySelector(`[data-id="${CSS.escape(id || "")}"]`) || actionNow()).focus();
  }

  const editing = (r) => ({
    row: { ...r, runtime: deps.runtime() }, words: r.objective, time: r.place ? null : formWhen(r.when),
    known: agents.some((a) => a.project === r.project && a.name === r.agent),
  });
  /// Whether this window may pause, run or delete it: its computer answers and lets it.
  const acts = (r) => !r.away && !r.read_only;

  function focusRow(id) {
    if (view !== "list") return;
    (list.querySelector(`.sched-row[data-id="${CSS.escape(id || "")}"], [data-id="${CSS.escape(id || "")}"] .task-open`) || actionNow()).focus();
  }

  /// The form of what is open. A new task's words are kept while the list changes behind it.
  let made = null;
  function openForm() {
    if (open.event) return card(open.event);
    if (open.row) return form(open);
    const task = open.task && taskById(open.task.id);
    if (open.task && !task) return null;
    if (made?.of !== open) made = { of: open, element: taskForm({ store, ark, task, start: open.start, repeat, leave: (kept) => { const id = kept?.id || open?.task?.id; open = null; draw(); if (kept) void loadCalendar(); focusRow(id); } }) };
    return made.element;
  }

  function draw(note) {
    const inside = panel.contains(document.activeElement);
    const inList = view === "list" && open && !open.event;
    const element = open ? openForm() : null;
    if (open && !element) open = null;
    panel.hidden = !open || inList;
    if (panel.hidden) clear(panel); else if (panel.firstChild !== element) { clear(panel); panel.append(element); }
    const bare = view === "list" && loaded && store.loaded && !note && !open && !down.size && !groups().length;
    add.hidden = bare;
    if (view === "board") drawLanes();
    drawTray();
    if (inside && !panel.contains(document.activeElement)) panel.querySelector("textarea, button")?.focus();
    if (view !== "list") return;
    connect.hidden = true;
    const focused = list.contains(document.activeElement) ? document.activeElement : null;
    if (bare) {
      if (!list.querySelector(":scope > .empty") || list.children.length > 1) { clear(list); list.append(stage()); }
      return;
    }
    const next = [];
    if (open?.isNew) next.push(element);
    if (note) next.push(h("p.sched-none", { role: "status" }, note));
    const shown = groups();
    for (const [label, items, drawn] of shown) {
      next.push(h("h2.plan-group", label));
      for (const item of items) next.push(open?.task?.id === item.id ? element : drawn(item));
    }
    // Asking again did not help: a folder of this computer is named, never shown as empty.
    if (down.size && fails >= TRIES_BEFORE_WORDS) {
      const names = [...down].map((p) => agents.find((a) => a.project === p)?.project_name || "A project");
      const retry = h("button.btn.ghost.small", { type: "button", onclick: () => void refresh() }, "Try again");
      next.push(h("p.sched-none.sched-down", { role: "status" }, `${names.join(", ")} could not be read.`, retry));
    }
    const id = focused?.closest("[data-id]")?.dataset.id, part = focused?.className.split(" ")[0];
    const sel = focused && "selectionStart" in focused && focused.selectionStart != null ? [focused.selectionStart, focused.selectionEnd] : null;
    // A schedule's form is made again on every draw: the field in use is found by its place in it.
    const fields = (root) => [...root?.querySelectorAll(".sched-form :is(textarea, input, select, button)") ?? []];
    const field = fields(list).indexOf(focused);
    list.replaceChildren(...next);
    const again = field < 0 ? null : fields(list)[field];
    if (focused?.isConnected) { focused.focus({ preventScroll: true }); if (sel) focused.setSelectionRange(...sel); }
    else if (again && again.className === focused.className && again.textContent === focused.textContent) { again.focus({ preventScroll: true }); if (sel) again.setSelectionRange(...sel); }
    else if (id) list.querySelector(`[data-id="${CSS.escape(id)}"]${part && part !== "sched-row" ? ` .${part}` : ""}`)?.focus({ preventScroll: true });
  }

  /// Draws what changed behind the person, never under a press: the click would be lost.
  let held;
  function redraw() {
    clearTimeout(held);
    if (!alive) return;
    if (el.matches(":active")) held = setTimeout(redraw, 80); else draw();
  }

  const rowOrForm = (r) => open?.row && sameRow(open.row, { ...r, runtime: deps.runtime() }) ? openForm() : row(r);

  /// A task that repeats is a schedule of its agent.
  async function repeat(agent, words, time) {
    const before = new Set(rows.map((r) => r.id));
    try {
      const got = await call(agent.project, "schedule_set", { agent: agent.name, objective: words, when: writeWhen(time, tz) });
      await refresh();
      return got;
    } catch (error) {
      // The answer may be lost after it was made: the list says, never a second one.
      await load().catch(() => {});
      const found = rows.find((r) => !before.has(r.id) && r.project === agent.project && r.agent === agent.name && r.objective === words);
      if (found) return found;
      throw new Error(`${refusal(error).replace(/\.$/, "")}.`);
    }
  }

  function row(r) {
    const known = agents.some((a) => a.project === r.project && a.name === r.agent);
    const state = !known ? "its agent was deleted" : r.away ? r.place : r.paused ? "paused" : r.status;
    const tone = scheduleTone(r);
    const b = h(`button.sched-row${r.paused || r.away || !known ? ".dim" : ""}`, { type: "button", role: "listitem", "data-id": r.id },
      h("span.sched-face", agentFace(r.agent, 24, r.look)),
      h("span.sched-main",
        h("span.sched-what", r.objective),
        h(`span.sched-when${tone ? `.${tone}` : ""}`, [r.says, state, known && !r.away && r.last_run?.says !== state ? r.last_run?.says : ""].filter(Boolean).join(" · "))));
    b.onclick = () => { open = editing(r); draw(); if (!r.place && !r.away) focusWords(); };
    b.onkeydown = (e) => {
      if ((e.key === "Delete" || e.key === "Backspace") && acts(r)) { e.preventDefault(); void remove(r); }
    };
    return b;
  }

  function focusWords() { requestAnimationFrame(() => el.querySelector(".sched-form textarea")?.focus()); }

  function form(f) {
    const r = f.row;
    const box = h("div.sched-form", { role: "listitem" });
    const why = h("p.sched-why", { role: "status" }, f.why || "");
    const words = h("textarea.sched-words", { rows: 2, placeholder: "What should it do?", "aria-label": "What it does" });
    words.value = f.words || "";
    // A schedule of an agent on another computer is not changed from here: it pauses, runs and deletes.
    const far = !!r && (!!r.place || !!r.away);
    words.readOnly = far;
    words.oninput = () => { f.words = words.value; save.disabled = !ready(); };
    const head = [h("div.sched-who", agentFace(r.agent, 28, r.look), h("span", r.agent))];
    const save = h("button.btn.primary.small", { type: "button" }, "Save");
    const ready = () => !f.saving && words.value.trim();
    save.disabled = !ready();
    save.onclick = () => void submit(f, save, why);
    box.onkeydown = (e) => {
      if (e.key === "Escape") { e.preventDefault(); leave(); }
      if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); if (ready()) void submit(f, save, why); }
    };
    const actions = [];
    const pause = h("button.btn.ghost.small", { type: "button" }, r.paused ? "Resume" : "Pause");
    pause.onclick = () => void act(r, r.paused ? "schedule_resume" : "schedule_pause");
    const run = h("button.btn.ghost.small", { type: "button", disabled: !f.known }, "Run now");
    run.onclick = () => void act(r, "schedule_run");
    const del = h("button.btn.ghost.small.sched-delete", { type: "button" }, "Delete");
    del.onclick = () => void remove(r);
    if (acts(r)) actions.push(pause, run);
    if (r.chat && f.known) {
      const chat = h("button.btn.ghost.small", { type: "button" }, "Open chat");
      const session = r.place ? agents.find((a) => a.project === r.project && a.name === r.agent)?.session : null;
      chat.onclick = () => void ark.openAgentChat(r.agent, { project: r.project, conversation: r.chat, ...(session ? { session } : {}) });
      actions.push(chat);
    }
    if (acts(r)) actions.push(del);
    const cancel = h("button.btn.ghost.small", { type: "button" }, far ? "Close" : "Cancel");
    cancel.onclick = leave;
    box.append(...head, words, time(f), far ? null : limit(f), why, h("div.sched-actions", h("div.sched-left", ...actions), h("div.sched-right", cancel, far ? null : save)));
    return box;
  }

  /// How long one run may work. Left at the ceiling it sends nothing: the schedule keeps what it had.
  function limit(f) {
    if (f.minutes0 === undefined) f.minutes0 = f.minutes = f.row?.max_minutes ?? CEILING;
    const sizes = [...new Set([...LIMITS, f.minutes])].sort((a, b) => a - b);
    const label = (m) => `Up to ${m === 60 ? "1 hour" : `${m} minutes`}`;
    const pick = h("select.sched-input", { "aria-label": "Time limit" }, ...sizes.map((m) => h("option", { value: String(m), selected: m === f.minutes }, label(m))));
    pick.onchange = () => { f.minutes = Number(pick.value); };
    return h("div.sched-time", pick);
  }

  function time(f) {
    if (f.row?.place || f.row?.away) return h("div.sched-time", h("span.sched-says", f.row.says));
    if (!f.time) {
      const change = h("button.link", { type: "button" }, "Change time");
      change.onclick = () => { f.time = { kind: "daily", at: "09:00", days: [] }; draw(); };
      return h("div.sched-time", h("span.sched-says", f.row.says), change);
    }
    return timeFields(f.time, { kinds: [["daily", "Every day"], ["every", "Every"], ["once", "Once"]], changed: () => draw() });
  }

  /// Whether the person changed the time: an edit of the words alone keeps the kept time and
  /// its zone as they are.
  function retimed(f) {
    if (!f.time) return false;
    const before = formWhen(f.row.when);
    return !before || JSON.stringify(writeWhen(f.time, "")) !== JSON.stringify(writeWhen(before, ""));
  }

  async function submit(f, save, why) {
    f.saving = true; save.disabled = true; why.textContent = ""; f.why = "";
    const budget = f.minutes !== f.minutes0 ? { budget: { max_minutes: f.minutes } } : {};
    const input = { schedule: f.row.id, objective: f.words.trim(), ...(retimed(f) ? { when: writeWhen(f.time, f.row.when?.tz || tz) } : {}), ...budget };
    try {
      await call(f.row.project, "schedule_set", input);
    } catch (error) {
      if (!alive) return;
      f.saving = false;
      f.why = refusal(error);
      if (open === f) { draw(); focusWords(); }
      return;
    }
    // Saved: a list that then fails to read says so, not that the save failed.
    open = null;
    await refresh();
    if (!open) focusRow(f.row.id);
  }

  const FAILED = { schedule_pause: "It could not be paused.", schedule_resume: "It could not be resumed.", schedule_run: "It could not be started." };
  async function act(r, kind) {
    try { await call(r.project, kind, { schedule: r.id }, r.place); }
    catch { ark.toast(`${FAILED[kind]} Try again.`); return; }
    open = null;
    await refresh();
    focusRow(r.id);
  }

  async function remove(r) {
    const entry = { runtime: deps.runtime(), project: r.project, id: r.id, ...(r.place ? { place: r.place } : {}) };
    const index = rows.findIndex((x) => x.id === r.id);
    try { if (!r.paused) await call(r.project, "schedule_pause", { schedule: r.id }, r.place); }
    catch { ark.toast("It could not be deleted. Try again."); return; }
    savePending([...pending().filter((p) => !sameRow(p, entry)), entry]);
    undoing.add(r.id);
    rows = rows.filter((x) => x.id !== r.id); open = null; draw(); void loadCalendar();
    (list.querySelectorAll(".sched-row")[Math.min(index, rows.length - 1)] ?? list.querySelector(".empty-action"))?.focus();
    let undone = false;
    const undo = async () => {
      if (undone) return;
      undone = true;
      undoing.delete(r.id);
      savePending(pending().filter((p) => !sameRow(p, entry)));
      if (!r.paused) { try { await call(r.project, "schedule_resume", { schedule: r.id }, r.place); } catch { ark.toast("It is back, but paused. Open it to resume."); } }
      await load();
      focusRow(r.id);
    };
    lastUndo = undo;
    ark.toast("Schedule deleted", { action: { label: "Undo", run: () => void undo() } });
    setTimeout(async () => {
      if (undone) return;
      undone = true;
      undoing.delete(r.id);
      if (lastUndo === undo) lastUndo = null;
      try { await call(r.project, "unschedule", { schedule: r.id }, r.place); savePending(pending().filter((p) => !sameRow(p, entry))); }
      catch { /* kept in the pending list: sent again at the next load */ }
    }, UNDO_MS);
  }

  let lastUndo = null;
  const onKey = (e) => {
    if (el.hidden) return;
    if (e.key === "z" && (e.metaKey || e.ctrlKey) && !e.shiftKey && lastUndo && !(e.target instanceof HTMLTextAreaElement || e.target instanceof HTMLInputElement)) { e.preventDefault(); void lastUndo(); lastUndo = null; }
  };
  const onHide = () => {
    for (const p of pending()) {
      if (p.runtime !== deps.runtime()) continue;
      void call(p.project, "unschedule", { schedule: p.id }, p.place).catch(() => {});
    }
  };
  document.addEventListener("keydown", onKey);
  window.addEventListener("pagehide", onHide);
  // The sidebar's project line picks whose schedules show, as it picks whose agents show.
  const onScope = () => { if (alive) void refresh(); };
  document.addEventListener("ark:scope", onScope);

  list.onkeydown = (e) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const items = [...list.querySelectorAll(".sched-row")];
    const i = items.indexOf(document.activeElement);
    if (i < 0) return;
    e.preventDefault();
    items[Math.max(0, Math.min(items.length - 1, i + (e.key === "ArrowDown" ? 1 : -1)))]?.focus();
  };
  /// `on`: the moment picked on the calendar, `{ date, at, words }`.
  function create(on = null) {
    opener = null;
    const people = store.mine();
    open = { isNew: true, start: { words: on?.words || "", agent: on?.words && people.length === 1 ? people[0] : null, time: on ? { kind: "once", date: on.date, at: on.at } : { kind: "none" } } };
    draw(); focusWords();
  }
  // New on a day ahead means that day.
  add.onclick = () => create(view === "day" && calendar.date() > today() ? { date: calendar.date() } : null);
  store.recall();
  agents = store.mine();
  const kept = [...last.values()].flat();
  noteStarts(kept);
  rows = order(kept.filter((r) => !r.item && !pending().some((p) => p.id === r.id)));
  const offStore = store.on(() => { if (alive && !el.hidden) { redraw(); if (CALENDAR.includes(view)) calendarSoon(); } });
  let calendarTimer;
  const calendarSoon = () => { clearTimeout(calendarTimer); calendarTimer = setTimeout(() => { if (alive && !el.hidden) void loadCalendar(); }, 150); };
  setView(localStorage.getItem(VIEW));

  const refresh = () => { void store.refresh(); return flushPending(ark, deps).then(load).catch(() => { if (alive) draw("Your schedules could not be read. Try again."); }); };
  void refresh();
  /// `{ task }` opens it, `{ new: {…} }` starts one, `{ view }` picks how it shows.
  const take = (p) => {
    if (p?.view) setView(p.view);
    if (p?.new) create(p.new === true ? null : p.new);
    const task = p?.task && taskById(p.task);
    if (task) openTask(task);
  };
  take(params);
  return {
    refresh,
    show: refresh,
    update: take,
    dispose() { alive = false; offStore(); clearTimeout(calendarTimer); clearTimeout(retry); calendar?.dispose(); window.removeEventListener("focus", onFocus); document.removeEventListener("keydown", onKey); window.removeEventListener("pagehide", onHide); document.removeEventListener("ark:scope", onScope); },
  };
}

const sourceKey = (project, place) => `${project}\n${place || ""}`;

/// The window call `folder_schedule` acts on one top folder of this computer (ADR 0151).
const OPS = { schedules: "list", calendar: "calendar", schedule_set: "set", schedule_pause: "pause", schedule_resume: "resume", schedule_run: "run", unschedule: "delete" };

/// The host's own refusals are plain sentences; anything else is a failure to save.
const PLAIN = /^(pick a time|repeat at most|say when|say what|this folder keeps|that chat is not)|has passed; /;
function refusal(error) {
  const text = String(error?.message || "");
  return PLAIN.test(text) ? text[0].toUpperCase() + text.slice(1) : "Not saved. Try again.";
}

/// Sends the deletes still listed (their Undo time ran out in a window that closed) and drops
/// each one the host took, or no longer knows.
async function flushPending(ark, deps) {
  for (const p of pending()) {
    if (p.runtime !== deps.runtime() || undoing.has(p.id)) continue;
    try {
      await deps.folder(p.project, "delete", { schedule: p.id }, p.place);
      savePending(pending().filter((q) => !sameRow(q, p)));
    } catch (error) {
      // Gone already, or its folder is: nothing is left to delete.
      if (/no schedule|no project/i.test(error.message)) savePending(pending().filter((q) => !sameRow(q, p)));
    }
  }
}

function today() {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}
