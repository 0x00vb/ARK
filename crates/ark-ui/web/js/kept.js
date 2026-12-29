// What the person keeps in the sidebar, in their order: sections, plugins, an app's views,
// notes and documents. A preference of this browser for one runtime. A section and a plugin are
// there until they are hidden, the others once they are shown. A list a plugin works with is on
// the plugin's page, so it is there only once it is shown.

import { kindOf, KIND_ICON } from "./file.js";

const KEY = "ark-rows:";
const SECTION = "section:", PLUGIN = "plugin:";
/// The kinds a row of which may be there without being asked for.
const STANDS = new Set(["section", "plugin"]);
/// Places are buttons of the rail; notes and files are rows of the list.
const inRail = (row) => STANDS.has(row.kind) || row.kind === "view";

const sameRow = (a, b) => a.kind === b.kind && (a.kind === "file"
  ? a.project === b.project && a.place === b.place && a.path === b.path && a.session === b.session
  : a.id === b.id);

const FIELDS = { section: ["id"], plugin: ["id"], view: ["id"], note: ["id"], file: ["project", "place", "path", "session"] };
const valid = (row) => !!FIELDS[row?.kind]?.every((field) => typeof row[field] === "string");

export class Kept {
  /// `runtime()`: its id. `standing()`: `{ kind, id }` of every section and plugin that is there
  /// without being asked for. `failed()`: says that nothing could be written.
  constructor({ runtime, standing, failed }) {
    this.runtime = runtime;
    this.standing = standing;
    this.failed = failed;
    this.listeners = new Set();
    globalThis.addEventListener?.("storage", (e) => { if (e.key === KEY + runtime()) this.changed(); });
  }

  on(fn) { this.listeners.add(fn); return () => this.listeners.delete(fn); }
  changed() { for (const fn of this.listeners) fn(); }

  rows() {
    try {
      const rows = JSON.parse(localStorage.getItem(KEY + this.runtime()));
      // `by` marks what installing a plugin once hid. That is computed now, so it is no choice.
      return Array.isArray(rows) ? rows.filter((row) => valid(row) && !row.by) : [];
    } catch { return []; }
  }

  save(rows) {
    try { localStorage.setItem(KEY + this.runtime(), JSON.stringify(rows)); } catch { return false; }
    this.changed();
    return true;
  }

  shown(row) {
    const at = this.rows().find((r) => sameRow(r, row));
    return at ? !at.out : STANDS.has(row.kind) && this.standing().some((r) => sameRow(r, row));
  }

  show(row, on) {
    // Each keeps the place it is seen in; what is shown now goes last.
    const rows = this.order();
    if (!STANDS.has(row.kind)) return this.save(on ? [...rows, row] : rows.filter((r) => !sameRow(r, row)));
    const next = { kind: row.kind, id: row.id, ...(on ? {} : { out: true }) };
    // One that was just made may not be read yet.
    return this.save(rows.some((r) => sameRow(r, row)) ? rows.map((r) => (sameRow(r, row) ? next : r)) : [...rows, next]);
  }

  /// Every row in its order, hidden ones and those of a computer not read yet too; what
  /// stands and has no place yet after the others.
  order() {
    const rows = this.rows();
    return [...rows, ...this.standing().filter((row) => !rows.some((r) => sameRow(r, row)))];
  }

  /// `row` goes to where `to` is.
  move(row, to) {
    const rows = this.order(), from = rows.findIndex((r) => sameRow(r, row)), at = rows.findIndex((r) => sameRow(r, to));
    if (from < 0 || at < 0 || from === at) return true;
    return this.save(rows.toSpliced(from, 1).toSpliced(at, 0, rows[from]));
  }

  /// The menu's item that shows `row` or hides it.
  item(row) {
    const on = this.shown(row);
    return { label: on ? "Hide from sidebar" : "Show in sidebar", run: () => { if (!this.show(row, !on)) this.failed(); } };
  }
}

/// What the sidebar draws, in the person's order. `sections()`, `plugin(id)` and `view(id)` the ones there are, `note(id)` what
/// a note is now, `open` how each kind opens.
export function keptItems(kept, { sections, plugin, view, note, open }) {
  const listed = new Map(sections().map((s) => [s.section.id, s]));
  const items = kept.order().flatMap((row) => {
    if (row.kind === "section") {
      const { section, offer } = listed.get(row.id) || {};
      if (!section) return [];
      // One with something to keep or discard shows until that is answered.
      if (!offer && !kept.shown(row)) return [];
      return [{ row, label: section.title, icon: "sheet", view: SECTION + row.id, waits: !!offer }];
    }
    if (row.kind === "plugin") {
      const found = kept.shown(row) && plugin(row.id);
      return found ? [{ row, label: found.name, icon: found.icon, view: PLUGIN + row.id }] : [];
    }
    if (row.kind === "view") {
      const found = view(row.id);
      return found ? [{ row, label: found.title, icon: found.icon || "box", view: row.id }] : [];
    }
    if (row.kind === "file") return [{ row, label: row.path.split("/").pop(), icon: KIND_ICON[kindOf(row.path)] || "file" }];
    const found = note(row.id);
    return found ? [{ row, label: found.goal, icon: "file" }] : [];
  });
  const drawn = items.map((item) => item.row);
  const move = (row, to) => { if (to && !kept.move(row, to)) kept.failed(); };
  return items.map((item) => {
    const peers = drawn.filter((row) => inRail(row) === inRail(item.row)), i = peers.indexOf(item.row);
    return {
      ...item,
      key: JSON.stringify(item.row),
      rail: inRail(item.row),
      open: () => open[item.row.kind](item.row),
      moveTo: (key) => move(item.row, items.find((other) => JSON.stringify(other.row) === key)?.row),
      menu: () => [
        i > 0 ? { label: "Move up", run: () => move(item.row, peers[i - 1]) } : null,
        i < peers.length - 1 ? { label: "Move down", run: () => move(item.row, peers[i + 1]) } : null,
        item.waits ? null : kept.item(item.row),
      ],
    };
  });
}
