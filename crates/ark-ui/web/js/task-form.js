// One task: what, who and when. The same few fields make it and change it, in Plan's list, on
// its board and calendar, and in a note. A task that repeats is a schedule; Plan saves it.

import { h, clear, icon, agentFace } from "./dom.js";
import { dayFrom, dueWords, isLate, readDue, writeDue } from "./due.js";
import { draggable } from "./drag.js";
import { destination } from "./destination.js";
import { PERSON } from "./plan-store.js";
import { pick } from "./pick.js";

const DAYS = [["mon", "M"], ["tue", "T"], ["wed", "W"], ["thu", "T"], ["fri", "F"], ["sat", "S"], ["sun", "S"]];
const EVERY = [[15, "15 minutes"], [30, "30 minutes"], [60, "hour"], [120, "2 hours"], [180, "3 hours"], [360, "6 hours"], [720, "12 hours"]];
export const STATES = [["todo", "To do"], ["doing", "Working"], ["ask", "Needs you"], ["done", "Done"]];
const UNDO_MS = 6000;

/// The first free hour an agent can start on `day`: 9 in the morning, or the next half hour.
export function firstHour(day) {
  if (day !== dayFrom(0)) return "09:00";
  const d = new Date(Date.now() + 30 * 60000);
  if (d.getHours() < 9) return "09:00";
  if (dayFrom(0, d) !== day) return "23:59";
  return `${String(d.getHours()).padStart(2, "0")}:${d.getMinutes() < 30 ? "00" : "30"}`;
}

/// The when of a task or schedule: `t` is `{ kind, date, at, days, every }`, changed in place.
/// `kinds` are the choices offered; `at` may be empty when `wholeDay`.
export function timeFields(t, { kinds, wholeDay = false, changed }) {
  const choice = h("div.segs", { role: "group", "aria-label": "When" }, kinds.map(([kind, label]) => h("button.seg", {
    type: "button", "aria-pressed": String(t.kind === kind),
    onclick: () => {
      if (t.kind === kind) return;
      t.kind = kind;
      if (kind === "every") t.every ||= 60;
      if (kind === "once") { t.date ||= dayFrom(0); if (!wholeDay) t.at ||= firstHour(t.date); }
      if (kind === "daily") { t.at ||= "09:00"; t.days ||= []; }
      changed();
    },
  }, label)));
  const parts = [choice];
  const at = (label = "Time") => {
    const input = h("input.sched-input", { type: "time", value: t.at || "", "aria-label": label });
    input.onchange = () => { t.at = input.value || (wholeDay && t.kind === "once" ? null : t.at); };
    return input;
  };
  if (t.kind === "every") {
    const every = pick("Repeat", EVERY.map(([m, label]) => [String(m), label]), t.every, { onchange: () => { t.every = Number(every.value); } });
    parts.push(every);
  } else if (t.kind === "once") {
    const date = h("input.sched-input", { type: "date", value: t.date, "aria-label": "Date" });
    date.onchange = () => { t.date = date.value || t.date; };
    // A day alone is enough for a person; a time is added, so that an empty one never reads as set.
    parts.push(date, t.at || !wholeDay ? at() : h("button.btn.ghost.small", { type: "button", onclick: () => { t.at = firstHour(t.date); changed(); } }, "Add time"));
  } else if (t.kind === "daily") {
    parts.push(at());
    const picked = (day) => !t.days.length || t.days.includes(day) || (t.days.includes("weekdays") && !["sat", "sun"].includes(day));
    parts.push(h("div.sched-days", { role: "group", "aria-label": "Days" }, DAYS.map(([day, letter]) => h("button.sched-day", {
      type: "button", "aria-pressed": String(picked(day)), title: day,
      onclick: () => {
        const set = new Set(DAYS.map(([d]) => d).filter(picked));
        if (set.has(day)) set.delete(day); else set.add(day);
        if (!set.size) return;
        t.days = set.size === 7 ? [] : [...set];
        changed();
      },
    }, letter))));
  }
  return h("div.sched-time", parts);
}

/// One thing's details, as an agent's: who, the words as the title, a card of rows, then what
/// can be done. `rows` are `[label, control]`; a control that is a button is the whole row.
export function detailsForm({ label, face, before, words, rows, why, actions, after = [] }) {
  return h("div.sched-form.identity-panel", { role: "group", "aria-label": label },
    h("div.identity-face", face), before, words,
    h("div.identity-card", rows.filter(Boolean).map(([name, control]) => control.matches?.("button.identity-row") ? control
      : h("div.task-line", h("span.identity-row-label", name), control))),
    why, actions, ...after.filter(Boolean));
}

/// The runs of the same work, newest first: when, how it ended, and its chat on a click.
export function runsList(runs, open) {
  if (!runs?.length) return null;
  const when = (w) => new Date(w.created_ms).toLocaleString(undefined, { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
  return h("section.task-runs", { "aria-label": "Runs" }, h("h3.plan-group", "Runs"), h("div.identity-card", runs.slice(0, RUNS_SHOWN).map((w) =>
    h("button.identity-row", { type: "button", onclick: () => open(w) }, h("span.identity-row-label", when(w)),
      h("span.identity-row-value", h("span", w.status === "doing" ? "Working" : w.status === "ask" ? "Needs you" : w.stopped || unfinished(w) ? "Did not finish" : "Done"))))));
}
const RUNS_SHOWN = 10;
/// A run that was closed without finishing says it in its last step, not `finished …`.
const unfinished = (w) => w.state === "done" && !!w.log?.length && !w.log.some((step) => /^(finished |moved it to Done)/.test(step.text));

/// The fields of `task`, or of a new one when it is null. `start`: `{ words, agent, time }`.
/// `store` keeps it. `repeat(agent, words, time)` saves one that repeats. `leave(made)` closes.
export function taskForm({ store, ark, task = null, start = {}, repeat = null, note = null, leave }) {
  const due = readDue(task?.due);
  const f = {
    words: task?.title || start.words || "",
    agent: task ? store.agent(task.project, task.owner) || null : start.agent || null,
    time: start.time || { kind: due ? "once" : "none", date: due?.day, at: due?.at || null },
    state: task?.state || "todo",
    saving: false,
  };
  const far = !!task?.away;
  const why = h("p.sched-why", { role: "status" });
  const words = h("textarea.sched-words", { rows: 2, placeholder: "What needs doing?", "aria-label": "Task", readOnly: far });
  words.value = f.words;
  words.oninput = () => { f.words = words.value; ready(); };
  const face = h("span.task-face-big");
  const who = h("button.identity-row.task-who", { type: "button", "aria-haspopup": "menu", disabled: far, onclick: () => pickWho() });
  const when = h("div.task-when");
  const save = h("button.btn.primary.small", { type: "button", onclick: () => void submit() });
  const repeats = () => ["daily", "every"].includes(f.time.kind);
  const ready = () => { save.disabled = f.saving || !f.words.trim() || (repeats() && !f.agent); };

  let people = [];
  function pickWho() {
    const menu = ark.popover(who, people.map((a) => {
      const label = a ? a.title || a.name : "Me";
      const twin = a && people.some((b) => b && b !== a && (b.title || b.name) === label);
      return h("button.menu-item.sched-agent", {
        type: "button", "aria-current": f.agent === a ? "true" : null, disabled: !a && repeats(),
        onclick: () => {
          menu.close();
          f.agent = a;
          // An agent starts at an hour; a day alone is enough for a person.
          if (a && f.time.kind === "once") f.time.at ||= firstHour(f.time.date);
          draw(); who.focus();
        },
      }, a ? agentFace(a.name, 20, a.look) : icon("person"), h("span", label), twin && a.project_name ? h("span.menu-sub", a.project_name) : null);
    }), { end: true });
  }

  function draw() {
    people = [null, ...(task ? store.agents.filter((a) => a.project === task.project && (far || a.online !== false || a.name === task.owner) && (!task.note || (a.place || "") === (task.place || ""))) : store.mine().filter((a) => !note || (a.project === note.project && (a.place || "") === (note.place || ""))))];
    const name = f.agent ? f.agent.title || f.agent.name : "Me";
    // A task of the person's own needs no picture of them.
    face.hidden = !f.agent;
    clear(face);
    if (f.agent) face.append(agentFace(f.agent.name, 72, f.agent.look));
    clear(who).append(h("span.identity-row-label", "Who"), h("span.identity-row-value", h("span", name), far ? null : icon("chevron-down")));
    who.setAttribute("aria-label", `Who: ${name}`);
    clear(when);
    when.append(far ? h("p.sched-says", dueWords(task.due)) : timeFields(f.time, {
      kinds: [["none", f.agent && !task ? "Now" : "Any time"], ["once", "On a day"], ...(!task && repeat ? [["daily", "Every day"], ["every", "Every"]] : [])],
      wholeDay: !f.agent,
      changed: () => {
        const at = [...when.querySelectorAll("button")].indexOf(document.activeElement);
        if (repeats() && !f.agent) f.agent = people.find(Boolean) || null;
        draw();
        when.querySelectorAll("button")[at]?.focus();
      },
    }));
    save.textContent = task ? "Save" : f.agent && f.time.kind === "none" ? "Start" : "Add";
    ready();
  }

  async function submit() {
    if (save.disabled) return;
    const title = f.words.trim(), t = f.time;
    f.saving = true; ready(); why.textContent = "";
    try {
      if (repeats()) return leave(await repeat(f.agent, title, t));
      const when = t.kind === "once" ? writeDue(t.date, t.at) : "";
      if (!task) {
        const at = f.agent || note || store.target();
        if (!at) throw new Error("Pick a project first.");
        const made = await store.add(at, title, { owner: f.agent?.name || PERSON, ...(when ? { due: when } : {}), ...(note ? { board: note.id } : {}) });
        if (f.agent && !when) await store.give(made, f.agent);
        return leave(made);
      }
      const change = {};
      if (title !== task.title) change.title = title;
      if (t.kind === "none" ? task.due : t.date !== due?.day || (t.at || null) !== (due?.at || null)) change.due = when;
      const owner = f.agent?.name || (task.owner && store.agent(task.project, task.owner) ? PERSON : task.owner || PERSON);
      if (owner !== (task.owner || PERSON)) change.owner = owner;
      if (f.state !== task.state) change.state = f.state;
      if (Object.keys(change).length && !await store.change(task, change)) { f.saving = false; return ready(); }
      leave(task);
    } catch (error) {
      f.saving = false; ready();
      const said = String(error?.message || "");
      why.textContent = /^[A-Z`].*\.$/.test(said) ? said : "Not saved. Try again.";
    }
  }

  const states = task && !far ? h("div.segs", { role: "group", "aria-label": "State" }, STATES.filter(([id]) => id !== "ask").map(([id, label]) => h("button.seg", {
    type: "button", "aria-pressed": String(f.state === id),
    onclick: (e) => { f.state = id; for (const b of e.currentTarget.parentNode.children) b.setAttribute("aria-pressed", String(b === e.currentTarget)); },
  }, label))) : null;
  const left = [];
  if (task?.owner && store.agent(task.project, task.owner)) {
    const a = store.agent(task.project, task.owner);
    left.push(h("button.btn.ghost.small", { type: "button", onclick: () => void openChat(ark, a, task) }, "Open chat"));
    if (!far && task.status === "todo") left.push(h("button.btn.ghost.small", { type: "button", onclick: async () => { if (await store.give({ ...task, due: null }, a)) leave(task); } }, "Start now"));
  }
  if (task && !far) left.push(h("button.btn.ghost.small.sched-delete", { type: "button", onclick: () => { removeTask(store, ark, task); leave(null); } }, "Delete"));
  const ask = task?.status === "ask" ? h("p.task-ask", task.question?.title || task.question?.request?.line || task.blocked || "Needs you")
    : task?.stopped ? h("p.task-ask", task.blocked) : null;
  const box = detailsForm({
    label: task ? task.title : "New task", face, before: ask, words,
    rows: [states && ["State", states], ["Who", who], ["When", when]],
    why, after: [runsList(task?.runs, (run) => { const a = store.agent(run.project, run.owner); if (a) void openChat(ark, a, run); })],
    actions: h("div.sched-actions", h("div.sched-left", left), h("div.sched-right",
      h("button.btn.ghost.small", { type: "button", onclick: () => leave(null) }, far ? "Close" : "Cancel"), far ? null : save)),
  });
  box.classList.add("task-form");
  box.onkeydown = (e) => {
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); leave(null); }
    // Return saves a task's line, as in a list; Shift adds one.
    if (e.key === "Enter" && !e.isComposing && (e.target === words ? !e.shiftKey : e.metaKey || e.ctrlKey)) { e.preventDefault(); void submit(); }
  };
  draw();
  return box;
}

/// "Open chat" of a task an agent has: the chat its run is in, else the agent's default one.
export const openChat = (ark, agent, task) => {
  const { conversation, fallback } = task ? destination(task, task.run) : {};
  return ark.openAgentChat(agent.name, {
    project: agent.project, ...(conversation ? { conversation } : {}), ...(fallback ? { fallback } : {}), ...(agent.place ? { session: agent.session } : {}),
  });
};

export function removeTask(store, ark, task) {
  // A row that stands for several runs goes with all of them.
  const backs = (task.runs || [task]).map((one) => store.remove(one, "remove", UNDO_MS));
  ark.toast("Task deleted", { action: { label: "Undo", run: () => { for (const back of backs) back(); } } });
}

export function tick(store, ark, task) {
  const done = task.state === "done";
  void store.change(task, { state: done ? "todo" : "done" }).then((ok) => {
    if (ok && !done) ark.toast("Done", { action: { label: "Undo", run: () => void store.change(task, { state: task.state }) } });
  });
}

/// A task as one line: its tick, its words, when it is due and whose it is.
export function taskRow({ store, ark, task, open, drop }) {
  const done = task.state === "done";
  const agent = task.owner && task.owner !== PERSON ? store.agent(task.project, task.owner) : null;
  const meta = task.status === "ask" ? "Needs you" : done ? "" : dueWords(task.due) || (task.stopped ? "Did not finish" : task.status === "doing" ? "Working" : "");
  const row = h("div.task-row", { role: "listitem", "data-id": task.id, "data-status": task.status },
    h("button.task-tick", { type: "button", role: "checkbox", "aria-checked": String(done), "aria-label": `Done: ${task.title}`, disabled: !!task.away, "data-no-drag": "", onclick: () => tick(store, ark, task) }, icon("check")),
    h("button.task-open", { type: "button", onclick: () => open(task), onkeydown: (e) => {
      if ((e.key === "Delete" || e.key === "Backspace") && !task.away) { e.preventDefault(); removeTask(store, ark, task); }
    } }, h("span.task-title", task.title),
      h("span.task-note", task.note),
      h("span.task-meta", { "data-late": !done && task.status !== "ask" && isLate(task.due) ? "true" : null, "data-ask": task.status === "ask" ? "true" : null }, meta),
      h("span.task-face", agent ? agentFace(agent.name, 24, agent.look) : null)));
  if (drop && !task.away) draggable(row, { target: drop.target, drop: (value) => drop.on(task, value) });
  return row;
}

/// A task as a card on the board, or beside the week.
export function taskCard({ store, task, open, drop }) {
  const agent = task.owner && task.owner !== PERSON ? store.agent(task.project, task.owner) : null;
  const words = task.state === "done" ? "" : dueWords(task.due);
  const card = h("button.task-card", { type: "button", "data-id": task.id, "data-status": task.status, onclick: () => open(task) },
    h("span.task-title", task.title),
    h("span.task-face", { title: agent ? agent.title || agent.name : null }, agent ? agentFace(agent.name, 24, agent.look) : null),
    task.note || words ? h("span.task-foot", h("span.task-note", task.note), h("span.task-meta", { "data-late": isLate(task.due) ? "true" : null }, words)) : null);
  if (!task.away) draggable(card, { target: drop.target, drop: (value) => drop.on(task, value) });
  return card;
}
