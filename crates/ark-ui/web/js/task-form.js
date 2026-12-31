// One task: its title, its description, and a line of properties. The same panel makes it and
// changes it, in the Tasks list, on its board and calendar, and in a note. A task that exists saves
// each change at once. A task that repeats is a schedule; Tasks saves it.

import { h, clear, icon, agentFace } from "./dom.js";
import { contextMenu } from "./context-menu.js";
import { drawnOffset } from "./md-inline.js";
import { linked } from "./links.js";
import { workStory } from "./work-story.js";
import { ticketProperty } from "./ticket.js";
import { dayFrom, dueWords, isLate, readDue, writeDue } from "./due.js";
import { draggable } from "./drag.js";
import { destination, openWork } from "./destination.js";
import { PERSON, askedWords } from "./plan-store.js";
import { pick } from "./pick.js";

const DAYS = [["mon", "M"], ["tue", "T"], ["wed", "W"], ["thu", "T"], ["fri", "F"], ["sat", "S"], ["sun", "S"]];
const EVERY = [[15, "15 minutes"], [30, "30 minutes"], [60, "hour"], [120, "2 hours"], [180, "3 hours"], [360, "6 hours"], [720, "12 hours"]];
export const STATES = [["todo", "To do"], ["doing", "Working"], ["ask", "Needs you"], ["done", "Done"]];
const UNDO_MS = 6000;
const STOPPED = "Did not finish";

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

/// A screen reader has the box's words already: of its copy it gets only the links.
const unread = (part) => part.nodeType ? part : h("span", { "aria-hidden": "true" }, part);

/// A text box as tall as its words: a copy of them under it gives the height. With `links`, the
/// copy shows while the box is not in use, so an address in it opens.
export function growing(area, { links = false } = {}) {
  // A press on a copy with links takes the focus without leaving the box.
  const copy = h("div.growing-copy", links ? { tabindex: "-1" } : { "aria-hidden": "true" });
  const box = h("div.growing", copy, area);
  box.fill = () => {
    const parts = links ? linked(area.value) : [area.value];
    box.toggleAttribute("data-links", parts.some((part) => part.nodeType));
    copy.replaceChildren(...(links ? parts.map(unread) : parts), "\u200b");
  };
  area.addEventListener("input", box.fill);
  copy.addEventListener("click", (e) => {
    if (e.target.closest("a") || String(getSelection())) return;
    const at = drawnOffset(copy, e);
    area.focus({ preventScroll: true });
    if (at != null) area.setSelectionRange(at, at);
  });
  box.fill();
  return box;
}

/// The when of something, in a popover at its chip. `fields(changed)` draws the choices, again
/// after each change; `done` hears it close.
export function timeMenu(ark, anchor, fields, done) {
  const box = h("div.time-menu");
  const controls = () => [...box.querySelectorAll("button, input")];
  const fill = () => {
    const at = controls().indexOf(document.activeElement);
    clear(box).append(fields(fill));
    controls()[at]?.focus();
  };
  // Filled before it opens, so it is placed by its size.
  fill();
  const menu = ark.popover(anchor, [box], { onClose: done });
  menu.setAttribute("role", "dialog");
  menu.setAttribute("aria-label", "When");
  // The list of how often opens over it.
  menu.dataset.holdsMenus = "";
  box.querySelector('[aria-pressed="true"]')?.focus();
  box.onkeydown = (e) => { if (e.key === "Enter" && e.target.matches("input")) { e.preventDefault(); menu.close(); } };
}

/// The buttons beside the pane's Close: the chat, and a menu of what else can be done.
export function headActions({ chat, menu = [] }) {
  const more = menu.length ? h("button.icon-btn", { type: "button", "aria-label": "More actions", title: "More actions", "aria-haspopup": "menu", onclick: (e) => contextMenu(e, more, menu) }, icon("more")) : null;
  return [chat ? h("button.icon-btn", { type: "button", "aria-label": "Open chat", title: "Open chat", onclick: chat }, icon("chat")) : null, more].filter(Boolean);
}

/// One thing's panel: its words, its properties, what it needs, then its runs. `head` holds the
/// buttons the pane shows beside its Close.
export function detailsForm({ label, words, chips, need = null, why = null, actions = null, below = null, runs = null, head }) {
  const box = h("div.task-panel", { role: "group", "aria-label": label },
    words, h("div.ticket-properties", { role: "group", "aria-label": "Properties" }, chips), need, why, actions, below, runs);
  box.head = head;
  return box;
}

/// Characters of a comment the runtime keeps (`board.rs` COMMENT).
const COMMENT = 500;

/// The box that says something on a ticket. `send(words)` throws when they did not go: they
/// stay, and it says so. `keep(words)` holds what is typed.
function commentBox({ words, keep, send }) {
  const area = h("textarea", { rows: 1, maxlength: COMMENT, placeholder: "Add a comment", "aria-label": "Comment" });
  area.value = words;
  const post = h("button.icon-btn.small", { type: "submit", "aria-label": "Send comment", title: "Send comment" }, icon("arrow-up"));
  const why = h("p.sched-why", { role: "status" });
  const form = h("form.comment-box", h("div.comment-field", growing(area), post), why);
  const ready = () => { post.disabled = area.readOnly || !area.value.trim(); };
  area.addEventListener("input", () => { why.textContent = ""; keep(area.value); ready(); });
  // Return is a new line, as in a description.
  area.addEventListener("keydown", (e) => {
    if (e.key !== "Enter" || e.isComposing) return;
    e.stopPropagation();
    if (!e.metaKey && !e.ctrlKey) return;
    e.preventDefault();
    form.requestSubmit();
  });
  form.onsubmit = async (e) => {
    e.preventDefault();
    const said = area.value.trim();
    if (!said || area.readOnly) return;
    area.readOnly = true; why.textContent = ""; ready();
    try {
      await send(said);
      area.value = "";
      area.dispatchEvent(new Event("input"));
    } catch (error) {
      const reason = String(error?.message || "");
      why.textContent = /^[A-Z`].*\.$/.test(reason) ? reason : "Not sent. Try again.";
    }
    area.readOnly = false; ready();
  };
  ready();
  return form;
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

/// The panel of `task`, or of a new one when it is null. `start`: `{ words, agent, time }`.
/// `store` keeps it. `repeat(agent, words, time)` saves one that repeats. `leave(made)` closes;
/// `saved(task)` hears a change the runtime took, with the new task when it moved computers.
/// `chat()` opens the chat the view knows the work is in, `below` goes under the properties, and
/// `live(task)` is its agent as it is now.
export function taskForm({ store, ark, task = null, start = {}, repeat = null, note = null, chat = null, below = null,
  live = (t) => store.agent(t.project, t.owner), leave, saved = () => {} }) {
  // The task as it is, and the words typed and not saved yet: nothing else is state.
  let now = task;
  const typed = task ? { ...store.draft(task.id) } : { title: "", note: "", ...(start.words ? { title: start.words } : store.draft("new")) };
  const fresh = { agent: start.agent || null, time: start.time || { kind: "none", at: null } };
  const far = !!task?.away;
  let saving = false, queue = Promise.resolve(), drawn = "";

  const unsaved = () => Object.entries(typed).some(([key, words]) => words !== (now[key] || ""));
  const why = h("p.sched-why", { role: "status" }, task && unsaved() ? "Not saved. Try again." : "");
  const title = h("textarea.task-panel-title", { rows: 1, "aria-label": "Task", placeholder: "What needs doing?", readOnly: far, enterkeyhint: "done" });
  const about = h("textarea.task-panel-note", { rows: 1, "aria-label": "Description", placeholder: far ? "" : "Add a description", readOnly: far });
  const fields = [["title", title, growing(title)], ["note", about, growing(about, { links: true })]];
  /// The box in use is left alone, unless its words were just saved.
  const fill = (saved = []) => {
    for (const [key, area, box] of fields) {
      const words = typed[key] ?? now?.[key] ?? "";
      if ((document.activeElement === area && !saved.includes(key)) || area.value === words) continue;
      area.value = words;
      box.fill();
    }
  };

  const owner = () => !now ? fresh.agent : now.owner && now.owner !== PERSON ? store.agent(now.project, now.owner) || null : null;
  const repeats = () => !now && ["daily", "every"].includes(fresh.time.kind);
  // Who it can go to: a task on a note stays on the note's computer.
  const people = () => [null, ...(now
    ? store.agents.filter((a) => a.project === now.project && (a.online !== false || a.name === now.owner) && (!now.boardName || (a.place || "") === (now.place || "")))
    : store.mine().filter((a) => !note || (a.project === note.project && (a.place || "") === (note.place || ""))))];

  const chips = [];
  const properties = h("span.task-chips");
  const need = h("div.task-need", { hidden: true });
  const head = h("span.pane-acts");
  const main = task ? null : h("button.btn.primary.small", { type: "button", onclick: () => void submit() });
  const ready = () => {
    if (!main) return;
    main.textContent = owner() && fresh.time.kind === "none" ? "Start" : "Add";
    main.disabled = saving || !typed.title.trim() || (repeats() && !owner());
  };
  const refused = (words) => { if (why.isConnected) why.textContent = words; else ark.toast(words); };

  /// Saves `next` of the task at once, with its Undo.
  async function change(next) {
    const at = now;
    // Title and description are one edit: a long title goes on into the description.
    const keys = "title" in next || "note" in next ? ["title", "note"] : Object.keys(next);
    const before = Object.fromEntries(keys.map((key) => [key, at[key] || (key === "owner" ? PERSON : "")]));
    why.textContent = "";
    const made = await store.change(at, next, refused);
    if (!made) {
      // Refused: the task is as it was, also for a panel that is no longer drawn.
      now = at;
      return false;
    }
    if (made === true) now = store.items().find((w) => w.id === at.id) || now;
    // One that moved to another computer is a new task: there is no way back to hand out.
    if (made === true) ark.toast("Saved", { action: { label: "Undo", run: () => void store.change(now, before).then(() => saved(now)) } });
    saved(made === true ? now : made);
    return true;
  }

  async function save() {
    if (!now || far) return;
    if (typed.title !== undefined && !typed.title.trim()) delete typed.title;
    const sent = { ...typed };
    const next = {};
    if (sent.title !== undefined && sent.title.trim() !== now.title) next.title = sent.title.trim();
    if (sent.note !== undefined && sent.note !== (now.note || "")) next.note = sent.note;
    if (Object.keys(next).length && !await change(next)) return;
    for (const key of Object.keys(sent)) if (typed[key] === sent[key]) delete typed[key];
    store.setDraft(now.id, Object.keys(typed).length ? typed : null);
    fill(Object.keys(sent));
  }
  // One save at a time: a second look at the same words waits for the first answer.
  const commit = () => (queue = queue.then(save));

  function pickWho(a) {
    if (now) {
      const due = readDue(now.due);
      // An agent starts at an hour; a day alone is enough for a person.
      return void change({ owner: a?.name || PERSON, ...(a && due && !due.at ? { due: writeDue(due.day, firstHour(due.day)) } : {}) });
    }
    fresh.agent = a;
    if (a && fresh.time.kind === "once") fresh.time.at ||= firstHour(fresh.time.date);
    draw();
  }

  function pickWhen(anchor) {
    const due = readDue(now?.due);
    const t = now ? { kind: due ? "once" : "none", date: due?.day, at: due?.at || null } : fresh.time;
    timeMenu(ark, anchor, (again) => timeFields(t, {
      kinds: [["none", owner() && !now ? "Now" : "Any time"], ["once", "On a day"], ...(!now && repeat ? [["daily", "Every day"], ["every", "Every"]] : [])],
      wholeDay: !owner(),
      changed: () => {
        if (repeats() && !fresh.agent) fresh.agent = people().find(Boolean) || null;
        again();
        ready();
      },
    }), () => {
      if (!now) return draw();
      const next = t.kind === "once" ? writeDue(t.date, t.at) : "";
      if (t.kind === "none" ? now.due : t.date !== due?.day || (t.at || null) !== (due?.at || null)) void change({ due: next });
    });
  }

  function chip(name, props) {
    const row = ticketProperty(ark, { label: name, title: name, quiet: true, ...props });
    row.firstChild.classList.add(`task-${name.toLowerCase()}`);
    chips.push(row);
  }

  function drawChips() {
    const agent = owner();
    const who = (a) => a ? a.title || a.name : "Me";
    const face = (a) => a ? agentFace(a.name, 20, a.look) : icon("person");
    chips.length = 0;
    if (now) {
      const glyph = h("span.task-glyph", { "data-status": now.status, "aria-hidden": "true" });
      chip("State", { mark: glyph, value: STATES.find(([id]) => id === now.status)?.[1], entries: far ? null
        : STATES.filter(([id]) => id !== "ask").map(([id, label]) => ({ label, current: now.state === id, run: () => { if (now.state !== id) void change({ state: id }); focusChip("State"); } })) });
    }
    const all = people();
    chip("Who", { mark: face(agent), value: who(agent), entries: far ? null : all.map((a) => ({
      label: who(a), mark: face(a), current: agent === a, disabled: !a && repeats(),
      sub: a && all.some((b) => b && b !== a && who(b) === who(a)) ? a.project_name : "",
      run: () => { if (agent !== a) pickWho(a); focusChip("Who"); },
    })) });
    const t = fresh.time;
    const value = now ? dueWords(now.due) : t.kind === "once" ? dueWords(writeDue(t.date, t.at)) : t.kind === "daily" ? "Every day" : t.kind === "every" ? `Every ${EVERY.find(([m]) => m === t.every)?.[1]}` : "";
    if (!far || value) chip("When", { mark: icon("schedule"), value, said: value || (agent && !now ? "Now" : "Any time"), open: far ? null : pickWhen });
    const at = properties.contains(document.activeElement) ? document.activeElement.title : "";
    properties.replaceChildren(...chips);
    if (at) focusChip(at);
  }
  const focusChip = (name) => properties.querySelector(`.task-${name.toLowerCase()}`)?.focus();

  /// Its computer answers, so it can be handed to it.
  const takes = (agent) => !far && agent.online !== false;

  function drawNeed(agent) {
    const asks = now?.status === "ask";
    const line = asks ? now.question?.title || now.question?.request?.line || now.blocked || "Needs you" : now?.stopped ? now.blocked : "";
    // A ticket of the person's is asked by the agent that made it.
    const asker = agent || (now?.owner === PERSON ? store.agent(now.project, now.by) : null);
    const go = !line ? null
      : now.stopped ? (!agent || !takes(agent) ? null : ["Continue", async () => { if (await store.give({ ...now, due: null }, agent)) saved(now); }])
      : asker ? ["Open chat", () => void openChat(ark, asker, now)] : null;
    need.hidden = !line;
    need.replaceChildren(...(line ? [h("p", line), go ? h("button.btn.primary.small", { type: "button", onclick: go[1] }, go[0]) : ""] : []));
  }

  const runs = h("div");
  const story = task ? workStory() : null;
  const key = task && `comment:${task.id}`;
  const comment = task ? commentBox({
    words: store.draft(key) || "",
    keep: (words) => store.setDraft(key, words || null),
    send: (words) => store.say(now, words),
  }) : null;
  /// What the work says of itself changes on its own, apart from the form.
  function tell() {
    const project = now.project, find = (name) => store.agent(project, name);
    story.draw({ title: now.title, log: now.log || [], find,
      agent: now.status === "doing" && now.owner && now.owner !== PERSON ? live(now) || null : null });
    box.toggleAttribute("data-away", !!now.away);
  }

  function draw() {
    const agent = owner();
    if (now) tell(); else story?.element.remove();
    // Redrawn only when it changes: a menu stays on the chip it opened from.
    const seen = JSON.stringify([now && [now.status, now.state, now.due, now.stopped, now.blocked, now.question, now.runs?.map((w) => [w.id, w.status, w.stopped])], agent?.name, agent?.online, fresh.time, people().map((a) => a && [a.project, a.name, a.title, a.look])]);
    ready();
    if (seen === drawn) return;
    drawn = seen;
    drawChips();
    drawNeed(agent);
    head.replaceChildren(...headActions({
      chat: chat || (task && agent ? () => void openChat(ark, agent, now) : null),
      menu: !task || far ? [] : [
        agent && takes(agent) && now.status === "todo" && !now.stopped ? { label: "Start now", icon: "play", run: async () => { if (await store.give({ ...now, due: null }, agent)) saved(now); } } : null,
        { label: "Delete", icon: "trash", danger: true, run: () => { removeTask(store, ark, now); leave(null); } },
      ].filter(Boolean),
    }));
    const list = runsList(now?.runs, (run) => { const a = store.agent(run.project, run.owner); if (a) void openChat(ark, a, run); });
    runs.replaceChildren(...(list ? [list] : []));
  }

  async function submit() {
    if (main.disabled) return;
    const words = typed.title.trim(), body = typed.note.trim(), t = fresh.time;
    saving = true; ready(); why.textContent = "";
    try {
      if (repeats()) {
        const kept = await repeat(fresh.agent, [words, body].filter(Boolean).join("\n\n"), t);
        store.setDraft("new", null);
        return leave(kept);
      }
      const due = t.kind === "once" ? writeDue(t.date, t.at) : "";
      const at = fresh.agent || note || store.target();
      if (!at) throw new Error("Pick a project first.");
      const made = await store.add(at, words, { owner: fresh.agent?.name || PERSON, ...(body ? { note: body } : {}), ...(due ? { due } : {}), ...(note ? { board: note.id } : {}) });
      store.setDraft("new", null);
      if (fresh.agent && !due) await store.give(made, fresh.agent);
      leave(made);
    } catch (error) {
      saving = false; ready();
      const said = String(error?.message || "");
      why.textContent = /^[A-Z`].*\.$/.test(said) ? said : "Not saved. Try again.";
    }
  }

  for (const [key, area, box] of fields) {
    area.addEventListener("input", () => {
      typed[key] = area.value;
      if (!task || now) store.setDraft(task ? now.id : "new", task || typed.title || typed.note ? typed : null);
      ready();
    });
    // Saved when the focus leaves the two, not on the way from one to the other.
    box.addEventListener("focusout", (e) => { if (task && !fields.some(([, , other]) => other.contains(e.relatedTarget))) void commit(); });
  }
  const box = detailsForm({
    label: task ? task.title : "New task", words: fields.map(([, , words]) => words), chips: properties, need, why, head,
    actions: main && h("div.task-actions", main), below: [below, story?.element, comment], runs,
  });
  box.classList.add("task-form");
  box.tabIndex = -1;
  if (far) box.dataset.away = "true";
  const keys = (e) => {
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); if (task) void commit(); return leave(null); }
    // Return in the title saves it, as a line of a list; in the description it adds a line.
    if (e.key !== "Enter" || e.isComposing || !e.target.matches("textarea") || (e.target !== title && !e.metaKey && !e.ctrlKey)) return;
    e.preventDefault();
    if (!task) return void submit();
    if (!e.metaKey && !e.ctrlKey) about.focus(); else void commit();
  };
  box.onkeydown = keys;
  head.onkeydown = (e) => { if (e.key === "Escape") keys(e); };
  // A new task has none of its own: what is known around it is drawn again.
  box.update = (next) => { now = next || now; draw(); fill(); };
  box.flush = () => (task ? commit() : undefined);
  // Deleted elsewhere with words typed: they go on as a new task's.
  box.orphan = () => {
    if (!task || !now || store.has(now.id) || !unsaved()) return false;
    store.setDraft("new", { title: now.title, note: now.note || "", ...typed });
    store.setDraft(now.id, null);
    now = null;
    return true;
  };
  draw();
  fill();
  return box;
}

/// "Open chat" of a task an agent has: the chat its run is in, else the agent's default one.
export const openChat = (ark, agent, task) => openWork(ark, agent, task ? destination(task, task.run) : {});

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

/// Whether tasks shown together are on more than one board: only then does each say which.
export const manyBoards = (tasks) => new Set(tasks.map((task) => task.boardName)).size > 1;

/// A task as one line: its tick, its words, when it is due and whose it is.
export function taskRow({ store, ark, task, open, drop, where = false }) {
  const done = task.state === "done";
  const agent = task.owner && task.owner !== PERSON ? store.agent(task.project, task.owner) : null;
  const meta = task.status === "ask" ? "Needs you" : done ? "" : dueWords(task.due) || (task.stopped ? STOPPED : task.status === "doing" ? "Working" : "");
  const asked = task.status === "ask" ? askedWords(task) : "";
  const row = h("div.task-row", { role: "listitem", "data-id": task.id, "data-status": task.status },
    h("button.task-tick", { type: "button", role: "checkbox", "aria-checked": String(done), "aria-label": `Done: ${task.title}`, disabled: !!task.away, "data-no-drag": "", onclick: () => tick(store, ark, task) }, icon("check")),
    h("button.task-open", { type: "button", onclick: () => open(task), onkeydown: (e) => {
      if ((e.key === "Delete" || e.key === "Backspace") && !task.away) { e.preventDefault(); removeTask(store, ark, task); }
    } }, h("span.task-title", task.title),
      h("span.task-where", where ? task.boardName : ""),
      h("span.task-meta", { "data-late": !done && task.status !== "ask" && isLate(task.due) ? "true" : null, "data-ask": task.status === "ask" ? "true" : null }, meta),
      h("span.task-face", agent ? agentFace(agent.name, 24, agent.look) : null),
      asked ? h("span.task-why", asked) : null));
  if (drop && !task.away) draggable(row, { target: drop.target, drop: (value) => drop.on(task, value) });
  return row;
}

/// A task as a card on the board, or beside the week.
export function taskCard({ store, task, open, drop, where = false }) {
  const agent = task.owner && task.owner !== PERSON ? store.agent(task.project, task.owner) : null;
  const words = task.state === "done" ? "" : dueWords(task.due) || (task.stopped ? STOPPED : "");
  // The title has the card's whole width; whose it is goes under it.
  const card = h("button.task-card", { type: "button", "data-id": task.id, "data-status": task.status, onclick: () => open(task) },
    h("span.task-title", task.title),
    agent || (where && task.boardName) || words ? h("span.task-foot",
      h("span.task-where", where ? task.boardName : ""),
      h("span.task-meta", { "data-late": isLate(task.due) ? "true" : null }, words),
      h("span.task-face", { title: agent ? agent.title || agent.name : null }, agent ? agentFace(agent.name, 24, agent.look) : null)) : null);
  if (!task.away) draggable(card, { target: drop.target, drop: (value) => drop.on(task, value) });
  return card;
}
