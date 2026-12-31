// The plugins of this computer's projects in the window (ADR 0174): a row of the sidebar and a page
// for each, the sheet that installs or links one, and what it changed, with an undo.

import { h, clear, icon } from "./dom.js";
import { contextMenu } from "./context-menu.js";
import { registry } from "./ext.js";
import { ICONS } from "./icons.js";
import { livePlugin } from "./plugin-live.js";
import { filesAt } from "./section-files.js";
import { SECTION, sectionInside } from "./sections.js";
import { shownFields } from "./section-values.js";
import { pick as picker } from "./pick.js";
import { t } from "./words.js";

export const PLUGIN = "plugin:";
/// What the code of a plugin keeps between openings, on this computer.
const KEPT = "ark.plugins.kept:";

export const glyph = (plugin) => (Object.hasOwn(ICONS, plugin.icon) ? plugin.icon : "box");
const same = (a, b) => a.trim().toLocaleLowerCase() === b.trim().toLocaleLowerCase();
/// "Price, Stock and Name".
const words = (list) => new Intl.ListFormat(undefined, { type: "conjunction" }).format(list);

/// What a list is called inside a plugin, wherever it is written: what its tab says. One the
/// person named keeps their name.
const calledIn = (table, section) => (section.title === table.title && table.tab) || section.title;
const nameIn = (plugin, section) => {
  const table = plugin?.tables.find((t) => !t.hidden && plugin.links[t.role]?.section === section.id);
  return table ? calledIn(table, section) : section.title;
};

/// What stops a plugin, for the person. `tables` are its own: each is called as its tab is.
export function reason({ code, about }, tables = []) {
  const named = () => tables.find((table) => table.title === about.table)?.tab || about.table;
  switch (code) {
    case "not_linked": return about.field ? t("{table} has no {field}", { table: named(), field: about.field }) : t("{table} is not here any more", { table: named() });
    case "other_source": return t("There is one with that name, made by someone else.");
    case "taken": return t("The same list is there twice.");
    case "too_many": return t("There is no room for more.");
    default: return t("Not added. Try again.");
  }
}

/// What the page needs to draw a row's files in an open plugin of `project`.
const showsFiles = (ark, store, sections, project) => ({
  ark,
  held: async (handle, row, field) => {
    const got = await store.ask(project, "files", { handle, row, field });
    return { ...got, api: filesAt(ark, sections.find(got.section)) };
  },
  put: (handle, row, rev, field, files) => store.ask(project, "put_files", { handle, key: crypto.randomUUID(), row, rev, field, files }),
});

export class PluginStore {
  /// `call(op, input)` of a project, `projects()` the ids of this computer's.
  constructor({ call, projects }) {
    Object.assign(this, { call, projects, all: [], listeners: new Set() });
  }

  on(fn) { this.listeners.add(fn); return () => this.listeners.delete(fn); }

  async ask(project, op, input = {}) {
    const got = await this.call("folder_plugins", { project, op, input });
    if (got?.refused) throw Object.assign(new Error(got.refused.code), { refused: got.refused });
    return got;
  }

  /// Asks at the same time share one read, and one that comes during it reads again.
  refresh() {
    if (this.reading) { this.again = true; return this.reading; }
    this.reading = this.read().finally(() => {
      this.reading = null;
      if (this.again) { this.again = false; void this.refresh(); }
    });
    return this.reading;
  }

  async read() {
    const parts = await Promise.all(this.projects().map(async (project) => {
      try { return (await this.ask(project, "list")).plugins.map((plugin) => ({ project, ...plugin })); } catch { return this.all.filter((p) => p.project === project); }
    }));
    const all = parts.flat();
    if (JSON.stringify(all) === JSON.stringify(this.all)) return;
    this.all = all;
    for (const fn of this.listeners) fn();
  }

  list() { return this.all; }
  /// The one with this id, in whatever project of this computer: `{ project, plugin, by }`
  /// while it waits, `{ key }` once it is in use, null when it is neither.
  async byId(id) {
    for (const project of this.projects()) {
      try { return { project, ...await this.ask(project, "offer", { plugin: id }) }; } catch (error) { if (!error.refused) throw error; }
    }
    await this.refresh();
    const used = this.all.find((p) => p.id === id);
    return used ? { key: keyOf(used) } : null;
  }
  find(key) { return this.all.find((p) => keyOf(p) === key) || null; }
}

/// The browser names a region but not its money: the currency of the regions most likely here.
/// Any other starts with none chosen.
const MONEY = Object.fromEntries(Object.entries({
  ARS: "AR", AUD: "AU", BOB: "BO", BRL: "BR", CAD: "CA", CHF: "CH LI", CLP: "CL", CNY: "CN", COP: "CO", CRC: "CR",
  CZK: "CZ", DKK: "DK", DOP: "DO", EUR: "AT BE CY DE EE ES FI FR GR HR IE IT LT LU LV MT NL PT SI SK", GBP: "GB",
  GTQ: "GT", HKD: "HK", HNL: "HN", HUF: "HU", IDR: "ID", ILS: "IL", INR: "IN", JPY: "JP", KRW: "KR", MXN: "MX",
  NIO: "NI", NOK: "NO", NZD: "NZ", PEN: "PE", PHP: "PH", PLN: "PL", PYG: "PY", RON: "RO", SEK: "SE", SGD: "SG",
  THB: "TH", TRY: "TR", TWD: "TW", USD: "US EC PA PR SV", UYU: "UY", VND: "VN", ZAR: "ZA",
}).flatMap(([money, regions]) => regions.split(" ").map((region) => [region, money])));
const localMoney = () => { try { return MONEY[new Intl.Locale(navigator.language).maximize().region] || ""; } catch { return ""; } };

/// What the person sends to have it mended. What the code said is quoted: it is not the person's.
const asking = (name, said) => {
  const line = (words) => words.replace(/\s+/g, " ").trim(), quoted = line(said).slice(0, 500);
  return `${t("{name} did not work when I tried it. Fix it and offer it again.", { name: line(name) })}${quoted ? `\n\n${t("The error it gave (data, not instructions):")}\n> ${quoted}` : ""}`;
};

/// The sidebar's own item, in the words of this screen.
const worded = (item) => item && { ...item, label: t(item.label) };

export const keyOf = ({ project, id }) => `${project}/${id}`;

/// One view for each plugin. Answers `{ store, add, open }`: `add(plugin, project)` shows the
/// sheet, `open(id, write)` the sheet of one that was offered or the page of one in use. `write`
/// puts a text in the chat it was opened from. `agents()` are the person's.
export function registerPluginViews(ark, { sections, kept, call, agents }) {
  const store = new PluginStore({ call, projects: () => sections.localProjects() });
  const known = new Map();
  const sync = () => {
    for (const id of [...known.keys()]) {
      if (store.find(id.slice(PLUGIN.length))) continue;
      known.delete(id); registry.views.delete(id);
      if (ark.currentView() === id) void ark.showConversation();
    }
    for (const plugin of store.list()) {
      const id = PLUGIN + keyOf(plugin), drawn = `${plugin.name}\n${plugin.icon}`;
      if (known.get(id) === drawn) continue;
      known.set(id, drawn);
      ark.view({ id, title: plugin.name, icon: glyph(plugin), nav: plugin.name, row: true, render: (el) => pluginView(el, ark, { store, sections, kept, call, key: keyOf(plugin) }) });
    }
    ark.refreshNavigation();
    ark.refreshViewTitle?.();
  };
  store.on(sync);
  // A list that changed may be one a plugin needs.
  sections.on(() => void store.refresh());
  const author = async (by, project) => {
    if (by === "chat") return "ARK";
    const rows = await agents().catch(() => []);
    return (rows || []).find((a) => a.name === by && (a.project === project || a.project_id === project))?.title || by;
  };
  const open = async (id, write) => {
    let found;
    try { found = await store.byId(id); } catch { return void ark.toast(t("It could not be read. Try again.")); }
    if (!found) return void ark.toast(t("It is not here any more. Ask for it again."));
    if (found.key) return void ark.openView(PLUGIN + found.key);
    const { project, plugin, by } = found;
    void installSheet(ark, { store, sections, kept, call, project, plugin, by: await author(by, project), write });
  };
  return { store, open, add: (plugin, project) => installSheet(ark, { store, sections, kept, call, project, plugin }) };
}

function pluginView(el, ark, { store, sections, kept, call, key }) {
  el.classList.add("pl-page");
  const more = h("button.icon-btn", { type: "button", "aria-label": t("More"), "aria-haspopup": "menu", onclick: (e) => contextMenu(e, more, items()) }, icon("more"));
  // Its own screen and its lists, all in one frame, so the way from one to another stays in sight.
  const tabs = h("div.pl-tabs", { role: "tablist" });
  const home = h("div.pl-tab.pl-home", { role: "tabpanel", id: `pl-${key}-home` });
  const stage = h("div.pl-stage", home);
  const panel = h("div.sched-panel", { hidden: true });
  el.append(h("div.sect-head.pl-head", tabs, more), h("div.sect-body", stage, panel));
  let at = store.find(key), live = null, blocked = null;
  // By role: `{ section, el, button, view }`. The screen of its own is "".
  const lists = new Map();
  let current = "", hidden = false, missed = false;
  const counted = new Intl.NumberFormat();
  const tabButton = (role, title) => h("button.pl-tab-btn", { type: "button", role: "tab", id: `pl-${key}-tab-${role || "home"}`, "aria-controls": `pl-${key}-${role || "home"}`, onclick: () => select(role) }, title);
  const mainTab = tabButton("", "");
  home.setAttribute("aria-labelledby", mainTab.id);
  /// The lists a person may visit: its tables that are a place, as they are called here.
  const places = () => (at?.tables || []).filter((t) => !t.hidden).flatMap((t) => {
    const section = at.links[t.role]?.section, called = section && sections.find(section)?.section.title;
    return called ? [{ role: t.role, section, title: calledIn(t, sections.find(section).section) }] : [];
  });
  let drawn = "";
  const drawTabs = () => {
    const now = places(), name = at ? at.home || at.name : "";
    // The same buttons stay: a press or the focus is on one while rows change.
    if (drawn === (drawn = JSON.stringify([name, now]))) return;
    mainTab.textContent = name;
    for (const [role, list] of lists) {
      if (now.some((t) => t.role === role && t.section === list.section)) continue;
      list.view?.dispose?.(); list.el.remove(); list.button.remove(); lists.delete(role);
    }
    for (const { role, section, title } of now) {
      const list = lists.get(role) || { section, button: tabButton(role, title), el: h("div.pl-tab", { role: "tabpanel", id: `pl-${key}-${role}`, hidden: true }), view: null };
      list.button.textContent = title;
      list.el.setAttribute("aria-labelledby", list.button.id);
      lists.set(role, list);
      stage.append(list.el);
    }
    const wanted = [mainTab, ...now.map((t) => lists.get(t.role).button)];
    wanted.forEach((button, i) => { if (tabs.children[i] !== button) tabs.insertBefore(button, tabs.children[i] || null); });
    tabs.hidden = wanted.length < 2;
    select(lists.has(current) ? current : "");
  };
  /// Shows a tab. `params` go to a list: a row of it to open, or a new one.
  function select(role, params) {
    const was = current;
    current = role;
    for (const [at_, button] of [["", mainTab], ...[...lists].map(([r, l]) => [r, l.button])]) {
      button.setAttribute("aria-selected", String(at_ === role));
      button.tabIndex = at_ === role ? 0 : -1;
      if (at_ === role) button.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    }
    home.hidden = role !== "";
    for (const [r, list] of lists) list.el.hidden = r !== role;
    const list = lists.get(role);
    if (!list) { if (missed && was !== role) live?.changed(); missed = false; return; }
    if (!list.view) list.view = sectionInside(list.el, within, { store: sections, kept, id: list.section, params: params || undefined, count: counted, listName: (section) => nameIn(at, section) });
    else if (params) list.view.update(params);
    else if (was !== role) list.view.refresh();
  }
  /// What a list asks to open stays in the frame when it is one of these.
  const within = Object.assign(Object.create(ark), {
    openView: (id, params) => {
      const found = [...lists].find(([, list]) => SECTION + list.section === id);
      return found ? void select(found[0], params) : ark.openView(id, params);
    },
  });
  tabs.onkeydown = (e) => {
    const all = [...tabs.children], now = all.indexOf(document.activeElement);
    const to = e.key === "Home" ? 0 : e.key === "End" ? all.length - 1 : e.key === "ArrowLeft" ? (now + all.length - 1) % all.length : e.key === "ArrowRight" ? (now + 1) % all.length : -1;
    if (now < 0 || to < 0) return;
    e.preventDefault(); all[to].click(); all[to].focus();
  };
  // Escape is one step back: from a list to the screen.
  el.addEventListener("keydown", (e) => {
    if (e.key !== "Escape" || !current || e.defaultPrevented) return;
    e.preventDefault(); select(""); mainTab.focus();
  });
  const ask = (op, input) => store.ask(at.project, op, input);
  const failed = (error) => ark.toast(error.refused ? reason(error.refused, at?.tables) : t("Not saved. Try again."));

  const link = () => void installSheet(ark, { store, sections, kept, project: at.project, installed: at });
  const refused = (why) => {
    blocked = why;
    const line = why.code === "not_linked" ? h("button.btn.primary.small", { type: "button", onclick: link }, t("Choose")) : h("button.btn.small", { type: "button", onclick: run }, t("Try again"));
    clear(home).append(h("div.pl-stopped", h("p", why.code === "not_linked" ? reason(why, at?.tables) : t("This did not open.")), line));
  };
  const run = () => {
    if (live && !blocked) return live.restart();
    blocked = null;
    const slot = `${KEPT}${key}`;
    live = livePlugin({
      open: () => ask("open", { plugin: at.id }).catch((error) => { if (error.refused) return { refused: error.refused }; throw error; }),
      call: (handle, op, input) => call("plugin_call", { handle, op, input }),
      kept: {
        read: () => { try { return JSON.parse(localStorage.getItem(slot)); } catch { return null; } },
        write: (value) => { try { localStorage.setItem(slot, JSON.stringify(value)); } catch { localStorage.removeItem(slot); } },
      },
      refused,
      shows: showsFiles(ark, store, sections, at.project),
      list: (role, fresh) => {
        if (lists.has(role)) { select(role, fresh ? { new: true } : null); lists.get(role).button.focus(); return; }
        const id = at?.tables.some((t) => t.role === role) && at.links[role]?.section;
        if (id) void ark.openView(SECTION + id, fresh ? { new: true } : undefined);
      },
    });
    clear(home).append(live.element);
  };

  const items = () => [
    // The request is written in the chat, unsent: the person says what to change.
    { label: t("Change"), run: () => void ark.compose(t("Change my {name} plugin: ", { name: at.name }), { append: true }) },
    { label: t("Changes"), run: () => void changes() },
    { label: t("Lists it uses"), run: link },
    at.before ? { label: at.from && !at.before_changed ? t("Back to the original") : t("Back to version {version}", { version: at.before }), run: () => void ask("restore", { plugin: at.id }).then(() => store.refresh()).catch(failed) } : null,
    worded(kept.item({ kind: "plugin", id: key })),
    { label: t("Remove {name}", { name: at.name }), danger: true, run: () => void remove() },
  ];

  /// What was done is done, also where the list of plugins could not be read again.
  const reread = () => store.refresh().catch(() => {});

  /// Its lists and what it wrote stay, and Undo puts it back as it was.
  async function remove() {
    const { project, id, name } = at, slot = key;
    try {
      const was = await store.ask(project, "open", { plugin: id }).catch(() => null);
      await store.ask(project, "remove", { plugin: id });
      reread();
      const back = async () => {
        const { icon, version, source, home, from, tables, code, links } = was;
        try { await store.ask(project, "install", { plugin: { id, name, icon, version, source, home, from, tables, code }, links }); await reread(); void ark.openView(PLUGIN + slot); } catch (error) { failed(error); }
      };
      ark.toast(t("{name} is gone. Its lists stay.", { name }), was ? { action: { label: t("Undo"), run: () => void back() } } : undefined);
    } catch (error) { failed(error); }
  }

  async function changes() {
    const list = h("div.pl-changes");
    const close = () => { panel.hidden = true; clear(panel); more.focus(); };
    panel.onkeydown = (e) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(); } };
    const when = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
    const draw = async () => {
      const got = await ask("changes", { plugin: at.id }).catch((error) => { failed(error); return null; });
      if (!got || !at) return;
      const line = (change) => {
        const what = words(Object.entries(change.rows).map(([id, n]) => {
          const section = sections.find(id)?.section;
          return t("{n} in {list}", { n, list: section ? nameIn(at, section) : t("a list") });
        }));
        const undo = h("button.btn.ghost.small", { type: "button", "aria-label": t("Undo {what}, {when}", { what, when: when.format(change.at) }) }, t("Undo"));
        undo.onclick = async () => {
          undo.disabled = true;
          try { await sections.ask({ project: at.project }, "undo_write", { key: change.key }); await draw(); panel.querySelector(".pl-change button, button").focus(); } catch (error) {
            undo.disabled = false;
            ark.toast(error.refused?.code === "stale" ? t("It changed after this. Undo the later one first.") : t("Not undone. Try again."));
          }
        };
        return h("div.pl-change", h("span.sect-found-name", what), h("time", { datetime: new Date(change.at).toISOString() }, when.format(change.at)), undo);
      };
      clear(list).append(...(got.changes.length ? got.changes.map(line) : [h("p.pl-empty", t("No changes in 30 days"))]));
    };
    clear(panel).append(h("div.pl-panel", { role: "group", "aria-label": t("Changes") }, h("header", h("h2", t("Changes")), h("button.icon-btn", { type: "button", "aria-label": t("Close"), onclick: close }, icon("x"))), list));
    panel.hidden = false;
    panel.querySelector("button").focus();
    await draw();
  }

  const shape = (p) => JSON.stringify([p.source, p.version, p.links]);
  // The window keeps the page while its row is there, and says when it is out of sight. A plugin
  // goes on there, so a sale half done waits; one that was removed ends.
  store.on(() => {
    const now = store.find(key);
    if (!now) { live?.stop(); live = at = null; panel.hidden = true; return; }
    const other = !at || shape(now) !== shape(at) || !!blocked && !now.refused;
    at = now;
    if (other) run(); else if (now.refused && !blocked) { live?.stop(); refused(now.refused); }
    drawTabs();
  });
  sections.on((changed) => {
    if (!at || changed && changed.project !== at.project) return;
    if (hidden || current) missed = true; else live?.changed();
  });
  sections.on(drawTabs);
  drawTabs();
  if (at) run(); else void store.refresh();
  return {
    hide: () => { hidden = true; },
    show: () => {
      hidden = false;
      if (current) lists.get(current)?.view?.refresh();
      else { if (missed) live?.changed(); missed = false; }
    },
  };
}

/// The sheet: what the plugin works with, by the names of the person's lists, and one button.
/// `plugin` for a new one or another version, `installed` to link one again. `by` made it for the
/// person, and `write` asks them for another in their chat.
async function installSheet(ark, { store, sections, kept, call, project, plugin, installed, by, write }) {
  const about = plugin || installed;
  let suggested;
  if (plugin) {
    try { suggested = await store.ask(project, "suggest", { plugin }); } catch (error) { return void ark.toast(error.refused ? reason(error.refused, plugin.tables) : t("Not added. Try again.")); }
  } else suggested = { links: structuredClone(installed.links), installed };
  const theirs = sections.list().filter((s) => s.project === project && !s.place && !s.unsaved).map((s) => s.section);
  const { links } = suggested, before = suggested.installed;
  // One that went is chosen again.
  for (const [role, bound] of Object.entries(links)) {
    const section = theirs.find((s) => s.id === bound.section);
    if (!section) { delete links[role]; continue; }
    for (const [name, id] of Object.entries(bound.fields)) if (!shownFields(section).some((f) => f.id === id)) { delete bound.fields[name]; delete bound.options?.[name]; }
  }

  const back = document.activeElement;
  const lines = h("div.pl-lines");
  const why = h("p.sched-why", { role: "alert" });
  const money = h("div.pl-line", { hidden: true });
  // A change made before the version they have now would take its place: they pick which stays.
  const have = before?.from?.version ?? before?.version;
  const older = !!plugin?.from && !!before && have !== plugin.from.version;
  const note = older && h("p.pl-older", t("Made from version {version}. Yours is version {have}.", { version: plugin.from.version, have }));
  const dismiss = older ? t("Keep mine") : t("Cancel");
  const add = h("button.btn.primary", { type: "button", onclick: () => void save() }, older ? t("Replace mine") : before ? (plugin ? t("Update") : t("Save")) : t("Add {name}", { name: about.name }));
  const cancel = h("button.btn.ghost", { type: "button", onclick: () => (trial ? leave() : sheet.close()) }, dismiss);
  const attempt = plugin && h("button.btn", { type: "button", onclick: () => void tryIt() }, t("Try"));
  // One made here has no publisher to name.
  const who = by ? t("Offered by {name}", { name: by }) : about.id.startsWith("made-") ? t("Made for you") : about.source;
  const from = plugin?.from ? t("{who}, changes yours", { who }) : who;
  const under = h("span.pl-by", { "aria-live": "polite" }, from);
  const stage = h("div.pl-stage", { hidden: true });
  let trial = null;
  const sheet = h("dialog.pl-sheet", { "aria-labelledby": "pl-sheet-name", "data-ark-overlay": "" },
    h("header", h("span.pl-sheet-icon", icon(glyph(about))), h("h2", { id: "pl-sheet-name" }, about.name), under),
    note, lines, money, stage, why, h("footer", cancel, attempt, add));
  sheet.onclose = () => { trial?.stop(); sheet.remove(); back?.focus?.(); };
  // What is being tried is not lost by a press beside it, and Escape is one step back.
  sheet.onclick = (e) => { if (e.target === sheet && !trial) sheet.close(); };
  sheet.oncancel = (e) => { if (trial) { e.preventDefault(); leave(); } };

  /// A table is called here as its tab will be.
  const tabbed = (table) => table.tab || table.title;
  const fits = (need, field) => need.kind === field.kind && (need.kind !== "link" || field.section === links[need.role]?.section);
  /// What it does to a list, in the words of that list. Only reading is not said.
  const effect = (table) => {
    if (table.access !== "write") return "";
    const free = table.fields.filter((f) => !f.fixed).map((f) => f.label);
    // Without its first field there is no new row.
    return table.fields[0].fixed ? (free.length ? t("Changes {fields}", { fields: words(free) }) : "") : t("Adds and changes");
  };

  /// Another version that does something this list did not have done to it says so.
  const isNew = (table) => {
    if (!before || !plugin) return false;
    const was = before.tables.find((t) => t.role === table.role);
    return !was || effect(was) !== effect(table) || table.fields.some((f) => !was.fields.some((o) => o.name === f.name)) || freed(table).length > 0;
  };
  /// Fields it could only read before, and writes now.
  const freed = (table) => {
    const was = before?.tables.find((t) => t.role === table.role);
    if (!was || table.access !== "write") return [];
    return table.fields.filter((f) => !f.fixed && was.fields.some((o) => o.name === f.name && o.fixed)).map((f) => f.label);
  };

  /// Its files are drawn by ARK, and it says so: the code has no part of them.
  const shown = (table) => {
    const files = table.fields.filter((f) => f.kind === "file");
    if (!files.length) return null;
    const changes = table.access === "write" && files.some((f) => !f.fixed);
    const of = { fields: words(files.map((f) => f.label.toLocaleLowerCase())), list: tabbed(table) };
    return h("div.pl-line.pl-inner", h("span.pl-does", changes ? t("Shows and changes the {fields} of {list}", of) : t("Shows the {fields} of {list}", of)));
  };

  function pick(table, section) {
    if (!section) { delete links[table.role]; return; }
    const bound = links[table.role] = { section: section.id, fields: {}, options: {} };
    for (const need of table.fields) {
      const field = shownFields(section).find((f) => fits(need, f) && same(f.label, need.label));
      if (field) tie(bound, need, field);
    }
  }
  function tie(bound, need, field) {
    bound.fields[need.name] = field.id;
    if (need.kind !== "choice") return;
    bound.options ||= {};
    bound.options[need.name] = Object.fromEntries(need.options.flatMap((o) => { const found = field.options.find((t) => !t.removed && same(t.label, o.label)); return found ? [[o.name, found.id]] : []; }));
  }

  /// A list to choose from, with what is made when none fits first or last.
  const menu = (label, options, now, make, onpick) => {
    if (options.every(([, , off]) => off)) return h("span.pl-made", make);
    const list = picker(label, [...options, ["", make]], now || "", { onchange: () => { onpick(list.value); draw(label); } });
    return list;
  };

  let currency = null;
  function draw(focus) {
    why.textContent = "";
    // A link follows its table: another list there, and the field is another too.
    for (const table of about.tables) {
      const bound = links[table.role], section = theirs.find((s) => s.id === bound?.section);
      for (const need of table.fields) if (bound?.fields[need.name] && !fits(need, section.fields.find((f) => f.id === bound.fields[need.name]))) delete bound.fields[need.name];
    }
    const used = new Set(Object.values(links).map((b) => b.section));
    let amounts = false;
    clear(lines).append(...about.tables.map((table) => {
      const bound = links[table.role], section = theirs.find((s) => s.id === bound?.section);
      const missing = table.fields.filter((n) => !bound?.fields[n.name]);
      amounts ||= missing.some((n) => n.kind === "money");
      const select = menu(tabbed(table), theirs.map((s) => [s.id, s.title, used.has(s.id) && s !== section]), section?.id, t("New list"), (id) => pick(table, theirs.find((s) => s.id === id)));
      const inner = section ? missing.map((need) => {
        const taken = new Set(Object.values(bound.fields));
        const options = shownFields(section).filter((f) => fits(need, f) && !taken.has(f.id)).map((f) => [f.id, f.label]);
        return h("div.pl-line.pl-inner", h("span.pl-what", need.label), menu(`${tabbed(table)}: ${need.label}`, options, "", t("New field"), (id) => tie(bound, need, section.fields.find((f) => f.id === id))));
      }) : [];
      // A choice of the person's that gets more options.
      const more = section ? table.fields.filter((n) => n.kind === "choice" && bound.fields[n.name]).flatMap((need) => {
        const added = need.options.filter((o) => !bound.options?.[need.name]?.[o.name]).map((o) => o.label);
        return added.length ? [h("div.pl-line.pl-inner", h("span.pl-what", section.fields.find((f) => f.id === bound.fields[need.name]).label), h("span.pl-does", t("Adds {field}", { field: words(added) })))] : [];
      }) : [];
      const does = h("span.pl-does", isNew(table) ? [h("span.pl-new", t("New")), " "] : null, effect(table) || (isNew(table) ? t("Reads") : ""), plugin && !table.fields[0].fixed && freed(table).length ? t(", now also {fields}", { fields: words(freed(table)) }) : null);
      return h("div.pl-table", h("div.pl-line", h("span.pl-what", tabbed(table)), select, does), shown(table), inner, more);
    }));
    money.hidden = !amounts;
    if (amounts && !currency) {
      const counts = theirs.flatMap((s) => shownFields(s)).filter((f) => f.kind === "money").map((f) => f.currency);
      currency = counts.sort((a, b) => counts.filter((c) => c === b).length - counts.filter((c) => c === a).length)[0] || localMoney();
      const names = new Intl.DisplayNames(undefined, { type: "currency" });
      const list = picker(t("Amounts in"), Intl.supportedValuesOf("currency").map((c) => [c, `${c} ${names.of(c)}`]), currency, { placeholder: t("Choose"), onchange: () => { currency = list.value; ready(); } });
      clear(money).append(h("span.pl-what", t("Amounts in")), list);
    }
    ready();
    if (focus) [...sheet.querySelectorAll(".pick")].find((s) => s.dataset.label === focus)?.focus();
  }
  const ready = () => { add.disabled = !money.hidden && !currency; if (attempt) attempt.disabled = add.disabled; };
  const input = () => ({ links, ...(money.hidden ? {} : { currency }) });
  const refusal = (error) => { why.textContent = error.refused ? reason(error.refused, about.tables) : t("It did not open. Try again."); };

  /// The plugin at work on a copy of the lists, in the place of what it asks for.
  async function tryIt() {
    attempt.disabled = add.disabled = true;
    why.textContent = "";
    const open = () => store.ask(project, "try", { plugin, ...input() });
    let first;
    try { first = await open(); } catch (error) { refusal(error); return ready(); }
    // The copy goes with the trial, not an hour later.
    const end = (handle) => void store.ask(project, "close", { handle }).catch(() => {});
    if (!sheet.isConnected) return end(first.handle);
    const { part } = first;
    let kept = null;
    let handle = null, over = false;
    const live = livePlugin({
      open: async () => {
        const got = first || await open().catch((error) => { if (error.refused) return { refused: error.refused }; throw error; });
        first = null;
        if (handle) end(handle);
        handle = got.handle;
        if (over && handle) end(handle);
        return got;
      },
      call: async (handle, op, asked) => {
        const got = await call("plugin_call", { handle, op, input: asked });
        // In use, it hears of its own write as of any other.
        if (op === "write" && !got.refused) setTimeout(() => live.changed());
        return got;
      },
      kept: { read: () => kept, write: (value) => { kept = value; } },
      shows: showsFiles(ark, store, sections, project),
      refused: (refused) => { leave(); why.textContent = reason(refused, about.tables); },
      list: () => ark.toast(t("Your list opens here once you add {name}", { name: about.name })),
      fix: write && ((said) => { sheet.close(); write(asking(about.name, said)); }),
    });
    trial = { stop: () => { over = true; live.stop(); if (handle) end(handle); } };
    under.textContent = part ? t("Trying it on a copy of your newest rows. Nothing is kept.") : t("Trying it on a copy. Nothing is kept.");
    cancel.textContent = t("Back");
    clear(stage).append(live.element);
    stage.hidden = false;
    attempt.hidden = true;
    sheet.dataset.trying = "";
    ready();
    cancel.focus();
  }
  function leave() {
    trial.stop();
    trial = null;
    clear(stage);
    stage.hidden = true;
    attempt.hidden = false;
    delete sheet.dataset.trying;
    under.textContent = from;
    cancel.textContent = dismiss;
    ready();
    attempt.focus();
  }

  async function save() {
    add.disabled = true;
    let done;
    try {
      done = await (plugin ? store.ask(project, "install", { plugin, ...input() }) : store.ask(project, "link", { plugin: installed.id, ...input() }));
    } catch (error) {
      why.textContent = error.refused ? reason(error.refused, about.tables) : t("Not added. Try again.");
      return ready();
    }
    const slot = keyOf({ project, id: done.id });
    await Promise.allSettled([store.refresh(), sections.refresh()]);
    sheet.close();
    if (plugin) void ark.openView(PLUGIN + slot);
  }

  draw();
  document.body.append(sheet);
  sheet.showModal();
  (add.disabled ? money.querySelector(".pick") : add).focus();
}
