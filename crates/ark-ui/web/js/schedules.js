// Schedules: every schedule of the folders this computer shows, in one list. A row opens in
// place to change its words and time, pause or resume it, run it now or delete it; New makes
// one for an agent. Runs post into the agent's chat as its next message.

import { h, clear, agentFace } from "./dom.js";
import { emptyState } from "./empty.js";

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
// Deletes inside their Undo time in this window: not sent yet.
const undoing = new Set();

const pending = () => { try { return JSON.parse(localStorage.getItem(PENDING) || "[]"); } catch { return []; } };
const savePending = (list) => localStorage.setItem(PENDING, JSON.stringify(list));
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
  const stage = () => own().length
    ? emptyState({ line: "Nothing scheduled", action: { label: "New schedule", run: () => create() } })
    : emptyState({ pose: "organizes", line: "Make an agent first.", action: { label: "New agent", run: (e) => deps.newAgent?.(e.currentTarget) } });
  const actionNow = () => list.querySelector(".empty-action") || add;
  el.append(h("div.sched-head", add), list);
  let rows = [], agents = [], down = new Set(), downPlaces = new Set(), open = null, loaded = false, alive = true, gen = 0;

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
    const kept = (s) => !undoing.has(s.id) && !pending().some((p) => p.id === s.id) && !elsewhere(s);
    const shown = () => { if (alive && !loaded && mine === gen && !open && next.length) { clearTimeout(slow); rows = order(next.filter(kept)); draw(); } };
    await Promise.all([
      ...folders.map(async (project) => {
        try {
          const got = await call(project, "schedules", {});
          for (const s of got) next.push({ ...s, project, look: agents.find((a) => a.project === project && a.name === s.agent)?.look || "" });
        } catch { gone.add(project); }
        shown();
      }),
      ...far.map(async (a) => {
        if (a.online === false) { goneFar.add(a.place); return; }
        try {
          const got = await call(a.project, "schedules", {}, a.place);
          for (const s of got) next.push({ ...s, project: a.project, place: a.place, look: agents.find((x) => x.project === a.project && x.name === s.agent)?.look || "" });
        } catch { goneFar.add(a.place); }
        shown();
      }),
    ]);
    clearTimeout(slow);
    if (!alive || mine !== gen) return;
    rows = order(next.filter(kept)); down = gone; downPlaces = goneFar; loaded = true;
    draw();
  }

  function focusRow(id) {
    requestAnimationFrame(() => (list.querySelector(`.sched-row[data-id="${CSS.escape(id || "")}"]`) || list.querySelector(".sched-row") || actionNow()).focus());
  }

  function draw(note) {
    const bare = loaded && !note && !rows.length && !open?.isNew && !down.size && !downPlaces.size;
    add.hidden = bare;
    if (bare) {
      const shown = list.querySelector(":scope > .empty");
      const pose = own().length ? null : "organizes";
      if (!shown || shown.getAttribute("data-pose") !== pose || list.children.length > 1) { clear(list); list.append(stage()); }
      return;
    }
    clear(list);
    if (open?.isNew) list.append(form(open));
    if (note) { list.append(h("p.sched-none", { role: "status" }, note)); return; }
    for (const r of rows) list.append(open?.row && sameRow(open.row, { ...r, runtime: deps.runtime() }) ? form(open) : row(r));
    // A folder that did not answer is said, never shown as having no schedules.
    if (down.size || downPlaces.size) {
      const names = [...[...down].map((p) => agents.find((a) => a.project === p)?.project_name || "A project"), ...downPlaces];
      const retry = h("button.btn.ghost.small", { type: "button", onclick: () => void refresh() }, "Try again");
      list.append(h("p.sched-none.sched-down", { role: "status" }, `${names.join(", ")} did not answer.`, retry));
    }
  }

  function row(r) {
    const away = down.has(r.project) && !r.place;
    const known = agents.some((a) => a.project === r.project && a.name === r.agent);
    const state = !known ? "its agent was deleted" : away ? "Not answering" : r.paused ? "paused" : r.status;
    const tone = r.state === "failed" ? "err" : r.state === "asking" ? "warn" : "";
    const b = h(`button.sched-row${r.paused || away || !known ? ".dim" : ""}`, { type: "button", role: "listitem", "data-id": r.id },
      agentFace(r.agent, 32, r.look),
      h("span.sched-main",
        h("span.sched-what", r.objective),
        h(`span.sched-when${tone ? `.${tone}` : ""}`, [r.says, state, known && !away && r.last_run?.says !== state ? r.last_run?.says : ""].filter(Boolean).join(" · "))));
    b.onclick = () => { if (!away) { open = { row: { ...r, runtime: deps.runtime() }, words: r.objective, time: r.place ? null : formWhen(r.when), known }; draw(); if (!r.place) focusWords(); } };
    b.onkeydown = (e) => {
      if ((e.key === "Delete" || e.key === "Backspace") && !away) { e.preventDefault(); void remove(r); }
    };
    return b;
  }

  function focusWords() { requestAnimationFrame(() => list.querySelector(".sched-form textarea")?.focus()); }

  function form(f) {
    const r = f.row;
    const box = h("div.sched-form", { role: "listitem" });
    const why = h("p.sched-why", { role: "status" }, f.why || "");
    const words = h("textarea.sched-words", { rows: 2, placeholder: "What should it do?", "aria-label": "What it does" });
    words.value = f.words || "";
    // A schedule of an agent on another computer is not changed from here: it pauses, runs and deletes.
    const far = !!r?.place;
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
    const close = () => { open = null; draw(); (list.querySelector(`[data-id="${CSS.escape(r?.id || "")}"]`) || actionNow()).focus(); };
    box.onkeydown = (e) => {
      if (e.key === "Escape") { e.preventDefault(); close(); }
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
      actions.push(pause, run);
      if (r.chat && f.known) {
        const chat = h("button.btn.ghost.small", { type: "button" }, "Open chat");
        const session = r.place ? agents.find((a) => a.project === r.project && a.name === r.agent)?.session : null;
        chat.onclick = () => void ark.openAgentChat(r.agent, { project: r.project, conversation: r.chat, ...(session ? { session } : {}) });
        actions.push(chat);
      }
      actions.push(del);
    }
    const cancel = h("button.btn.ghost.small", { type: "button" }, far ? "Close" : "Cancel");
    cancel.onclick = close;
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
    if (f.row?.place) return h("div.sched-time", h("span.sched-says", f.row.says));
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
    rows = rows.filter((x) => x.id !== r.id); open = null; draw();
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
  function create() { open = { isNew: true, words: "", time: { kind: "daily", at: "09:00", days: [] }, agent: own().length === 1 ? own()[0] : null }; draw(); focusWords(); }
  add.onclick = create;

  const refresh = () => flushPending(ark, deps).then(load).catch(() => { if (alive) draw("Schedules could not be read. Try again."); });
  void refresh();
  return {
    refresh,
    show: refresh,
    dispose() { alive = false; document.removeEventListener("keydown", onKey); window.removeEventListener("pagehide", onHide); document.removeEventListener("ark:scope", onScope); },
  };
}

/// The window call `folder_schedule` acts on one top folder of this computer (ADR 0151).
const OPS = { schedules: "list", schedule_set: "set", schedule_pause: "pause", schedule_resume: "resume", schedule_run: "run", unschedule: "delete" };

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
