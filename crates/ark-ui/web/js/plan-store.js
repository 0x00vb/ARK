// Every task and note this window shows: the boards of the person's projects, read once and
// shared by Tasks, Notes, Now and Search. What was last read is painted at once and read again
// behind it; a change shows before the runtime answers, and goes back if it is refused.

import { dayFrom, readDue } from "./due.js";
import { needsYou, viewOf } from "./state.js";
import { latestRun } from "./destination.js";

const LAST = "ark.plan.last";
/// Words of notes that could not be saved yet, kept on this computer: note id -> { text, base }.
const DRAFTS = "ark.plan.drafts";
/// The board of tasks that belong to no note.
const LIST = "Tasks";
export const PERSON = "user";

/// The name of the note a task is on; none for the project's own list.
const boardNameOf = (part, item) => {
  const goal = part.boards.find((b) => b.id === item.board)?.goal;
  return goal === LIST ? "" : goal || "";
};

export class PlanStore {
  /// `call(method, params)`, `runtime()`, `loadAgents()`, `hidden()` the hidden folders,
  /// `scopeFilter()` and `target()` the sidebar's picked project, `toast(words)`.
  constructor(deps) {
    this.deps = deps;
    this.parts = new Map();
    this.agents = [];
    this.projects = [];
    this.loaded = false;
    this.listeners = new Set();
    this.removing = new Set();
    this.reading = null;
    this.changes = 0;
  }

  on(fn) {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  changed() {
    for (const fn of this.listeners) fn();
  }

  /// What this computer read last, before anything answers.
  recall() {
    if (this.parts.size) return;
    try {
      const last = JSON.parse(localStorage.getItem(LAST) || "{}")[this.deps.runtime()];
      if (!last) return;
      this.parts = new Map(last.parts);
      this.agents = last.agents;
      this.projects = last.projects;
    } catch { /* nothing kept that can be read: the runtime answers below */ }
  }

  keep() {
    try {
      localStorage.setItem(LAST, JSON.stringify({ [this.deps.runtime()]: { parts: [...this.parts], agents: this.agents, projects: this.projects } }));
    } catch { localStorage.removeItem(LAST); }
  }

  draft(note) {
    return drafts()[note] || null;
  }

  /// Keeps a note's unsaved words, or forgets them (`null`).
  setDraft(note, words) {
    const all = drafts();
    if (words) all[note] = words; else if (note in all) delete all[note]; else return;
    try { localStorage.setItem(DRAFTS, JSON.stringify(all)); } catch (error) { console.warn("plan: a draft was not kept", error); }
  }

  /// Reads every project again; asks at the same time share one read. When the runtime does not
  /// answer, what was known stays and the next ask reads it.
  refresh() {
    this.reading ||= this.read().catch(() => {}).finally(() => { this.reading = null; });
    return this.reading;
  }

  async read() {
    this.recall();
    const [all, listed] = await Promise.all([this.deps.loadAgents(), this.deps.call("projects", {}).catch(() => this.projects)]);
    const hidden = new Set(this.deps.hidden());
    this.agents = this.seen(all);
    this.projects = (listed || []).filter((p) => !hidden.has(p.id)).map(({ id, name, current }) => ({ id, name, current: !!current }));
    const sources = new Map();
    for (const a of this.agents) sources.set(source(a.project, a.place), { project: a.project, place: a.place, away: a.online === false });
    for (const p of this.projects) if (!sources.has(source(p.id))) sources.set(source(p.id), { project: p.id });
    for (const key of this.parts.keys()) if (!sources.has(key)) this.parts.delete(key);
    for (const [key, part] of this.parts) part.away = !!sources.get(key).away;
    await Promise.all([...sources].map(async ([key, s]) => {
      if (!s.away) await this.readOne(s.project, s.place, key);
    }));
    this.loaded = true;
    this.keep();
    this.changed();
  }

  seen(all) {
    const hidden = new Set(this.deps.hidden());
    return all.filter((a) => !a.program && !hidden.has(a.project));
  }

  /// Only the agents again: what they do changes more often than the boards.
  async readAgents() {
    try { this.agents = this.seen(await this.deps.loadAgents()); } catch { return; }
    this.changed();
  }

  async readOne(project, place, key = source(project, place)) {
    const before = this.changes;
    try {
      const got = await this.deps.call("folder_board", { project, op: "list", ...(place ? { place } : {}) });
      // A change made while it was read is newer than the answer.
      if (before !== this.changes && this.parts.has(key)) return;
      const next = { project, place, boards: got.boards || [], items: got.items || [], tasks: got.tasks || {}, away: false };
      if (JSON.stringify(next) === JSON.stringify(this.parts.get(key))) return;
      this.parts.set(key, next);
      this.changed();
    } catch { /* it did not answer: what it last said stays */ }
  }

  /// One orchestrator event: only its own project is read again.
  heard(message) {
    const type = message?.event?.type || "";
    const project = message?.event?.project;
    if (!project || !/^(board|work|task|agent_state)/.test(type)) return;
    const part = this.parts.get(source(project));
    if (type.startsWith("task") && !part?.items.length) return;
    clearTimeout(this.soon);
    (this.stale ||= new Set()).add(project);
    this.soon = setTimeout(() => {
      const stale = this.stale;
      this.stale = null;
      for (const id of stale) if (this.parts.has(source(id))) void this.readOne(id);
    }, 200);
  }

  // ---- reading -------------------------------------------------------------------------------

  /// Whether an item of `part` shows under the project picked in the sidebar.
  shows(part, owner) {
    const picked = this.deps.picked();
    if (!picked) return true;
    const agent = owner && owner !== PERSON ? this.agent(part.project, owner) : null;
    return agent ? this.deps.scopeFilter()(agent) : part.project === (picked.project || picked.id);
  }

  items(all = false) {
    return [...this.parts.values()].flatMap((part) => part.items
      .filter((w) => !this.removing.has(w.id) && (all || this.shows(part, w.owner)))
      .map((w) => ({ ...w, project: part.project, place: part.place, away: !!part.away, boardName: boardNameOf(part, w), ...shownAs(statusOf(w, part.tasks)), question: question(w, part.tasks), run: latestRun(w, (id) => part.tasks[id]) })));
  }

  /// Whether a task is still there, shown under the picked project or not.
  has(id) {
    return [...this.parts.values()].some((part) => part.items.some((w) => w.id === id));
  }

  /// The tasks as a person counts them: work an agent does again and again in the same words is
  /// one, the run that is on or the newest, with all of them in `runs`, newest first.
  once() {
    const groups = new Map();
    for (const w of this.items()) {
      const key = w.owner && w.owner !== PERSON && w.tasks?.length ? source(w.project, w.place) + `\n${w.owner}\n${w.title}` : w.id;
      groups.set(key, [...(groups.get(key) || []), w]);
    }
    return [...groups.values()].map((all) => {
      const runs = all.sort((a, b) => (b.created_ms || 0) - (a.created_ms || 0));
      const now = runs.find((w) => w.status === "ask") || runs.find((w) => w.status === "doing") || runs[0];
      return runs.length > 1 ? { ...now, runs } : now;
    });
  }

  notes() {
    return [...this.parts.values()].flatMap((part) => part.boards
      .filter((b) => b.goal !== LIST && !this.removing.has(b.id) && (this.shows(part, null) || part.items.some((w) => w.board === b.id && this.shows(part, w.owner))))
      .map((b) => ({ ...b, project: part.project, place: part.place, away: !!part.away })))
      .sort((a, b) => (b.created_ms || 0) - (a.created_ms || 0));
  }

  /// What the person decided on a note's tasks, oldest first.
  decisions(note) {
    const part = this.parts.get(source(note.project, note.place));
    return (part?.items || []).filter((w) => w.board === note.id).flatMap((w) => (w.tasks || []).map((id) => part.tasks[id])
      .filter((t) => t?.question?.answer).map((t) => ({ item: w, owner: t.owner, question: t.question })));
  }

  agent(project, name) {
    return this.agents.find((a) => a.project === project && a.name === name);
  }

  /// The agents a task can be given to now, under the picked project.
  mine() {
    const inScope = this.deps.scopeFilter();
    return this.agents.filter((a) => a.online !== false && inScope(a));
  }

  /// Where a new task or note goes, `{ project, place }`: the picked project, else the one in
  /// view; null when nothing takes one now.
  target() {
    const picked = this.deps.picked();
    if (picked?.project) return { project: picked.project };
    if (picked?.place) return homeOf(this.mine().find((a) => a.place === picked.place));
    const own = this.projects.find((p) => p.current) || this.projects[0];
    return own ? { project: own.id } : null;
  }

  /// Where a task of `project` lives once `owner` has it: with the agent that works on it. The
  /// person's own stays on a project's own computer, wherever that is.
  homeFor(item, owner) {
    const agent = owner !== PERSON && this.agent(item.project, owner);
    if (agent) return agent.place;
    return this.agents.some((a) => a.project === item.project && a.place === item.place && a.mirror) ? item.place : undefined;
  }

  projectName(id) {
    return this.projects.find((p) => p.id === id)?.name || this.agents.find((a) => a.project === id)?.project_name || "";
  }

  // ---- changing ------------------------------------------------------------------------------

  /// `at`: anything that names its `project` and `place`, or its own way to `ask`.
  op(at, op, input) {
    if (at.ask) return at.ask(op, input);
    return this.deps.call("folder_board", { project: at.project, op, input, ...(at.place ? { place: at.place } : {}) });
  }

  /// Shows `next` over the item or board at once, asks the runtime, and keeps its answer.
  async over(kind, thing, next, ask, failed = this.deps.toast) {
    const part = this.parts.get(source(thing.project, thing.place));
    const at = () => part[kind].findIndex((x) => x.id === thing.id);
    const before = part[kind][at()];
    if (!before) return false;
    const shown = { ...before, status: undefined, ...next };
    let refused = false;
    this.changes++;
    part[kind][at()] = shown;
    this.changed();
    try {
      const got = await ask();
      // A later change of the same thing shows over this answer.
      if (got?.id && part[kind][at()] === shown) part[kind][at()] = got;
      return true;
    } catch (error) {
      refused = true;
      if (part[kind][at()] === shown) part[kind][at()] = before;
      failed(words(error));
      return false;
    } finally {
      this.changes++;
      this.keep();
      this.changed();
      if (refused) void this.readOne(thing.project, thing.place);
    }
  }

  /// True, or the task as made anew when its new owner is on another computer. `failed(words)`
  /// hears a refusal.
  change(item, change, failed) {
    if (change.owner && (this.homeFor(item, change.owner) || "") !== (item.place || "")) return this.move(item, change, this.homeFor(item, change.owner), failed);
    return this.over("items", item, change, () => this.op(item, "change", { item: item.id, change }), failed);
  }

  /// A comment on a task, on the computer that has it. Throws when it did not go.
  async say(item, words) {
    const said = await this.op(item, "change", { item: item.id, change: { comment: words } });
    this.changes++;
    this.put(item, "items", said);
  }

  changeNote(note, change) {
    return this.over("boards", note, change, () => this.op(note, "board_change", { board: note.id, change }));
  }

  /// A task goes to where its new owner works: made there first, so a failure loses nothing.
  async move(item, change, place, failed = this.deps.toast) {
    const at = { project: item.project, place };
    let made = null;
    this.removing.add(item.id);
    this.changed();
    try {
      const { title, note, due, state } = { ...item, ...change };
      made = await this.add(at, title, { owner: change.owner, ...(note ? { note } : {}), ...(due ? { due } : {}) });
      if (state && state !== made.state) this.put(at, "items", await this.op(at, "change", { item: made.id, change: { state } }));
      await this.op(item, "remove", { item: item.id });
      await this.readOne(item.project, item.place);
      return made;
    } catch (error) {
      // The answer may be lost after it was done: where the task was says. Still there, the new
      // one goes; not known, both stay.
      const left = made && await this.op(item, "list", {}).then((v) => v.items.some((i) => i.id === item.id), () => null);
      if (left === false) {
        await this.readOne(item.project, item.place);
        return made;
      }
      if (left) await this.op(at, "remove", { item: made.id }).then(() => this.readOne(at.project, at.place), () => {});
      failed(words(error));
      return null;
    } finally {
      this.removing.delete(item.id);
      this.changed();
    }
  }

  /// A task goes on the board it names, else on the project's own list.
  async add(at, title, change = {}) {
    const { project, place } = at, part = () => this.parts.get(source(project, place));
    const board = change.board || (part()?.boards.find((b) => b.goal === LIST) || await this.op(at, "board_add", { goal: LIST })).id;
    const made = await this.op(at, "add", { title, ...change, board });
    this.changes++;
    this.put(at, "items", made);
    // Its board may be new.
    if (!part().boards.some((b) => b.id === made.board)) void this.readOne(project, place);
    return { ...made, project, place };
  }

  async addNote(at, goal) {
    const made = await this.op(at, "board_add", { goal });
    this.changes++;
    this.put(at, "boards", made);
    return { ...made, project: at.project, place: at.place };
  }

  put({ project, place }, kind, thing) {
    const key = source(project, place);
    const part = this.parts.get(key) || { project, place, boards: [], items: [], tasks: {} };
    this.parts.set(key, part);
    const at = part[kind].findIndex((x) => x.id === thing.id);
    if (at < 0) part[kind].push(thing); else part[kind][at] = thing;
    this.keep();
    this.changed();
  }

  /// Hands a task to an agent. One to do with a time ahead starts then; else it starts now.
  async give(item, agent) {
    if (item.project !== agent.project) return false;
    if ((item.place || "") !== (agent.place || "")) {
      const made = await this.move(item, { owner: agent.name }, agent.place);
      return !!made && this.give(made, agent);
    }
    const due = readDue(item.due);
    if (item.state === "todo" && due && due.day > dayFrom(0)) return this.change(item, { owner: agent.name, ...(due.at ? {} : { due: startOn(due.day) }) });
    if (!await this.over("items", item, { owner: agent.name, state: "doing", blocked: null }, () => this.op(item, "give", { item: item.id, agent: agent.name }))) return false;
    void this.readOne(item.project, item.place);
    return true;
  }

  /// Hides it now and deletes it once its Undo time is over. Returns the undo.
  remove(thing, op, ms) {
    this.removing.add(thing.id);
    this.changed();
    const back = () => { clearTimeout(timer); removeEventListener("pagehide", send); this.removing.delete(thing.id); this.changed(); };
    const send = async () => {
      clearTimeout(timer);
      removeEventListener("pagehide", send);
      try {
        await this.op(thing, op, op === "remove" ? { item: thing.id } : { board: thing.id });
        this.setDraft(thing.id, null);
        await this.readOne(thing.project, thing.place);
        this.removing.delete(thing.id);
      } catch (error) { back(); this.deps.toast(words(error)); }
    };
    const timer = setTimeout(send, ms);
    addEventListener("pagehide", send);
    return back;
  }
}

function drafts() {
  try { return JSON.parse(localStorage.getItem(DRAFTS)) || {}; } catch { return {}; }
}

const homeOf = (agent) => agent ? { project: agent.project, place: agent.place } : null;
const source = (project, place) => `${project}\n${place || ""}`;

/// The first hour an agent starts work given only a day.
export const startOn = (day) => `${day}T09:00[${Intl.DateTimeFormat().resolvedOptions().timeZone}]`;

const live = (w, tasks) => (w.tasks || []).map((id) => tasks[id]).filter((t) => t && !viewOf(t).ended);
/// The first line of what is asked of the person on a task that waits for them.
export const askedWords = (w) => (w.question?.title || w.question?.request?.line || w.blocked || w.note || "").trim().split("\n")[0];

const question = (w, tasks) => live(w, tasks).find((t) => t.question && !t.question.answer)?.question || null;

/// The runtime's `status`: todo, doing, ask, stopped or done. A change it has not answered yet
/// has none, nor has an older computer's task: the runtime's rule, for those alone.
function statusOf(w, tasks) {
  if (w.status) return w.status;
  if (needsYou(w, (id) => tasks[id], PERSON)) return "ask";
  return w.state === "doing" && !!w.blocked && !!w.tasks?.length && !live(w, tasks).length ? "stopped" : w.state;
}

/// The board has no lane for a stopped task: it is to do, and says it stopped.
const shownAs = (status) => ({ status: status === "stopped" ? "todo" : status, stopped: status === "stopped" });

/// The host's own refusals are plain sentences; anything else did not reach it.
function words(error) {
  const text = String(error?.message || "");
  return /\s/.test(text) && text.length < 160 && !/[{}]|error|fetch|timed? ?out|did not answer|HTTP/i.test(text) ? text[0].toUpperCase() + text.slice(1) : "Not saved. Try again.";
}
