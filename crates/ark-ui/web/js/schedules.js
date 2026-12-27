// Schedules: every schedule of the folders this computer shows, as one list or on a calendar
// with their runs, the board's due items and the person's connected calendar. A schedule opens
// in the same editor from both: its words and time, pause or resume, run now, delete. New makes
// one for an agent. Runs post into the agent's chat as its next message.
//
// A folder or computer that cannot be read is not the person's to fix: what it last said stays,
// and it is asked again until it answers. Only this computer's own folders, still failing after
// a few tries, are named with Try again.

import { h, clear, agentFace } from "./dom.js";
import { emptyState } from "./empty.js";
import { calendarView } from "./calendar.js";
import { openOutside } from "./links.js";
import { dateInZone, joinCalendars, minuteOfDay, startOfDate } from "./calendar-data.js";

const DAYS = [["mon", "M"], ["tue", "T"], ["wed", "W"], ["thu", "T"], ["fri", "F"], ["sat", "S"], ["sun", "S"]];
// Minutes a run may work: up to what an unattended run may have (ADR 0154).
const LIMITS = [15, 30, 60, 90];
// Same as UNATTENDED_MINUTES in crates/ark-orchestrate/src/spec.rs: keep the two equal.
const CEILING = 90;
const EVERY = [[15, "15 minutes"], [30, "30 minutes"], [60, "hour"], [120, "2 hours"], [180, "3 hours"], [360, "6 hours"], [720, "12 hours"]];
// Deletes still in their Undo time, or whose window closed before the host heard: sent again at
// the next load so a deleted schedule never comes back paused.
const PENDING = "ark.schedules.deleting";
const UNDO_MS = 6000;
const VIEW = "ark.schedules.view";
const VIEWS = [["list", "List"], ["month", "Month"], ["week", "Week"], ["day", "Day"]];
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
  const rank = (r) => (r.state === "running" || r.state === "asking") ? 0 : r.paused ? 2 : 1;
  return [...rows].sort((a, b) => rank(a) - rank(b) || (a.next_ms ?? Infinity) - (b.next_ms ?? Infinity) || a.objective.localeCompare(b.objective));
}

export function registerSchedules(ark, deps) {
  void flushPending(ark, deps);
  ark.view({ id: "schedules", title: "Schedules", icon: "schedule", nav: "Schedules", when: () => deps.hasAgents(), render: (el) => schedules(el, ark, deps) });
}

function schedules(el, ark, deps) {
  el.classList.add("schedules");
  const tz = Intl.DateTimeFormat().resolvedOptions().timeZone;
  const list = h("div.sched-list", { role: "list", "aria-label": "Schedules" });
  const add = h("button.btn.primary.small", { type: "button" }, "New");
  // With nothing to list, the action lives in the empty state and the header has none. A folder
  // that did not answer is not "nothing": the header stays, so a person can still create.
  const nothing = () => downPlaces.size ? "Nothing scheduled on this computer" : "Nothing scheduled";
  const stage = () => own().length
    ? emptyState({ line: nothing(), action: { label: "New schedule", run: () => create() } })
    : emptyState({ pose: "organizes", line: "Make an agent first.", action: { label: "New agent", run: (e) => deps.newAgent?.(e.currentTarget) } });
  const actionNow = () => list.querySelector(".empty-action") || add;
  const nav = h("div.sched-nav");
  const connect = h("button.btn.ghost.small", { type: "button", hidden: true });
  const views = h("div.segs", { role: "group", "aria-label": "View" }, VIEWS.map(([id, label]) => h("button.seg", { type: "button", "data-shows": id, onclick: () => setView(id) }, label)));
  const panel = h("div.sched-panel", { hidden: true });
  const board = h("div.sched-calendar", { hidden: true }, panel);
  el.append(h("div.sched-head", nav, connect, views, add), list, board);
  let rows = [], agents = [], down = new Set(), downPlaces = new Set(), open = null, loaded = false, alive = true, gen = 0;
  let view = "list", calendar = null, shown = null, opener = null, painted = "[]", fails = 0, retry = null;
  const ranges = new Map(), last = new Map(Object.entries(readLast()[deps.runtime()] || {}));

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
    const slow = setTimeout(() => { if (alive && !loaded && mine === gen) draw("Loading"); }, 300);
    // A top folder holds agents of other projects too (their own folders): theirs stay out.
    const elsewhere = (s) => everyone.some((a) => a.project === s.project && a.name === s.agent) && !agents.some((a) => a.project === s.project && a.name === s.agent);
    const said = (key, got) => { last.set(key, got); next.push(...got); };
    // What a source said before, for one that does not answer now.
    const before = (key) => next.push(...(last.get(key) || []).map((s) => ({ ...s, away: true })));
    const kept = (s) => !undoing.has(s.id) && !pending().some((p) => p.id === s.id) && !elsewhere(s);
    const early = () => { if (alive && !loaded && mine === gen && !open && next.length) { clearTimeout(slow); rows = order(next.filter(kept)); draw(); } };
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
    clearTimeout(slow);
    if (!alive || mine !== gen) return;
    rows = order(next.filter(kept)); down = gone; downPlaces = goneFar; loaded = true;
    const away = Object.fromEntries([...last].filter(([key]) => far.some((a) => sourceKey(a.project, a.place) === key)));
    localStorage.setItem(LAST, JSON.stringify({ ...readLast(), [deps.runtime()]: away }));
    fails = gone.size || goneFar.size ? fails + 1 : 0;
    again();
    draw();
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
    const onCalendar = view !== "list";
    el.dataset.shows = onCalendar ? "calendar" : "list";
    for (const b of views.children) b.setAttribute("aria-pressed", String(b.dataset.shows === view));
    list.hidden = onCalendar; board.hidden = !onCalendar; nav.hidden = !onCalendar;
    open = null;
    if (onCalendar && !calendar) {
      calendar = calendarView(board, { data: joinCalendars([], tz, "Schedules") }, "", {
        head: nav, mode: view, range: (from, to) => { shown = { from, to }; queueMicrotask(() => void loadCalendar()); },
        onMode: (mode) => { if (mode !== view) setView(mode); },
        select: (event, button) => { opener = button; pick(event); },
        slot: (date, at) => create({ date, at }),
        face: (event) => event.agent ? agentFace(event.agent, 16, lookOf(event)) : null,
      });
    } else if (onCalendar) calendar.setMode(view);
    draw();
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
      const data = joinCalendars(parts, tz, "Schedules");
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
      : event.delivery === "deadline" ? !event.origin.place && deps.openBoard ? ["Open board", () => void deps.openBoard(event.origin.project)] : null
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
    if (view !== "list") (opener?.isConnected ? opener : nav.querySelector("h2"))?.focus();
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
    requestAnimationFrame(() => (list.querySelector(`.sched-row[data-id="${CSS.escape(id || "")}"]`) || list.querySelector(".sched-row") || actionNow()).focus());
  }

  function draw(note) {
    if (view !== "list") {
      add.hidden = loaded && !own().length;
      clear(panel); panel.hidden = !open;
      if (open) panel.append(open.event ? card(open.event) : form(open));
      return;
    }
    connect.hidden = true;
    const bare = loaded && !note && !rows.length && !open?.isNew && !down.size;
    add.hidden = bare;
    if (bare) {
      const shown = list.querySelector(":scope > .empty");
      const pose = own().length ? null : "organizes";
      if (!shown || shown.getAttribute("data-pose") !== pose || (!pose && shown.querySelector(".empty-line")?.textContent !== nothing()) || list.children.length > 1) { clear(list); list.append(stage()); }
      return;
    }
    clear(list);
    if (open?.isNew) list.append(form(open));
    if (note) { list.append(h("p.sched-none", { role: "status" }, note)); return; }
    for (const r of rows) list.append(open?.row && sameRow(open.row, { ...r, runtime: deps.runtime() }) ? form(open) : row(r));
    // Asking again did not help: a folder of this computer is named, never shown as empty.
    if (down.size && fails >= TRIES_BEFORE_WORDS) {
      const names = [...down].map((p) => agents.find((a) => a.project === p)?.project_name || "A project");
      const retry = h("button.btn.ghost.small", { type: "button", onclick: () => void refresh() }, "Try again");
      list.append(h("p.sched-none.sched-down", { role: "status" }, `${names.join(", ")} could not be read.`, retry));
    }
  }

  function row(r) {
    const known = agents.some((a) => a.project === r.project && a.name === r.agent);
    const state = !known ? "its agent was deleted" : r.away ? r.place : r.paused ? "paused" : r.status;
    const tone = r.state === "failed" ? "err" : r.state === "asking" ? "warn" : "";
    const b = h(`button.sched-row${r.paused || r.away || !known ? ".dim" : ""}`, { type: "button", role: "listitem", "data-id": r.id },
      agentFace(r.agent, 32, r.look),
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
    const head = [];
    if (f.isNew) {
      if (!own().length) return h("div.sched-form", stage());
      const pick = h("div.sched-agents", { role: "radiogroup", "aria-label": "Agent" });
      for (const a of own()) {
        const on = f.agent && f.agent.name === a.name && f.agent.project === a.project;
        const label = a.title || a.name;
        // Two agents of one name: each says its folder.
        const twin = own().some((b) => b !== a && (b.title || b.name) === label);
        const choice = h("button.sched-agent", { type: "button", role: "radio", "aria-checked": String(!!on), title: twin ? `${label}, ${a.project_name || ""}` : label },
          agentFace(a.name, 28, a.look), h("span", label), twin && a.project_name ? h("span.sched-folder", a.project_name) : null);
        choice.onclick = () => { f.agent = a; draw(); };
        pick.append(choice);
      }
      head.push(pick);
    } else head.push(h("div.sched-who", agentFace(r.agent, 28, r.look), h("span", r.agent)));
    const save = h("button.btn.primary.small", { type: "button" }, "Save");
    const ready = () => !f.saving && words.value.trim() && (f.isNew ? f.agent && f.time : true);
    save.disabled = !ready();
    save.onclick = () => void submit(f, save, why);
    box.onkeydown = (e) => {
      if (e.key === "Escape") { e.preventDefault(); leave(); }
      if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); if (ready()) void submit(f, save, why); }
    };
    const actions = [];
    if (!f.isNew) {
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
    }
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
    const t = f.time;
    const kinds = h("div.segs", { role: "group", "aria-label": "When" });
    for (const [kind, label] of [["daily", "Every day"], ["every", "Every"], ["once", "Once"]]) {
      const b = h("button.seg", { type: "button", "aria-pressed": String(t.kind === kind) }, label);
      b.onclick = () => {
        f.time = kind === "every" ? { kind, every: 60 } : kind === "once" ? { kind, date: today(), at: t.at || "09:00" } : { kind, at: t.at || "09:00", days: [] };
        draw();
      };
      kinds.append(b);
    }
    const parts = [kinds];
    const at = () => {
      const input = h("input.sched-input", { type: "time", value: t.at, "aria-label": "Time" });
      input.onchange = () => { t.at = input.value || t.at; };
      return input;
    };
    if (t.kind === "every") {
      const pick = h("select.sched-input", { "aria-label": "Repeat" }, ...EVERY.map(([m, label]) => h("option", { value: String(m), selected: m === t.every }, label)));
      pick.onchange = () => { t.every = Number(pick.value); };
      parts.push(pick);
    } else if (t.kind === "once") {
      const date = h("input.sched-input", { type: "date", value: t.date, min: today(), "aria-label": "Date" });
      date.onchange = () => { t.date = date.value || t.date; };
      parts.push(date, at());
    } else {
      parts.push(at());
      const days = h("div.sched-days", { role: "group", "aria-label": "Days" });
      for (const [day, letter] of DAYS) {
        const on = !t.days.length || t.days.includes(day) || (t.days.includes("weekdays") && !["sat", "sun"].includes(day));
        const b = h("button.sched-day", { type: "button", "aria-pressed": String(on), title: day }, letter);
        b.onclick = () => {
          const set = new Set(DAYS.map(([d]) => d).filter((d) => !t.days.length || t.days.includes(d) || (t.days.includes("weekdays") && !["sat", "sun"].includes(d))));
          if (set.has(day)) set.delete(day); else set.add(day);
          if (!set.size) return;
          t.days = set.size === 7 ? [] : [...set];
          draw();
        };
        days.append(b);
      }
      parts.push(days);
    }
    return h("div.sched-time", ...parts);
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
    const input = f.isNew
      ? { agent: f.agent.name, objective: f.words.trim(), when: writeWhen(f.time, tz), ...budget }
      : { schedule: f.row.id, objective: f.words.trim(), ...(retimed(f) ? { when: writeWhen(f.time, f.row.when?.tz || tz) } : {}), ...budget };
    const before = new Set(rows.map((r) => r.id));
    let made;
    try {
      made = await call(f.isNew ? f.agent.project : f.row.project, "schedule_set", input);
    } catch (error) {
      if (!alive) return;
      // The answer may be lost after the schedule was made: the list says, never a second one.
      if (f.isNew) {
        await load().catch(() => {});
        const made = rows.find((r) => !before.has(r.id) && r.project === f.agent.project && r.agent === f.agent.name && r.objective === input.objective);
        if (made) { open = null; draw(); focusRow(made.id); return; }
      }
      f.saving = false;
      f.why = refusal(error);
      if (open === f) { draw(); focusWords(); }
      return;
    }
    // Saved: a list that then fails to read says so, not that the save failed.
    open = null;
    await refresh();
    focusRow(made?.id || f.row?.id);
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
    const time = on ? { kind: "once", date: on.date, at: on.at } : { kind: "daily", at: "09:00", days: [] };
    open = { isNew: true, words: on?.words || "", time, agent: own().length === 1 ? own()[0] : null };
    draw(); focusWords();
  }
  // New on a day ahead means that day.
  add.onclick = () => create(view === "day" && calendar.date() > today() ? { date: calendar.date(), at: "09:00" } : null);
  setView(localStorage.getItem(VIEW));

  const refresh = () => flushPending(ark, deps).then(load).catch(() => { if (alive) draw("Schedules could not be read. Try again."); });
  void refresh();
  return {
    refresh,
    show: refresh,
    dispose() { alive = false; clearTimeout(retry); calendar?.dispose(); window.removeEventListener("focus", onFocus); document.removeEventListener("keydown", onKey); window.removeEventListener("pagehide", onHide); document.removeEventListener("ark:scope", onScope); },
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
