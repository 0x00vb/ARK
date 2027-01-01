// Who the person works with: ARK first, then the app's agents of every folder (ADR 0110). The
// first few are tiles, the rest rows. Everything comes from the host (`agents {all}`); nothing is
// kept here that could drift from the store, except the person's pins and the folders they hid.
// The rail beside the list holds the places: chats, the person's work, their sections and
// plugins, the app's views and the person (profile, which opens Settings).

import { h, icon, clear, $, agentFace, ago, waitingWords } from "./dom.js";
import { bindContextMenu, contextMenu } from "./context-menu.js";
import { draggable } from "./drag.js";
import { registry } from "./ext.js";
import { personName } from "./greeting.js";
import { SETTINGS } from "./settings.js";
import { label as keyLabel } from "./keys.js";
import { cap } from "./text.js";
import { agentBusy } from "./state.js";
import { forget, full, intend, opened, stopped } from "./read-ahead.js";

export const ARK = "ark";
const HIDDEN_PROJECTS = "ark-hidden-projects";
// ARK, then pins, then the most recent, until this many tiles; pins may take it up to MAX_TILES.
const TILES = 2;
const MAX_TILES = 8;
const COLUMNS = 2;
const FACE = { tile: 64, row: 40 };
const WIDTH_KEY = "ark-sidebar-width";
export const WIDTH = { min: 200, max: 400, close: 150 };

// A move that ends in a moment is not said (ADR 0114).
const MOVE_SAID_AFTER = 3000;

export const agentKey = (project, name) => `${project}/${name}`;
export const pinStorageKey = (runtime) => `ark-pins:${runtime}`;

/// The folders the person removed from the sidebar earlier, id to name. Their agents get no
/// tile and their chats stay out of ARK's lists.
export function hiddenProjects() {
  try {
    const entries = JSON.parse(localStorage.getItem(HIDDEN_PROJECTS) || "[]");
    return new Map(Array.isArray(entries)
      ? entries.filter((entry) => entry && typeof entry.id === "string").map((entry) => [entry.id, entry.name || "Project"])
      : []);
  } catch {
    return new Map();
  }
}

function saveHiddenProjects(hidden) {
  try {
    localStorage.setItem(HIDDEN_PROJECTS, JSON.stringify([...hidden].map(([id, name]) => ({ id, name }))));
    return true;
  } catch {
    return false;
  }
}

/// A project is the folder its agents work in (an agent's own folder, else its top folder's);
/// an agent with no folder stays with its top folder. An agent on another computer says its
/// project itself (`home`, ADR 0161): one of this computer's, or one that lives on `place`, known
/// by its id and never by its name or path.
export function projectOf(agent) {
  const home = agent.home;
  if (home?.place) return { id: home.project, name: home.name || "Untitled", place: home.place, folder: home.folder || null };
  if (home) return projectOf({ project: home.project, project_name: home.name, folder: home.folder });
  if (agent.place) return { id: agent.project, name: agent.project_name || "Untitled", place: agent.place, folder: agent.folder || null };
  const folder = typeof agent.folder === "string" && agent.folder ? agent.folder : null;
  if (!folder) return { id: agent.project, name: agent.project_name || "Untitled" };
  return { id: folder, name: folder.split(/[\\/]/).filter(Boolean).pop() || folder };
}

/// Pinned agents of one runtime, in the order they were pinned: `[project, name]` pairs.
/// The project the sidebar shows, per runtime: `{ id, name, project, folder }`, the folder and
/// where a new agent goes there; none: all. Kept so a project with no agent yet reads as itself.
const SCOPE = "ark-project:";
function readScope(runtime) {
  try {
    const saved = JSON.parse(localStorage.getItem(SCOPE + runtime) || "null");
    return saved && typeof saved.id === "string" ? saved : null;
  } catch { return null; }
}
function saveScope(runtime, project) {
  try { if (project) localStorage.setItem(SCOPE + runtime, JSON.stringify(project)); else localStorage.removeItem(SCOPE + runtime); } catch {}
}

export function readPins(runtime) {
  if (!runtime) return [];
  try {
    const pins = JSON.parse(localStorage.getItem(pinStorageKey(runtime)) || "[]");
    return Array.isArray(pins) ? pins.filter((pin) => Array.isArray(pin) && pin.length === 2 && pin.every((part) => typeof part === "string" && part)) : [];
  } catch {
    return [];
  }
}

function writePins(runtime, pins) {
  try {
    if (pins.length) localStorage.setItem(pinStorageKey(runtime), JSON.stringify(pins));
    else localStorage.removeItem(pinStorageKey(runtime));
    return true;
  } catch {
    return false;
  }
}

const reducedMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
const EASE = "cubic-bezier(0.23, 1, 0.32, 1)";


/// A chat shows under its agent while it matters: at work, waiting, with something not seen, or
/// used in the last hours. At most CHATS of them.
const CHATS = 3;
const RECENT = 3 * 3600_000;
/// How long a computer that did not answer is left alone before its chats are asked for again.
const ASK_AGAIN = 60_000;
const URGENCY = { asking: 0, working: 1, new: 2 };
const SAID = { asking: "needs you", working: "working", new: "new" };
const liveChats = (entry) => (Array.isArray(entry.live) ? entry.live : []).map((chat) => ({ ...chat, mark: chat.asking ? "asking" : "working" }));
/// "1 of 3" to see and "3 parts, 1 done" to hear, while a part of the chat works or asks. What
/// failed or stopped is seen too, on a line of its own (`ended`) so the chat keeps its name.
function partsSaid(parts) {
  if (!parts?.some((part) => part.state === "working" || part.state === "needs_you")) return null;
  const count = (state) => parts.filter((part) => part.state === state).length;
  const ended = ["failed", "stopped"].filter(count).map((state) => `, ${count(state)} ${state}`).join("");
  return { short: `${count("done")} of ${parts.length}${ended}`, ended: !!ended, full: `${parts.length} ${parts.length === 1 ? "part" : "parts"}, ${count("done")} done${ended}` };
}
const usedAt = (chat) => (chat.updated_at ? Date.parse(chat.updated_at) : Infinity);
/// A group and an agent program have one chat, which their own row opens.
const hasChats = (entry) => !entry.group && !entry.program && !entry.chat;

/// The folder a path sits in: tells two projects of one name apart.
const parentOf = (path) => String(path || "").split(/[\\/]/).filter(Boolean).at(-2) || "";

/// The grey line of an agent row while there is something to say: it waits for the person,
/// or how many of its chats work. Else the row shows its last answer.
function stateLine(entry, mark) {
  if (mark === "asking") return "Needs you";
  if (mark !== "working") return null;
  // The line names only chats the person can open: work in no listed chat keeps the mark.
  if (!Array.isArray(entry.live)) return "Working";
  const n = entry.live.length;
  return n > 1 ? `${n} working` : n === 1 ? "Working" : null;
}

/// What an agent waits for, when it has one chat at work: with more, it is not known which one waits.
export const waitOf = (entry) => (entry.live?.length > 1 ? null : entry.waiting) || null;

/// What one piece of an agent's work does now, as its rows here say it: the chat at work, when
/// `title` does not name it already, how far its parts are, and how long ago the agent changed.
export function liveLine(entry, title) {
  const chats = liveChats(entry);
  const chat = chats.length === 1 ? chats[0] : chats.find((c) => c.title === title);
  const words = [chat?.title !== title && chat?.title, partsSaid(chat?.parts)?.short].filter(Boolean).join(" · ");
  return { words: words || "Working", when: entry.updated_ms ? ago(entry.updated_ms) : "" };
}

/// The person's own views; an app's views sit at the bottom of the rail.
const MAIN = ["now", "plan", "notes"];
/// Documents is reached from the palette and from links, and listed nowhere.
const UNLISTED = "documents";

/// Opens a menu below its button, as the keyboard does, wherever the pointer pressed.
const under = (target) => ({ type: "keydown", target, defaultPrevented: false, preventDefault() {}, stopPropagation() {} });

export class Sidebar {
  /// `nav` is the window's side of it: `runtime()`, `hasAgents()`, `loadAgents()`, `arkName()`,
  /// `arkFace(size)`, `open(entry)` (false when it could not), `showChats()`, `newChat()`,
  /// `newAgent()`, `newChatWith(entry)`, `history(entry)` and `openView(id, options)`.
  constructor(api, nav) {
    this.api = api;
    this.nav = nav;
    this.list = $("#agents");
    this.note = $("#agents-note");
    this.status = $("#status-ext");
    this.top = $("#sidebar-ext");
    this.settings = $("#open-settings");
    this.views = $("#sidebar-views");
    this.rows = $("#sidebar-rows");
    this.rail = $("#rail");
    this.mainRows = $("#rail-main");
    this.keptRail = $("#rail-kept");
    this.chatsButton = $("#rail-chats");
    this.moreButton = $("#rail-more");
    this.newButton = $("#new-agent");
    this.scopeButton = $("#agents-scope");
    this.agents = null;
    this.failed = false;
    this.order = null;
    this.current = ARK;
    this.pending = null;
    this.working = new Set();
    this.attention = [];
    this.board = 0;
    this.online = true;
    this.hidden = hiddenProjects();
    this.items = new Map();
    this.gen = 0;
    /// Counts what can change ARK's chat list: a chat event, or a connection or the person that came back.
    this.chatChanges = 0;
    this.clickGen = 0;
    this.drawn = false;
    this.placeholders = false;
    this.agentView = false;
    this.typed = { text: "", at: 0 };
    this.recent = new Map();
    this.shown = new Map();
    this.heads = new Map();
    // What waited for the pointer and the focus to leave the list comes in then.
    const settle = () => { if (this.stale && !this.held()) this.draw(); };
    this.list.addEventListener("pointerleave", settle);
    this.list.addEventListener("focusout", () => setTimeout(settle));
    setInterval(() => this.draw(), 60_000);
    this.newButton.addEventListener("click", () => registry.newAgent ? nav.newAgent() : nav.newChat());
    this.scopeButton.addEventListener("click", () => this.scopeMenu());
    this.chatsButton.addEventListener("click", () => nav.showChats());
    this.moreButton.addEventListener("click", (event) => this.moreMenu(event));
    this.rail.addEventListener("keydown", (event) => this.railKeys(event));
    this.rail.addEventListener("focusin", (event) => this.roveRail(event.target.closest("button")));
    new ResizeObserver(() => this.fitRail()).observe(this.keptRail);
    this.settings.addEventListener("click", () => api.openSettings());
    this.list.addEventListener("keydown", (event) => this.keys(event));
    this.list.addEventListener("focusin", (event) => this.rove(event.target.closest(".agent-btn")));
    // The chat a pointer rests on or the keyboard reaches is read before it is opened.
    const aim = (event) => this.aim(event.target.closest?.(".agent-btn")?.dataset.key);
    this.list.addEventListener("pointerover", aim);
    this.list.addEventListener("focusin", aim);
    this.list.addEventListener("pointerleave", () => this.aim());
    addEventListener("focus", () => {
      this.paintProfile();
      // Another program may have written a chat while the window was away.
      this.chatChanges++;
      void this.refresh({ reorder: true });
    });
  }

  setWorking(list) {
    const ids = new Set(list.map((w) => w.session));
    const same = ids.size === this.working.size && [...ids].every((id) => this.working.has(id));
    this.working = ids;
    if (!same) this.draw();
  }

  setAttention(list) {
    this.attention = [...new Map(list.map((item) => [item.id, item])).values()];
    this.draw();
  }

  /// Board items of the shown folder that wait for the person: ARK's tile says so.
  setBoardWaiting(count) {
    if (count === this.board) return;
    this.board = count;
    this.draw();
  }

  /// The host said a chat changed. One agent's chat is not in ARK's list.
  chatsChanged(session) {
    if (session?.startsWith("agent:")) return;
    this.chatChanges++;
    this.draw();
  }

  setOnline(online) {
    if (online && !this.online) this.chatChanges++;
    this.online = online;
    this.list.dataset.offline = String(!online);
    this.draw();
  }

  /// The agent the window shows (`ARK` or `agentKey(project, name)`).
  markAgent(key) {
    this.current = key || ARK;
    if (this.pending === this.current) this.pending = null;
    this.paintCurrent();
  }

  markView(id) {
    this.view = id;
    this.settings.setAttribute("aria-current", String(id === SETTINGS));
    for (const button of this.placeButtons()) {
      if (button.dataset.view === id) button.setAttribute("aria-current", "page");
      else button.removeAttribute("aria-current");
    }
    const view = id && registry.views.get(id);
    if (!id || view?.agentConversation || view?.groupConversation) this.chatsButton.setAttribute("aria-current", "page");
    else this.chatsButton.removeAttribute("aria-current");
    this.fitRail();
    this.paintCurrent();
  }

  /// The buttons that open a view: in the rail, and the notes and files kept over the agents.
  placeButtons() {
    return [...this.rail.querySelectorAll("[data-view]"), ...this.rows.querySelectorAll("[data-view]")];
  }

  /// How many wait behind a place; `hot` when one needs the person.
  countRow(id, count, hot) {
    this.counts = { ...this.counts, [id]: [count, hot] };
    const mark = this.placeButtons().find((row) => row.dataset.view === id)?.lastElementChild;
    if (!mark) return;
    mark.hidden = !count;
    mark.textContent = count > 99 ? "99+" : String(count);
    mark.toggleAttribute("data-hot", !!hot);
    mark.parentElement.setAttribute("aria-label", `${mark.previousElementSibling.textContent}${count ? `, ${count} ${hot ? "waiting for you" : "new"}` : ""}`);
    if (this.keptRail.contains(mark)) this.fitRail();
  }

  /// The app's views (`nav` views of the shown folder), as buttons of the rail.
  setViews(views) {
    clear(this.views);
    clear(this.mainRows);
    for (const view of views) {
      const label = view.nav === true ? view.title : view.nav;
      if (view.row || view.id === UNLISTED) continue;
      const main = MAIN.includes(view.id);
      const button = h(main ? "button.rail-btn.side-row" : "button.rail-btn", {
        type: "button", "data-view": view.id, title: label, "aria-label": label,
        onclick: () => this.nav.openView(view.id),
      }, icon(view.icon || "box"));
      if (main) button.append(h("span.side-row-name", label), h("span.side-row-count", { hidden: true }));
      (main ? this.mainRows : this.views).append(button);
    }
    this.keptDrawn = null;
    this.drawKept();
    for (const [id, [count, hot]] of Object.entries(this.counts || {})) this.countRow(id, count, hot);
  }

  /// What the person keeps, each `{ key, label, icon, view, rail, waits, open, menu, moveTo }`
  /// (`kept.js`): sections and plugins in the rail, notes and files over the agents.
  drawKept() {
    const items = this.nav.kept?.() || [];
    const drawn = JSON.stringify(items.map((item) => [item.key, item.label, item.icon, item.waits]));
    if (drawn === this.keptDrawn) return;
    this.keptDrawn = drawn;
    const old = [...this.keptRail.querySelectorAll(".side-kept"), ...this.rows.querySelectorAll(".side-kept")];
    const tops = new Map(old.map((row) => [row.dataset.key, row.getBoundingClientRect().top]));
    const focused = old.find((row) => row === document.activeElement)?.dataset.key;
    for (const row of old) row.remove();
    for (const item of items) {
      // Sections share one glyph, so in the rail each shows the first letter of its name.
      const letter = [...item.label][0]?.toLocaleUpperCase() || "";
      const glyph = item.rail && item.icon === "sheet"
        ? h("span.rail-letter", { "data-letter": letter, "aria-hidden": "true" })
        : icon(item.icon);
      const row = h(item.rail ? "button.rail-btn.side-row.side-kept" : "button.side-row.side-kept", {
        type: "button", "data-key": item.key, "data-view": item.view || null,
        title: item.label, "aria-label": item.label, onclick: item.open,
      }, glyph, h("span.side-row-name", item.label), h("span.side-row-count", { hidden: true }));
      bindContextMenu(row, item.menu);
      draggable(row, {
        target: (under) => { const over = under.closest?.(".side-kept"); return over && over !== row && over.parentElement === row.parentElement ? { element: over, value: over.dataset.key } : null; },
        drop: (key) => item.moveTo(key),
      });
      if (item.rail) this.moreButton.before(row); else this.rows.append(row);
      if (item.view) this.countRow(item.view, item.waits ? 1 : 0, true);
      const from = tops.get(item.key), by = from === undefined ? 0 : from - row.getBoundingClientRect().top;
      if (by && !matchMedia("(prefers-reduced-motion: reduce)").matches) row.animate([{ translate: `0 ${by}px` }, { translate: "0 0" }], { duration: 150, easing: getComputedStyle(row).getPropertyValue("--ease").trim() || "ease-out" });
      if (item.key === focused) row.focus({ preventScroll: true });
    }
    this.markView(this.view);
  }

  /// What does not fit the window's height goes behind More, from the last section up. Chats,
  /// the app's views and the person are outside it, so they always show.
  fitRail() {
    const rows = [...this.keptRail.querySelectorAll(".rail-btn:not(#rail-more)")];
    for (const row of rows) row.hidden = false;
    this.moreButton.hidden = true;
    const overflows = () => this.keptRail.scrollHeight > this.keptRail.clientHeight;
    if (rows.length && overflows()) {
      this.moreButton.hidden = false;
      for (let i = rows.length - 1; i >= 0 && overflows(); i--) rows[i].hidden = true;
    }
    const behind = rows.filter((row) => row.hidden);
    const waiting = behind.reduce((sum, row) => sum + (Number.parseInt(row.querySelector(".side-row-count[data-hot]:not([hidden])")?.textContent, 10) || 0), 0);
    const name = waiting ? `More, ${waiting} waiting for you` : "More";
    this.moreButton.toggleAttribute("data-attention", waiting > 0);
    this.moreButton.title = name;
    this.moreButton.setAttribute("aria-label", name);
    if (behind.some((row) => row.getAttribute("aria-current") === "page")) this.moreButton.setAttribute("aria-current", "page");
    else this.moreButton.removeAttribute("aria-current");
    this.roveRail(this.rail.contains(document.activeElement) ? document.activeElement : null);
  }

  moreMenu(event) {
    const behind = [...this.keptRail.querySelectorAll(".rail-btn[hidden]:not(#rail-more)")];
    const items = behind.map((row) => ({ label: row.title, current: row.getAttribute("aria-current") === "page", run: () => row.click() }));
    contextMenu(event, this.moreButton, items, { handled: true });
  }

  railButtons() {
    return [...this.rail.querySelectorAll("button")].filter((button) => !button.hidden);
  }

  /// One tab stop for the rail: the focused button, else the current one, else Chats.
  roveRail(target) {
    const buttons = this.railButtons();
    const current = buttons.find((button) => button.matches('[aria-current="page"], [aria-current="true"]'));
    const stop = buttons.includes(target) ? target : current || buttons[0];
    for (const button of this.rail.querySelectorAll("button")) button.tabIndex = button === stop ? 0 : -1;
  }

  railKeys(event) {
    if (event.altKey || event.metaKey || event.ctrlKey) return;
    const buttons = this.railButtons();
    const index = buttons.indexOf(document.activeElement);
    const next = { ArrowDown: index + 1, ArrowUp: index - 1 + buttons.length, Home: 0, End: buttons.length - 1 }[event.key];
    if (index < 0 || next === undefined) return;
    event.preventDefault();
    buttons[next % buttons.length].focus();
  }

  /// The person, from the app's `ark.profile`: their initial and name; else Settings.
  paintProfile() {
    const name = personName();
    const avatar = this.settings.querySelector(".account-avatar");
    avatar.dataset.empty = String(!name);
    avatar.replaceChildren(name ? [...name][0].toLocaleUpperCase() : icon("person"));
    this.settings.querySelector(".profile-name").textContent = name || "Settings";
    this.settings.setAttribute("aria-label", name ? `${name}, account and settings` : "Settings");
  }

  /// Reads the agents again. `reorder` puts them in order again (load, focus, the person's
  /// action); otherwise only marks change and nobody moves.
  async refresh(options) {
    const reorder = !!options?.reorder;
    const gen = ++this.gen;
    this.agentView = !!this.nav.hasAgents();
    if (!this.agentView) {
      this.failed = false;
      this.draw();
      return;
    }
    if (this.agents === null && !this.loading) {
      this.loading = setTimeout(() => {
        this.placeholders = this.agents === null && !this.failed;
        this.draw();
      }, 300);
      this.draw();
    }
    let rows;
    try {
      rows = await this.nav.loadAgents();
    } catch {
      if (gen !== this.gen) return;
      clearTimeout(this.loading);
      this.failed = true;
      this.placeholders = false;
      this.draw();
      if (this.agents === null) this.nav.unread?.();
      return;
    }
    // Groups: several agents in one chat. A runtime without them lists none.
    const groups = await this.nav.loadGroups?.().catch(() => []);
    if (gen !== this.gen) return;
    clearTimeout(this.loading);
    this.placeholders = false;
    this.groups = Array.isArray(groups) ? groups.filter((g) => g && typeof g.id === "string") : [];
    const first = this.agents === null;
    this.failed = false;
    this.agents = Array.isArray(rows) ? rows.filter((row) => row && typeof row.name === "string" && typeof row.project === "string") : [];
    if (first || reorder) this.order = null;
    this.draw();
    this.nav.settled?.(this.arrange(this.entries()));
    // Once a page: the two chats used last, when nothing else is being asked for.
    if (!this.idled && this.agents.length) {
      this.idled = true;
      intend(async () => { for (const entry of this.lately()) { await this.nav.ahead?.(entry); if (full() || stopped()) break; } }, 2000);
    }
  }

  lately() {
    return this.entries().filter((entry) => !entry.ark && !entry.group && !entry.asleep && !entry.place && entry.updated_ms && entry.key !== this.current)
      .sort((a, b) => b.updated_ms - a.updated_ms).slice(0, 2);
  }

  aim(key) {
    if (key === this.aimed) return;
    this.aimed = key;
    const entry = key && this.online ? this.find(key) : null;
    if (!entry || entry.asleep) return forget();
    intend(async () => this.nav.ahead?.(entry));
  }

  /// The folders whose agents show, by name. A new agent of one goes into the top folder whose
  /// folder it is, else into an agent's top folder with the folder as its own.
  projects() {
    const byId = new Map();
    for (const agent of this.agents || []) {
      if (this.hidden.has(agent.project) || this.hidden.has(agent.home?.project)) continue;
      const { id, name, place, folder } = projectOf(agent);
      const seen = byId.get(id) || { id, name, count: 0, agents: [], path: folder || agent.folder || null, ...(place ? { place, online: false } : {}) };
      seen.agents.push(agent.title || agent.name);
      if (place) seen.online ||= agent.online !== false;
      else {
        const own = !agent.home && agent.own_folder;
        if (!seen.project || (seen.folder && !own)) Object.assign(seen, { project: agent.home?.project || agent.project, folder: own ? id : null });
      }
      seen.count++;
      byId.set(id, seen);
    }
    const all = [...byId.values()].sort((a, b) => a.name.localeCompare(b.name));
    for (const p of all) {
      const twins = all.filter((q) => q !== p && q.name === p.name);
      if (!twins.length) continue;
      const parent = parentOf(p.path);
      p.detail = parent && !twins.some((q) => parentOf(q.path) === parent) ? parent : p.agents.slice(0, 2).join(", ");
    }
    return all;
  }

  /// The project the list shows: a picked one that still has agents here, or one made with
  /// New project that has none yet. A pick of a hidden folder is not shown.
  picked() {
    const saved = readScope(this.nav.runtime());
    if (!saved) return null;
    return this.projects().find((p) => p.id === saved.id) || (saved.fresh && typeof saved.project === "string" && !this.hidden.has(saved.project) ? saved : null);
  }

  scope() {
    return this.picked()?.id ?? null;
  }

  /// Whether an agent shows under the picked project, the pick read once.
  scopeFilter() {
    const scope = this.scope();
    return (agent) => this.inScope(agent, scope);
  }

  /// Whether an agent's tile shows under the picked project.
  inScope(agent, scope = this.scope()) {
    if (this.hidden.has(agent.project) || this.hidden.has(agent.home?.project)) return false;
    return !scope || projectOf(agent).id === scope;
  }

  /// Where a new agent goes: the picked project, else the window's own place.
  scopeLocation() {
    const picked = this.picked();
    // A project of another computer: its new agent is made there, through an agent's chat.
    if (picked?.place) {
      const there = (this.agents || []).find((a) => a.online !== false && a.location && projectOf(a).id === picked.id);
      return there ? { ...there.location, picked: true } : null;
    }
    if (!picked?.project) return null;
    return { runtime: this.nav.runtime(), project: picked.project, ...(picked.folder ? { folder: picked.folder } : {}) };
  }

  pick(project) {
    saveScope(this.nav.runtime(), project && { id: project.id, name: project.name, project: project.project, ...(project.folder ? { folder: project.folder } : {}), ...(project.fresh ? { fresh: true } : {}) });
    this.order = null;
    this.draw();
    document.dispatchEvent(new CustomEvent("ark:scope"));
  }

  scopeMenu() {
    const current = this.scope();
    const projects = this.projects();
    // The shown one is checked at the end of its row, as other menus mark theirs.
    const pick = (label, id, project) => ({ label, detail: project?.detail, away: project?.place && !project.online, title: project?.path || null, current: id === current, run: () => this.pick(project) });
    contextMenu(under(this.scopeButton), this.scopeButton, [
      pick("All", null, null),
      ...projects.map((p) => pick(p.name, p.id, p)),
      { label: "New project", apart: true, run: () => void this.newProject() },
    ], { handled: true });
  }

  /// A folder the person picks becomes a project; it is picked and a new agent opens there.
  async newProject() {
    let project;
    try { project = await this.nav.newProject?.(this.scopeButton); }
    catch { this.nav.toast?.("That folder could not be added. Try again."); return; }
    if (!project) return;
    this.pick(project);
    this.nav.newAgent();
  }

  paintScope() {
    const picked = this.agentView ? this.picked() : null;
    // With only agents and none yet, the project menu has nothing to choose between.
    this.scopeButton.hidden = !this.agentView || registry.newAgent?.assistant === false && !this.agents?.length && !picked;
    if (!this.agentView) return;
    const name = picked?.name || "All";
    this.scopeButton.replaceChildren(h("span.agents-scope-name", name), ...(picked?.detail ? [h("span.agents-scope-detail", picked.detail)] : []), icon("chevron-down"));
    this.scopeButton.setAttribute("aria-label", `Project: ${name}${picked?.detail ? `, ${picked.detail}` : ""}`);
    this.scopeButton.title = picked?.path || "";
    // Nothing is made in a project whose computer does not answer.
    this.newButton.disabled = Boolean(registry.newAgent && picked?.place && !picked.online);
    this.newButton.title = this.newWords();
  }

  entries() {
    const name = this.nav.arkName() || "ARK";
    const ark = { key: ARK, ark: true, name, label: name };
    const scope = this.scope();
    const shown = (this.agents || []).filter((agent) => this.inScope(agent, scope));
    const label = (agent) => agent.title || agent.name;
    const seen = new Map();
    for (const agent of shown) seen.set(label(agent).toLocaleLowerCase(), (seen.get(label(agent).toLocaleLowerCase()) || 0) + 1);
    const agents = shown.map((agent) => ({
      ...agent, look: typeof agent.look === "string" ? agent.look : "", key: agentKey(agent.project, agent.name), label: label(agent), twin: seen.get(label(agent).toLocaleLowerCase()) > 1,
    }));
    const looks = new Map(shown.map((agent) => [agentKey(agent.project, agent.name), agent.look || ""]));
    const rows = new Map((this.agents || []).map((agent) => [agentKey(agent.project, agent.name), agent]));
    const groups = (this.groups || []).filter((group) => !scope || (group.members || []).some((m) => projectOf(rows.get(agentKey(m.project, m.agent)) || { project: m.project }).id === scope)).map((group) => ({
      key: `group:${group.id}`, group: true, id: group.id, name: group.name, label: group.name, updated_ms: group.updated_ms,
      members: (group.members || []).map((m) => ({ ...m, look: looks.get(agentKey(m.project, m.agent)) || "" })),
    }));
    // An app whose + makes agents may leave the built-in assistant out: only its agents show.
    return this.nav.assistant() ? [ark, ...agents, ...groups] : [...agents, ...groups];
  }

  pins() {
    return readPins(this.nav.runtime());
  }

  /// ARK, pins in pin order, who needs the person, then latest activity. Kept between reorders:
  /// nobody moves for beginning to ask, and an agent that appears meanwhile goes last.
  arrange(entries) {
    const byKey = new Map(entries.map((entry) => [entry.key, entry]));
    const pinned = this.pins().map(([project, name]) => agentKey(project, name)).filter((key) => byKey.has(key));
    if (!this.order) {
      const rest = entries.filter((entry) => !entry.ark && !pinned.includes(entry.key))
        .sort((a, b) => (URGENCY[this.mark(b)] === URGENCY.asking) - (URGENCY[this.mark(a)] === URGENCY.asking) || (b.updated_ms || 0) - (a.updated_ms || 0) || a.label.localeCompare(b.label));
      this.order = [...(byKey.has(ARK) ? [ARK] : []), ...pinned, ...rest.map((entry) => entry.key)];
    } else {
      this.order = this.order.filter((key) => byKey.has(key));
      for (const entry of entries) if (!this.order.includes(entry.key)) this.order.push(entry.key);
    }
    this.tiles = Math.min(this.order.length, Math.max(TILES, Math.min(MAX_TILES, (byKey.has(ARK) ? 1 : 0) + pinned.length)));
    return this.order.map((key) => byKey.get(key));
  }

  find(key) {
    const entries = this.entries();
    return entries.find((entry) => entry.key === key)
      || [...this.shown.values()].flat().find((entry) => entry.key === key) || null;
  }

  /// Whether the pointer or the keyboard is on the list: no row comes or goes under it.
  held() {
    return this.list.contains(document.activeElement) || (matchMedia("(hover: hover)").matches && this.list.matches(":hover"));
  }

  /// Whether an agent can have a chat to show, so its chats are worth reading.
  wants(entry) {
    if (entry.ark || liveChats(entry).length || entry.asking || Date.now() - (entry.updated_ms || 0) < RECENT) return true;
    return (this.nav.unseen?.() || []).some((item) => item.agent === entry.name && item.project === entry.project);
  }

  /// The chats under an agent, newest first. While the list is held, the same ones stay.
  chatsOf(entry, underTile, held) {
    if (!hasChats(entry)) return [];
    const unseen = new Set((this.nav.unseen?.() || []).map((item) => item.chat));
    const known = new Map((this.recent.get(entry.key)?.rows || []).map((chat) => [chat.id, chat]));
    const live = new Map(liveChats(entry).map((chat) => [chat.id, chat]));
    for (const chat of live.values()) known.set(chat.id, { ...known.get(chat.id), ...chat });
    // A part an agent handed itself has no row: the chat it came from speaks for it.
    const all = [...known.values()].filter((chat) => !chat.part_of).map((chat) => {
      // The listing of agents is the newer word on what is at work.
      const work = Array.isArray(entry.live) ? live.get(chat.id)?.mark : chat.mark;
      // A chat that left `live` has no part at work, whatever an earlier read said.
      const parts = Array.isArray(entry.live) ? live.get(chat.id)?.parts : chat.parts;
      return { ...chat, mark: work || (unseen.has(chat.id) ? "new" : null), progress: partsSaid(parts) };
    });
    const now = Date.now();
    let chats = all.filter((chat) => chat.mark || (chat.turns !== 0 && Number.isFinite(usedAt(chat)) && now - usedAt(chat) < RECENT))
      .sort((a, b) => (URGENCY[a.mark] ?? 3) - (URGENCY[b.mark] ?? 3) || usedAt(b) - usedAt(a))
      .slice(0, CHATS)
      .sort((a, b) => usedAt(b) - usedAt(a));
    if (held) {
      const byId = new Map(all.map((chat) => [chat.id, chat]));
      const before = this.shown.get(entry.key) || [];
      if (chats.map((chat) => chat.id).join() !== before.map((row) => row.chat.id).join()) this.stale = true;
      chats = before.map((row) => byId.get(row.chat.id) || { ...row.chat, mark: null, progress: null });
    }
    const rows = chats.map((chat) => ({ key: `live:${entry.key}:${chat.id}`, agent: entry, chat, label: chat.title || "Chat", underTile }));
    this.shown.set(entry.key, rows);
    return rows;
  }

  /// Reads an open agent's chats again when something happened in it. What was read stays until
  /// the answer comes, also when none comes.
  async readChats(entry) {
    const asks = this.attention.filter((item) => !item.request?.agent).map((item) => item.id);
    const about = entry.ark ? `${this.chatChanges}:${[...this.working]}:${asks}` : JSON.stringify([entry.updated_ms, entry.live, entry.online]);
    const had = this.recent.get(entry.key);
    if (entry.online === false || (had?.about === about && !(had.again <= Date.now()))) return had?.reading;
    const mine = { about, rows: had?.rows };
    this.recent.set(entry.key, mine);
    mine.reading = (async () => {
      try {
        mine.rows = await this.nav.chats(entry);
      } catch {
        mine.again = Date.now() + ASK_AGAIN;
        return false;
      }
      if (this.recent.get(entry.key) === mine) this.draw();
      return true;
    })();
    return mine.reading;
  }

  /// The agents in list order with the chats that matter (board/evidence/orca-threads-20261215):
  /// under a row, right after it; a tile's after the last tile, so the grid keeps its pairs and
  /// arrows keep their order (`keys`).
  withLive(entries) {
    const held = this.held();
    this.stale = false;
    const out = entries.slice(0, this.tiles);
    out.push(...out.flatMap((entry) => this.chatsOf(entry, true, held)));
    for (const entry of entries.slice(this.tiles)) out.push(entry, ...this.chatsOf(entry, false, held));
    return out;
  }

  /// With every project shown and more than one among them, the rows under the tiles are grouped
  /// by project, each group under its name. A picked project's name tops the list. `heads` names
  /// the project that starts at a key.
  byProject(entries) {
    const projectIds = new Set(entries.filter((entry) => !entry.ark && !entry.group).map((entry) => projectOf(entry).id));
    const heads = new Map();
    const title = (p) => (p.detail ? `${p.name} · ${p.detail}` : p.name);
    const picked = this.agentView ? this.picked() : null;
    if (picked) heads.set(entries[0].key, { id: picked.id, name: title(picked) });
    if (picked || projectIds.size < 2) return { entries, heads };
    const names = new Map(this.projects().map((p) => [p.id, title(p)]));
    const name = (entry) => (entry.group ? "" : names.get(projectOf(entry).id) || projectOf(entry).name);
    const id = (entry) => (entry.group ? "" : projectOf(entry).id);
    const rows = entries.slice(this.tiles).sort((a, b) => name(a).localeCompare(name(b)) || id(a).localeCompare(id(b)));
    rows.forEach((entry, i) => {
      if (!entry.group && (i === 0 || id(entry) !== id(rows[i - 1]))) heads.set(entry.key, { id: id(entry), name: name(entry) });
    });
    return { entries: [...entries.slice(0, this.tiles), ...rows], heads };
  }

  mark(entry) {
    if (!this.online) return null;
    if (entry.chat) return entry.chat.mark || null;
    if (entry.ark) {
      if (this.board > 0 || this.attention.some((item) => !item.request?.agent)) return "asking";
      return this.working.size ? "working" : null;
    }
    if (entry.asking || this.attention.some((item) => item.request?.agent === entry.name && (!item.project?.id || item.project.id === entry.project))) return "asking";
    return agentBusy(entry) || entry.running?.length ? "working" : null;
  }

  draw() {
    this.paintScope();
    const { entries: agents, heads } = this.byProject(this.arrange(this.entries()));
    if (this.online) for (const entry of agents) if (hasChats(entry) && this.wants(entry)) void this.readChats(entry);
    const entries = this.withLive(agents);
    const focused = this.list.contains(document.activeElement) ? document.activeElement.closest(".agent-btn")?.dataset.key : null;
    const focusedHead = this.list.contains(document.activeElement) ? document.activeElement.closest(".agents-head-btn") : null;
    const seen = new Set();
    let previous = null;
    const place = (element) => {
      const next = previous ? previous.nextElementSibling : this.list.firstElementChild;
      if (next !== element) this.list.insertBefore(element, next);
      previous = element;
    };
    const headed = new Set([...heads.values()].map((head) => head.id));
    for (const [id, head] of this.heads) if (!headed.has(id)) { this.heads.delete(id); this.drop(head); }
    entries.forEach((entry, index) => {
      let item = this.items.get(entry.key);
      const fresh = !item;
      if (fresh) {
        item = this.item(entry.key);
        item.dataset.id = entry.key;
        this.items.set(entry.key, item);
      }
      this.paint(item, entry, entry.chat ? "live" : index < this.tiles ? "tile" : "row");
      if (heads.has(entry.key)) {
        const { id, name } = heads.get(entry.key);
        const head = this.heads.get(id) || this.head(id);
        head.firstElementChild.textContent = name;
        head.firstElementChild.setAttribute("aria-pressed", String(this.scope() === id));
        this.heads.set(id, head);
        place(head);
      }
      place(item);
      if (fresh && this.drawn && !this.moving) this.enter(item);
      seen.add(entry.key);
    });
    for (const [key, item] of this.items) {
      if (seen.has(key)) continue;
      this.items.delete(key);
      this.drop(item);
    }
    for (const old of this.list.querySelectorAll(".agent-item.placeholder")) old.remove();
    if (this.placeholders && this.agents === null) {
      for (let i = 0; i < 3; i++) this.list.append(h("div.agent-item.placeholder", { "aria-hidden": "true", "data-kind": "tile" }, h("span.agent-face-box", h("span.agent-face-ghost")), h("span.agent-name-ghost")));
    }
    clear(this.note);
    this.note.hidden = !this.failed;
    if (this.failed) this.note.append(h("span", "Agents unavailable"), h("button.agents-retry", { type: "button", onclick: () => void this.refresh({ reorder: true }) }, "Try again"));
    this.drawn = entries.length > 1 || !this.agentView || this.agents !== null;
    this.paintCurrent();
    this.rove(focused ? this.button(focused) : null);
    if (focused) this.button(focused)?.focus({ preventScroll: true });
    focusedHead?.focus({ preventScroll: true });
    $("#reveal-sidebar")?.toggleAttribute("data-attention", entries.some((entry) => this.mark(entry) === "asking"));
  }

  item(key) {
    const button = h("button.agent-btn", { type: "button", tabindex: "-1", "data-key": key });
    button.addEventListener("click", () => void this.open(key));
    bindContextMenu(button, () => this.menu(key));
    return h("div.agent-item", { role: "listitem", "data-key": key }, button);
  }

  face(entry, size) {
    if (entry.group) {
      const small = Math.round(size * 0.7);
      return h("span.group-face", { style: { width: `${size}px`, height: `${size}px` } },
        ...entry.members.slice(0, 2).map((m) => agentFace(m.agent, small, m.look)));
    }
    return entry.ark ? this.nav.arkFace(size) : agentFace(entry.name, size, entry.look);
  }

  paint(item, entry, kind) {
    const button = item.firstElementChild;
    const mark = this.mark(entry);
    if (kind === "live") return this.paintLive(item, entry, mark);
    // Words another computer or the team gave (ADR 0147) are text only and short.
    const given = Boolean(entry.place);
    const label = given ? cap(entry.label, 60) : entry.label;
    const home = entry.twin && projectOf(entry);
    const where = home ? (home.place ? [home.name, this.projects().find((p) => p.id === home.id)?.detail].filter(Boolean).join(" · ") : entry.project_name) : null;
    const when = kind === "row" && entry.updated_ms ? ago(entry.updated_ms) : null;
    // A waiting chat shown under the row already says it: the line keeps the last message.
    const under = this.shown.get(entry.key) || [];
    const said = mark === "asking" && under.some((row) => row.chat.mark === "asking");
    // A row whose every working chat is listed right under it leaves the saying to them.
    const listed = kind === "row" && mark === "working" && entry.live?.length > 0 && entry.live.every((chat) => under.some((row) => row.chat.id === chat.id));
    const ring = listed ? null : mark;
    const sub0 = entry.twin ? where : kind === "row" ? (!said && !listed && stateLine(entry, mark)) || entry.preview : null;
    const sub = given && sub0 ? cap(sub0, 120) : sub0;
    // One chat at work waits for a command: the line says so, also with that chat listed below.
    const waiting = kind === "row" && !entry.twin && mark === "working" && waitOf(entry);
    const signature = JSON.stringify([kind, label, sub, waiting, mark, ring, when, entry.ark ? this.nav.arkFaceKey?.() ?? "" : entry.group ? entry.members.map((m) => m.look) : entry.look]);
    item.dataset.kind = kind;
    button.dataset.name = label.toLocaleLowerCase();
    if (button.dataset.signature !== signature) {
      button.dataset.signature = signature;
      button.replaceChildren(
        h("span.agent-face-box", this.face(entry, FACE[kind]),
          ring ? h("span.agent-mark", { "data-mark": ring }, mark === "asking" ? icon("alert") : null) : null),
        h("span.agent-text", h("span.agent-name", label), when ? h("span.agent-when", when) : null,
          sub || waiting ? h("span.agent-sub", { "data-ask": mark === "asking" && !said && !entry.twin ? "" : null }, waiting ? waitingWords(waiting) : sub) : null));
    }
    const move = this.paintMove(item, entry);
    // An agent whose computer is not answering (ADR 0139) is dimmed; its label says so.
    const away = Boolean(entry.place) && entry.online === false;
    item.toggleAttribute("data-away", away);
    const words = [label, move, entry.twin ? (given ? cap(where, 60) : where) : null, mark === "asking" ? "needs you" : waiting ? waiting.words : mark === "working" ? "working" : null, away ? `${entry.place} is not answering` : null];
    button.setAttribute("aria-label", words.filter(Boolean).join(", "));
    button.title = entry.twin ? `${label}\n${given ? cap(where, 60) : where}` : label;
    button.setAttribute("aria-disabled", String(!this.online));
  }

  /// A move that waits for another computer (ADR 0114): one line under the agent with its one
  /// way out, or the computer that may run it too until dismissed. Returns the line.
  paintMove(item, entry) {
    const move = entry.move;
    const wait = move && !move.why ? move.since_ms + MOVE_SAID_AFTER - Date.now() : 0;
    if (wait > 0 && !this.moveTimer) this.moveTimer = setTimeout(() => { this.moveTimer = null; this.draw(); }, wait);
    const words = move && wait <= 0 ? move.why || `Waiting for ${cap(move.on, 40)}`
      : !move && entry.also_on ? `May also run on ${cap(entry.also_on, 40)}` : "";
    const signature = words && JSON.stringify([words, move?.action]);
    if ((item.dataset.move || "") === signature) return words || null;
    item.querySelector(".agent-move")?.remove();
    if (!words) return void delete item.dataset.move;
    item.dataset.move = signature;
    const other = cap(move?.on || "", 40);
    const action = !move
      ? h("button.btn.small", { type: "button", onclick: () => void this.moveCall(entry, { dismiss: true }) }, "Dismiss")
      : move.action === "cancel"
      ? h("button.btn.small", { type: "button", onclick: () => void this.moveCall(entry, { cancel: true }) }, "Cancel")
      : h("button.btn.small", { type: "button", "aria-haspopup": "menu", onclick: (event) => contextMenu(event, event.currentTarget, [
        { heading: `It may also run on ${other}` },
        { label: "Use it here", run: () => void this.moveCall(entry, { use_here: true }) },
      ], { handled: true }) }, "Use it here");
    item.append(h("div.agent-move", h("span.agent-move-words", words), action));
    return words;
  }

  /// `agent_move` on one agent, then list again.
  async moveCall(entry, params) {
    try {
      await this.api.call("agent_move", { agent: entry.name, project: entry.project, ...params });
    } catch (error) {
      this.api.toast(error.message || String(error));
    }
    await this.refresh({ reorder: true });
  }

  /// An agent on a computer that may be gone for good cannot be deleted there, only taken off
  /// this list.
  removeFromList(entry) {
    return { label: "Remove from list", items: [
      { heading: `It stays on ${cap(entry.place, 40)}` },
      { label: "Remove from list", danger: true, run: async () => {
        try {
          await this.api.call("agent_end", { agent: entry.name, project: entry.project, forget: true });
        } catch (error) {
          this.api.toast(error.message || String(error));
        }
        await this.refresh({ reorder: true });
      } },
    ] };
  }

  /// A chat under its agent: the agent's small face when the agent is a tile (its row is not
  /// right above), the mark of the model it runs on, its title, and one state at the end.
  paintLive(item, entry, mark) {
    const button = item.firstElementChild;
    // The chat's own model, else the one its agent runs on. Without a maker in it, no icon.
    const own = entry.chat.model || (entry.agent.ark ? "" : entry.agent.model) || "";
    const spec = own.includes(":") ? own.replace(":", " ") : "";
    const signature = JSON.stringify(["live", entry.label, mark, entry.underTile, entry.agent.look, spec, !!registry.modelPicker, entry.chat.progress]);
    item.dataset.kind = "live";
    item.dataset.agent = entry.agent.key;
    button.classList.add("agent-live-row");
    button.toggleAttribute("data-under-tile", entry.underTile);
    if (mark) button.dataset.mark = mark;
    else delete button.dataset.mark;
    button.dataset.name = entry.label.toLocaleLowerCase();
    if (button.dataset.signature !== signature) {
      button.dataset.signature = signature;
      const title = h("span.agent-live-title", entry.label);
      const progress = entry.chat.progress;
      const parts = progress ? h("span.agent-live-parts", progress.short) : null;
      button.replaceChildren(...[
        h("span.agent-live-lead", { "aria-hidden": "true" },
          entry.underTile ? h("span.agent-live-face", agentFace(entry.agent.name, 18, entry.agent.look)) : null,
          h("span.agent-live-model", (spec && registry.modelPicker?.mark?.(spec)) || null)),
        ...(progress?.ended ? [h("span.agent-live-text", title, parts)] : [title, parts]),
        h("span.agent-live-state", { "data-state": mark || null, "aria-hidden": "true" }, mark === "asking" ? icon("alert") : null),
      ].filter(Boolean));
    }
    const words = [entry.label, entry.chat.progress?.full, entry.agent.label, SAID[mark]];
    button.setAttribute("aria-label", words.filter(Boolean).join(", "));
    button.title = `${entry.label}\n${entry.agent.label}`;
    button.setAttribute("aria-disabled", String(!this.online));
  }

  /// Faces drawn again (an app gave agents their own look).
  restyle() {
    for (const item of this.items.values()) delete item.firstElementChild.dataset.signature;
    this.draw();
  }

  /// The agent under a dragged thing: `{ element, agent }`, or null.
  agentAt(under) {
    const button = under.closest?.(".sidebar button[data-key]");
    const entry = button && this.find(button.dataset.key);
    return entry && !entry.ark && !entry.group && !entry.chat && !entry.program ? { element: button, agent: entry } : null;
  }

  button(key) {
    return this.items.get(key)?.firstElementChild || null;
  }

  buttons() {
    return [...this.items.values()].filter((item) => item.isConnected).sort((a, b) => a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1).map((item) => item.firstElementChild);
  }

  paintCurrent() {
    // One place is current: a view of the person's work, Settings, or an agent and its chat in view.
    const current = this.pending || (this.view === SETTINGS || MAIN.includes(this.view) || this.view === UNLISTED || registry.views.get(this.view)?.row ? null : this.current);
    const chat = this.nav.chatInView?.();
    const shown = `live:${this.current}:${chat || this.recent.get(this.current)?.rows?.find((row) => row.default)?.id}`;
    for (const [key, item] of this.items) {
      if (key === current || (current === this.current && key === shown)) item.firstElementChild.setAttribute("aria-current", "true");
      else item.firstElementChild.removeAttribute("aria-current");
    }
  }

  /// One tab stop for the whole list: the focused agent, else the current one, else ARK.
  rove(target) {
    const buttons = this.buttons();
    const stop = target && buttons.includes(target) ? target : this.button(this.pending || this.current) || buttons[0];
    for (const button of buttons) button.tabIndex = button === stop ? 0 : -1;
  }

  /// A project's name over its agents: a click shows only that project, a second one all again.
  head(id) {
    const button = h("button.agents-head-btn", { type: "button" });
    button.addEventListener("click", () => {
      const next = this.scope() === id ? null : this.projects().find((p) => p.id === id);
      if (next !== undefined) this.move(() => this.pick(next));
    });
    const head = h("div.agents-head", { role: "heading", "aria-level": "3" }, button);
    head.dataset.id = `head:${id}`;
    return head;
  }

  /// A change of project as one movement: what goes fades where it was, what stays slides to its
  /// new place. It starts from what is on screen, so a second click turns it around.
  move(change) {
    const look = () => new Map([...this.list.querySelectorAll(":scope > [data-id]:not([data-leaving])")].map((element) => [element.dataset.id, element]));
    const snap = (element) => ({ rect: element.getBoundingClientRect(), opacity: Number(getComputedStyle(element).opacity) });
    const before = new Map([...this.list.querySelectorAll(":scope > [data-id]")].map((element) => [element.dataset.id, snap(element)]));
    for (const element of [...this.list.children]) {
      for (const animation of element.getAnimations()) animation.cancel();
      if (element.hasAttribute("data-leaving")) element.remove();
    }
    this.moving = true;
    change();
    this.moving = false;
    const gone = [...this.list.querySelectorAll(":scope > [data-leaving]")];
    for (const element of gone) element.style.position = "absolute";
    const box = this.list.getBoundingClientRect();
    const timing = { duration: 200, easing: EASE };
    for (const element of gone) {
      const { rect, opacity } = before.get(element.dataset.id);
      Object.assign(element.style, { left: `${rect.left - box.left}px`, top: `${rect.top - box.top}px`, width: `${rect.width}px`, height: `${rect.height}px`, margin: "0" });
      element.animate([{ opacity }, { opacity: 0 }], { ...timing, fill: "forwards" }).onfinish = () => element.remove();
    }
    const still = reducedMotion();
    for (const [id, element] of look()) {
      const was = before.get(id);
      const rect = element.getBoundingClientRect();
      const x = was ? was.rect.left - rect.left : 0;
      const y = was ? was.rect.top - rect.top : 0;
      const moved = x !== 0 || y !== 0;
      const opacity = !was || (still && moved) ? 0 : was.opacity;
      if (!moved && opacity === 1) continue;
      const slide = moved && !still;
      element.animate([{ opacity, ...(slide ? { transform: `translate(${x}px, ${y}px)` } : {}) }, { opacity: 1, ...(slide ? { transform: "none" } : {}) }], timing);
    }
  }

  /// Takes an element out of the list; during a `move` it stays for that to fade.
  drop(element) {
    if (!this.moving) return void this.leave(element);
    element.dataset.leaving = "";
    element.inert = true;
  }

  enter(item) {
    if (reducedMotion()) return void item.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 200, easing: EASE });
    item.animate([{ opacity: 0, transform: "translateY(4px)" }, { opacity: 1, transform: "none" }], { duration: 200, easing: EASE });
  }

  leave(item) {
    item.dataset.leaving = "";
    item.inert = true;
    const done = () => item.remove();
    const animation = item.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 120, easing: EASE });
    animation.onfinish = done;
    animation.oncancel = done;
  }

  /// Opens an agent's latest chat. The tile is current at once; the latest click wins.
  async open(key) {
    if (!this.online) return;
    const entry = this.find(key);
    // What arrived asleep has no chat yet.
    if (!entry || entry.asleep) return;
    opened();
    const gen = ++this.clickGen;
    this.pending = key;
    this.paintCurrent();
    let ok;
    try {
      ok = await (entry.chat?.first ? this.nav.newChatWith(entry.agent) : this.nav.open(entry));
    } catch {
      ok = false;
    }
    if (gen !== this.clickGen) return;
    this.pending = null;
    if (ok === false) this.api.toast(`Could not open ${entry.label}. Try again.`);
    this.paintCurrent();
  }

  /// The nth agent (⌘1 to ⌘9).
  openNth(index) {
    const key = this.buttons().filter((button) => !button.classList.contains("agent-live-row"))[index]?.dataset.key;
    if (key) void this.open(key);
  }

  menu(key) {
    const entry = this.find(key);
    if (entry?.chat) return this.menu(entry.agent.key);
    if (!entry || entry.asleep || !this.online) return [];
    if (entry.group) {
      const ctx = { group: { id: entry.id, name: entry.label } };
      return registry.actions.filter((action) => action.where === "group" && (!action.when || action.when(ctx)))
        .map((action) => ({ label: action.label, danger: !!action.danger, run: () => action.run(ctx, window.ark) }));
    }
    const pinned = !entry.ark && this.pins().some(([project, name]) => project === entry.project && name === entry.name);
    return [
      entry.place && entry.online === false && !entry.mirror && this.removeFromList(entry),
      !entry.program && { label: "New chat", run: () => this.nav.newChatWith(entry) },
      { label: "All chats", run: () => this.nav.history(entry) },
      !entry.ark && { label: pinned ? "Unpin" : "Pin", run: () => this.pin(entry, !pinned) },
      ...(entry.ark ? [] : this.agentActions(entry)),
    ].filter(Boolean);
  }

  /// The app's `where: "agent"` actions for one agent's tile.
  agentActions(entry) {
    const ctx = { agent: { name: entry.name, project: entry.project, title: entry.label } };
    return registry.actions
      .filter((action) => action.where === "agent" && (!action.when || action.when(ctx)))
      .map((action) => ({ label: action.label, danger: !!action.danger, run: () => action.run(ctx, window.ark) }));
  }

  pin(entry, on) {
    const runtime = this.nav.runtime();
    const pins = this.pins().filter(([project, name]) => project !== entry.project || name !== entry.name);
    if (on) pins.push([entry.project, entry.name]);
    if (!runtime || !writePins(runtime, pins)) return this.api.toast("Could not save the sidebar preference");
    this.order = null;
    this.draw();
  }

  keys(event) {
    if (event.altKey || event.metaKey || event.ctrlKey) return;
    const buttons = this.buttons();
    const index = buttons.indexOf(document.activeElement);
    if (index < 0) return;
    const tiles = this.tiles;
    const last = buttons.length - 1;
    let next = null;
    const at = event.key === "ArrowLeft" ? this.find(buttons[index].dataset.key) : null;
    if (at?.chat) {
      next = buttons.indexOf(this.button(at.agent.key));
    } else if (event.key === "ArrowRight") next = Math.min(last, index + 1);
    else if (event.key === "ArrowLeft") next = Math.max(0, index - 1);
    else if (event.key === "ArrowDown") {
      if (index >= tiles) next = Math.min(last, index + 1);
      else if (index + COLUMNS < tiles) next = index + COLUMNS;
      else next = tiles <= last ? tiles : Math.floor(index / COLUMNS) < Math.floor((tiles - 1) / COLUMNS) ? tiles - 1 : index;
    } else if (event.key === "ArrowUp") {
      if (index > tiles) next = index - 1;
      else if (index === tiles) next = tiles - 1;
      else next = index >= COLUMNS ? index - COLUMNS : index;
    } else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = last;
    else if (event.key.length === 1 && event.key !== " ") {
      const now = performance.now();
      this.typed.text = now - this.typed.at > 700 ? event.key.toLocaleLowerCase() : this.typed.text + event.key.toLocaleLowerCase();
      this.typed.at = now;
      const text = this.typed.text;
      const repeat = [...text].every((c) => c === text[0]);
      const order = [...buttons.slice(index + 1), ...buttons.slice(0, index + 1)];
      const match = order.find((button) => button.dataset.name?.startsWith(text)) || (repeat ? order.find((button) => button.dataset.name?.startsWith(text[0])) : null);
      if (match) next = buttons.indexOf(match);
      event.stopPropagation();
    }
    if (next === null) return;
    event.preventDefault();
    this.rove(buttons[next]);
    buttons[next].focus();
  }

  /// Show a hidden folder's agents and chats again.
  restore(id) {
    const name = this.hidden.get(id) || "Project";
    this.hidden.delete(id);
    if (!saveHiddenProjects(this.hidden)) {
      this.hidden.set(id, name);
      this.api.toast("Could not save the sidebar preference");
      return;
    }
    this.order = null;
    this.draw();
    this.api.toast(`${name} is shown again`);
  }

  newWords() {
    return registry.newAgent ? "New agent" : `New chat (${keyLabel("⌘N")})`;
  }

  hiddenList() {
    return [...this.hidden];
  }

  /// The app's rows above the agents, its status items, the profile and what + makes. The
  /// profile appears once an app has registered a settings section.
  renderExtensions() {
    this.settings.hidden = !registry.settings.size;
    this.paintProfile();
    this.newButton.setAttribute("aria-label", registry.newAgent ? "New agent" : "New chat");
    this.newButton.title = this.newWords();
    clear(this.top);
    this.top.hidden = !registry.sidebars.length;
    for (const s of registry.sidebars) {
      const el = h("div.sidebar-item", { "data-id": s.id });
      this.top.append(el);
      try { s.render(el, window.ark); } catch (e) { console.error(e); }
    }
    clear(this.status);
    for (const s of registry.statuses) {
      const el = h("div.status-item", { "data-id": s.id });
      this.status.append(el);
      try { s.render(el, window.ark); } catch (e) { console.error(e); }
    }
    if (!!this.nav.hasAgents() !== this.agentView) void this.refresh({ reorder: true });
  }
}

/// The width the person dragged the sidebar to; 0 when none is saved or storage is blocked.
function readWidth() {
  try {
    return Number(localStorage.getItem(WIDTH_KEY)) || 0;
  } catch {
    return 0;
  }
}

/// The sidebar's trailing edge: drag to resize the list beside the rail, drag past the minimum to hide, double click for
/// the default width, arrow keys by 16 px, Home and End to the ends. The width is remembered; `toggle()` shows and hides.
export function sidebarGrip(app, grip, toggle, toast) {
  const set = (px) => {
    const width = Math.round(Math.min(Math.max(px, WIDTH.min), WIDTH.max));
    app.style.setProperty("--project-width", `${width}px`);
    grip.setAttribute("aria-valuenow", String(width));
    return width;
  };
  const save = (width) => {
    try {
      if (width) localStorage.setItem(WIDTH_KEY, String(width));
      else localStorage.removeItem(WIDTH_KEY);
    } catch {
      toast("Could not save the sidebar width");
    }
  };
  grip.setAttribute("aria-valuemin", String(WIDTH.min));
  grip.setAttribute("aria-valuemax", String(WIDTH.max));
  const current = () => String(Math.round(app.querySelector(".side-panel").getBoundingClientRect().width));
  const stored = readWidth();
  if (stored > 0) set(stored);
  else grip.setAttribute("aria-valuenow", current());
  grip.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    event.preventDefault();
    grip.setPointerCapture(event.pointerId);
    app.classList.add("resizing");
    const before = app.querySelector(".side-panel").getBoundingClientRect().width;
    const from = before - event.clientX;
    let width = null;
    let closing = false;
    const gesture = new AbortController();
    const end = (released) => {
      gesture.abort();
      app.classList.remove("resizing");
      app.removeAttribute("data-sidebar-closing");
      if (!released || closing) set(before);
      if (released && closing) toggle();
      else if (released && width) save(width);
      dispatchEvent(new Event("resize"));
    };
    grip.addEventListener("pointermove", (m) => {
      const want = from + m.clientX;
      closing = want < WIDTH.close;
      app.toggleAttribute("data-sidebar-closing", closing);
      if (!closing) width = set(want);
    }, { signal: gesture.signal });
    grip.addEventListener("pointerup", () => end(true), { signal: gesture.signal });
    grip.addEventListener("pointercancel", () => end(false), { signal: gesture.signal });
  });
  grip.addEventListener("dblclick", () => {
    app.style.removeProperty("--project-width");
    save(null);
    dispatchEvent(new Event("resize"));
    requestAnimationFrame(() => grip.setAttribute("aria-valuenow", current()));
  });
  grip.addEventListener("keydown", (event) => {
    const now = Number(grip.getAttribute("aria-valuenow")) || app.querySelector(".side-panel").getBoundingClientRect().width;
    const want = { ArrowRight: now + 16, ArrowLeft: now - 16, Home: WIDTH.min, End: WIDTH.max }[event.key];
    if (want === undefined) return;
    event.preventDefault();
    save(set(want));
    dispatchEvent(new Event("resize"));
  });
}
