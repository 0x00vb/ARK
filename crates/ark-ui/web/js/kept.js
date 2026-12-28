// What the person keeps in the sidebar under the main rows, in their order: sections, notes and
// documents. A preference of this browser for one runtime. A section is there until it is hidden,
// the others once they are shown.

import { kindOf, KIND_ICON } from "./file.js";

const KEY = "ark-rows:";
const SECTION = "section:";

const sameRow = (a, b) => a.kind === b.kind && (a.kind === "file"
  ? a.project === b.project && a.place === b.place && a.path === b.path && a.session === b.session
  : a.id === b.id);

const FIELDS = { section: ["id"], note: ["id"], file: ["project", "place", "path", "session"] };
const valid = (row) => !!FIELDS[row?.kind]?.every((field) => typeof row[field] === "string");

export class Kept {
  /// `runtime()`: its id. `sections()`: the ids of the ones there are. `failed()`: says that
  /// nothing could be written.
  constructor({ runtime, sections, failed }) {
    this.runtime = runtime;
    this.sections = sections;
    this.failed = failed;
    this.listeners = new Set();
    globalThis.addEventListener?.("storage", (e) => { if (e.key === KEY + runtime()) this.changed(); });
  }

  on(fn) { this.listeners.add(fn); return () => this.listeners.delete(fn); }
  changed() { for (const fn of this.listeners) fn(); }

  rows() {
    try {
      const rows = JSON.parse(localStorage.getItem(KEY + this.runtime()));
      return Array.isArray(rows) ? rows.filter(valid) : [];
    } catch { return []; }
  }

  save(rows) {
    try { localStorage.setItem(KEY + this.runtime(), JSON.stringify(rows)); } catch { return false; }
    this.changed();
    return true;
  }

  shown(row) {
    const at = this.rows().find((r) => sameRow(r, row));
    return at ? !at.out : row.kind === "section";
  }

  show(row, on) {
    // Each keeps the place it is seen in; what is shown now goes last.
    const rows = this.order();
    if (row.kind !== "section") return this.save(on ? [...rows, row] : rows.filter((r) => !sameRow(r, row)));
    const next = { kind: "section", id: row.id, ...(on ? {} : { out: true }) };
    return this.save(rows.map((r) => (sameRow(r, row) ? next : r)));
  }

  /// Every row in its order, hidden ones and those of a computer not read yet too; a section
  /// that has no place yet after the others.
  order() {
    const rows = this.rows();
    const named = new Set(rows.filter((r) => r.kind === "section").map((r) => r.id));
    return [...rows, ...this.sections().filter((id) => !named.has(id)).map((id) => ({ kind: "section", id }))];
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

/// What the sidebar draws, in the person's order. `sections()` the ones there are, `note(id)` what
/// a note is now, `open` how each kind opens.
export function keptItems(kept, { sections, note, open }) {
  const listed = new Map(sections().map((s) => [s.section.id, s]));
  const items = kept.order().flatMap((row) => {
    if (row.kind === "section") {
      const { section, offer } = listed.get(row.id) || {};
      if (!section) return [];
      // One with something to keep or discard shows until that is answered.
      if (!offer && !kept.shown(row)) return [];
      return [{ row, label: section.title, icon: "sheet", view: SECTION + row.id, waits: !!offer }];
    }
    if (row.kind === "file") return [{ row, label: row.path.split("/").pop(), icon: KIND_ICON[kindOf(row.path)] || "file" }];
    const found = note(row.id);
    return found ? [{ row, label: found.goal, icon: "file" }] : [];
  });
  const drawn = items.map((item) => item.row);
  const move = (row, to) => { if (to && !kept.move(row, to)) kept.failed(); };
  return items.map((item, i) => ({
    ...item,
    key: JSON.stringify(item.row),
    open: () => open[item.row.kind](item.row),
    moveTo: (key) => move(item.row, items.find((other) => JSON.stringify(other.row) === key)?.row),
    menu: () => [
      i > 0 ? { label: "Move up", run: () => move(item.row, drawn[i - 1]) } : null,
      i < drawn.length - 1 ? { label: "Move down", run: () => move(item.row, drawn[i + 1]) } : null,
      item.waits ? null : kept.item(item.row),
    ],
  }));
}
