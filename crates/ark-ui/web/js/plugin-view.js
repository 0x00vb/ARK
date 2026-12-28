// The plugins of this computer's projects in the window (ADR 0174): a row of the sidebar and a page
// for each, the sheet that installs or links one, and what it changed, with an undo.

import { h, clear, icon } from "./dom.js";
import { contextMenu } from "./context-menu.js";
import { registry } from "./ext.js";
import { ICONS } from "./icons.js";
import { livePlugin } from "./plugin-live.js";
import { SECTION } from "./sections.js";
import { shownFields } from "./section-values.js";

export const PLUGIN = "plugin:";
/// What the code of a plugin keeps between openings, on this computer.
const KEPT = "ark.plugins.kept:";

export const glyph = (plugin) => (Object.hasOwn(ICONS, plugin.icon) ? plugin.icon : "box");
const same = (a, b) => a.trim().toLocaleLowerCase() === b.trim().toLocaleLowerCase();
/// "Price, Stock and Name".
const words = (list) => new Intl.ListFormat(undefined, { type: "conjunction" }).format(list);

/// What stops a plugin, for the person.
export function reason({ code, about }) {
  switch (code) {
    case "not_linked": return about.field ? `${about.table} has no ${about.field}` : `${about.table} is not here any more`;
    case "other_source": return "There is one with that name, made by someone else.";
    case "taken": return "The same list is there twice.";
    case "too_many": return "There is no room for more.";
    default: return "Not added. Try again.";
  }
}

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
  find(key) { return this.all.find((p) => keyOf(p) === key) || null; }
}

/// The rows of the sidebar of the lists a plugin uses, in its own order.
const listsOf = ({ tables, links }) => tables.map((t) => ({ kind: "section", id: links[t.role]?.section })).filter((row) => row.id);

export const keyOf = ({ project, id }) => `${project}/${id}`;

/// One view for each plugin. Answers `{ store, add }`: `add(plugin, project)` shows the sheet.
export function registerPluginViews(ark, { sections, kept, call }) {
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
  return { store, add: (plugin, project) => installSheet(ark, { store, sections, kept, project, plugin }) };
}

function pluginView(el, ark, { store, sections, kept, call, key }) {
  el.classList.add("pl-page");
  const more = h("button.icon-btn", { type: "button", "aria-label": "More", "aria-haspopup": "menu", onclick: (e) => contextMenu(e, more, items()) }, icon("more"));
  const stage = h("div.pl-stage");
  const panel = h("div.sched-panel", { hidden: true });
  // What it works with is one press away, so those rows do not fill the sidebar.
  const lists = h("nav.pl-lists", { "aria-label": "Lists" });
  const nameLists = () => clear(lists).append(...listsOf(at || { tables: [], links: {} }).flatMap(({ id }) => {
    const title = sections.find(id)?.section.title;
    return title ? [h("button.btn.ghost.small", { type: "button", onclick: () => void ark.openView(SECTION + id) }, title)] : [];
  }));
  el.append(h("div.sect-head", lists, more), h("div.sect-body", stage, panel));
  let at = store.find(key), live = null, blocked = null;
  const ask = (op, input) => store.ask(at.project, op, input);
  const failed = (error) => ark.toast(error.refused ? reason(error.refused) : "Not saved. Try again.");

  const link = () => void installSheet(ark, { store, sections, kept, project: at.project, installed: at });
  const refused = (why) => {
    blocked = why;
    const line = why.code === "not_linked" ? h("button.btn.primary.small", { type: "button", onclick: link }, "Choose") : h("button.btn.small", { type: "button", onclick: run }, "Try again");
    clear(stage).append(h("div.pl-stopped", h("p", why.code === "not_linked" ? reason(why) : "This did not open."), line));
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
      list: (role) => { const id = at?.tables.some((t) => t.role === role) && at.links[role]?.section; if (id) void ark.openView(SECTION + id); },
    });
    clear(stage).append(live.element);
  };

  const items = () => [
    { label: "Changes", run: () => void changes() },
    { label: "Lists it uses", run: link },
    at.before ? { label: `Back to version ${at.before}`, run: () => void ask("restore", { plugin: at.id }).then(() => store.refresh()).catch(failed) } : null,
    kept.item({ kind: "plugin", id: key }),
    { label: `Remove ${at.name}`, danger: true, run: () => void remove() },
  ];

  /// What was done is done, also where the list of plugins could not be read again.
  const reread = () => store.refresh().catch(() => {});

  /// Its lists and what it wrote stay, and Undo puts it back as it was.
  async function remove() {
    const { project, id, name } = at, slot = key;
    try {
      const was = await store.ask(project, "open", { plugin: id }).catch(() => null);
      const aside = kept.takenBy(slot);
      await store.ask(project, "remove", { plugin: id });
      for (const row of aside) kept.show(row, true);
      reread();
      const back = async () => {
        const { icon, version, source, tables, code, links } = was;
        try { await store.ask(project, "install", { plugin: { id, name, icon, version, source, tables, code }, links }); for (const row of aside) kept.show(row, false, slot); await reread(); void ark.openView(PLUGIN + slot); } catch (error) { failed(error); }
      };
      ark.toast(`${name} is gone. Its lists stay.`, was ? { action: { label: "Undo", run: () => void back() } } : undefined);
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
        const what = words(Object.entries(change.rows).map(([id, n]) => `${n} in ${sections.find(id)?.section.title || "a list"}`));
        const undo = h("button.btn.ghost.small", { type: "button", "aria-label": `Undo ${what}, ${when.format(change.at)}` }, "Undo");
        undo.onclick = async () => {
          undo.disabled = true;
          try { await sections.ask({ project: at.project }, "undo_write", { key: change.key }); await draw(); panel.querySelector(".pl-change button, button").focus(); } catch (error) {
            undo.disabled = false;
            ark.toast(error.refused?.code === "stale" ? "It changed after this. Undo the later one first." : "Not undone. Try again.");
          }
        };
        return h("div.pl-change", h("span.sect-found-name", what), h("time", { datetime: new Date(change.at).toISOString() }, when.format(change.at)), undo);
      };
      clear(list).append(...(got.changes.length ? got.changes.map(line) : [h("p.pl-empty", "No changes in 30 days")]));
    };
    clear(panel).append(h("div.pl-panel", { role: "group", "aria-label": "Changes" }, h("header", h("h2", "Changes"), h("button.icon-btn", { type: "button", "aria-label": "Close", onclick: close }, icon("x"))), list));
    panel.hidden = false;
    panel.querySelector("button").focus();
    await draw();
  }

  const shape = (p) => JSON.stringify([p.version, p.links]);
  // The window keeps the page while its row is there, and says when it is out of sight. A plugin
  // goes on there, so a sale half done waits; one that was removed ends.
  let hidden = false, missed = false;
  store.on(() => {
    const now = store.find(key);
    if (!now) { live?.stop(); live = at = null; panel.hidden = true; return; }
    const other = !at || shape(now) !== shape(at) || !!blocked && !now.refused;
    at = now;
    if (other) run(); else if (now.refused && !blocked) { live?.stop(); refused(now.refused); }
  });
  sections.on((changed) => {
    if (!at || changed && changed.project !== at.project) return;
    if (hidden) missed = true; else live?.changed();
  });
  sections.on(nameLists);
  store.on(nameLists);
  nameLists();
  if (at) run(); else void store.refresh();
  return {
    hide: () => { hidden = true; },
    show: () => { hidden = false; if (missed) live?.changed(); missed = false; },
  };
}

/// The sheet: what the plugin works with, by the names of the person's lists, and one button.
/// `plugin` for a new one or another version, `installed` to link one again.
async function installSheet(ark, { store, sections, kept, project, plugin, installed }) {
  const about = plugin || installed;
  let suggested;
  if (plugin) {
    try { suggested = await store.ask(project, "suggest", { plugin }); } catch (error) { return void ark.toast(error.refused ? reason(error.refused) : "Not added. Try again."); }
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
  const add = h("button.btn.primary", { type: "button", onclick: () => void save() }, before ? (plugin ? "Update" : "Save") : `Add ${about.name}`);
  const cancel = h("button.btn.ghost", { type: "button", onclick: () => sheet.close() }, "Cancel");
  const sheet = h("dialog.pl-sheet", { "aria-labelledby": "pl-sheet-name", "data-ark-overlay": "" },
    h("header", h("span.pl-sheet-icon", icon(glyph(about))), h("h2", { id: "pl-sheet-name" }, about.name), h("span.pl-by", about.source)),
    lines, money, why, h("footer", cancel, add));
  sheet.onclose = () => { sheet.remove(); back?.focus?.(); };
  sheet.onclick = (e) => { if (e.target === sheet) sheet.close(); };

  const fits = (need, field) => need.kind === field.kind && (need.kind !== "link" || field.section === links[need.role]?.section);
  /// What it does to a list, in the words of that list. Only reading is not said.
  const effect = (table) => {
    if (table.access !== "write") return "";
    const free = table.fields.filter((f) => !f.fixed).map((f) => f.label);
    // Without its first field there is no new row.
    return table.fields[0].fixed ? (free.length ? `Changes ${words(free)}` : "") : "Adds and changes";
  };

  /// Another version that does something this list did not have done to it says so.
  const isNew = (table) => {
    if (!before || !plugin) return false;
    const was = before.tables.find((t) => t.role === table.role);
    return !was || effect(was) !== effect(table) || table.fields.some((f) => !was.fields.some((o) => o.name === f.name));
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
    const select = h("select.sched-input", { "aria-label": label }, options.map(([id, text, off]) => h("option", { value: id, disabled: off }, text)), h("option", { value: "" }, make));
    select.value = now || "";
    select.onchange = () => { onpick(select.value); draw(select.getAttribute("aria-label")); };
    return select;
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
      const select = menu(table.title, theirs.map((s) => [s.id, s.title, used.has(s.id) && s !== section]), section?.id, "New list", (id) => pick(table, theirs.find((s) => s.id === id)));
      const inner = section ? missing.map((need) => {
        const taken = new Set(Object.values(bound.fields));
        const options = shownFields(section).filter((f) => fits(need, f) && !taken.has(f.id)).map((f) => [f.id, f.label]);
        return h("div.pl-line.pl-inner", h("span.pl-what", need.label), menu(`${table.title}: ${need.label}`, options, "", "New field", (id) => tie(bound, need, section.fields.find((f) => f.id === id))));
      }) : [];
      // A choice of the person's that gets more options.
      const more = section ? table.fields.filter((n) => n.kind === "choice" && bound.fields[n.name]).flatMap((need) => {
        const added = need.options.filter((o) => !bound.options?.[need.name]?.[o.name]).map((o) => o.label);
        return added.length ? [h("div.pl-line.pl-inner", h("span.pl-what", section.fields.find((f) => f.id === bound.fields[need.name]).label), h("span.pl-does", `Adds ${words(added)}`))] : [];
      }) : [];
      const does = h("span.pl-does", isNew(table) ? [h("span.pl-new", "New"), " "] : null, effect(table) || (isNew(table) ? "Reads" : ""));
      return h("div.pl-table", h("div.pl-line", h("span.pl-what", table.title), select, does), inner, more);
    }));
    money.hidden = !amounts;
    if (amounts && !currency) {
      const counts = theirs.flatMap((s) => shownFields(s)).filter((f) => f.kind === "money").map((f) => f.currency);
      currency = counts.sort((a, b) => counts.filter((c) => c === b).length - counts.filter((c) => c === a).length)[0] || "";
      const names = new Intl.DisplayNames(undefined, { type: "currency" });
      const select = h("select.sched-input", { "aria-label": "Amounts in" }, h("option", { value: "", disabled: true, hidden: true }, "Choose"), Intl.supportedValuesOf("currency").map((c) => h("option", { value: c }, `${c} ${names.of(c)}`)));
      select.value = currency;
      select.onchange = () => { currency = select.value; ready(); };
      clear(money).append(h("span.pl-what", "Amounts in"), select);
    }
    ready();
    if (focus) [...sheet.querySelectorAll("select")].find((s) => s.getAttribute("aria-label") === focus)?.focus();
  }
  const ready = () => { add.disabled = !money.hidden && !currency; };

  async function save() {
    add.disabled = true;
    const input = { links, ...(money.hidden ? {} : { currency }) };
    let done;
    try {
      done = await (plugin ? store.ask(project, "install", { plugin, ...input }) : store.ask(project, "link", { plugin: installed.id, ...input }));
    } catch (error) {
      why.textContent = error.refused ? reason(error.refused) : "Not added. Try again.";
      return ready();
    }
    // The lists made for it are on its page. The person's own stay where they were.
    const slot = keyOf({ project, id: done.id });
    for (const row of listsOf(done)) if (!theirs.some((s) => s.id === row.id)) kept.show(row, false, slot);
    await Promise.allSettled([store.refresh(), sections.refresh()]);
    sheet.close();
    if (plugin) void ark.openView(PLUGIN + slot);
  }

  draw();
  document.body.append(sheet);
  sheet.showModal();
  (add.disabled ? money.querySelector("select") : add).focus();
}
