// The sections of the person's projects, as the window last read them, and the calls that change
// them. The rows of a section are read by the view that shows it.

const LAST = "ark.sections.last";
/// What was typed for a row and not saved: row id, or `new:<section>` -> `{ words: { field: text },
/// sent }`. `sent`: the write of a new row that nobody answered, so it is never made twice.
const DRAFTS = "ark.sections.drafts";

/// The runtime said no, and why: `{ code, about }`. `rows` are the ones that changed first.
export class Refused extends Error {
  constructor({ refused, rows = [] }) {
    super(refused.code);
    Object.assign(this, { refused, rows });
  }
}

const read = (key) => { try { return JSON.parse(localStorage.getItem(key)) || {}; } catch { return {}; } };
const write = (key, value) => { try { localStorage.setItem(key, JSON.stringify(value)); } catch { localStorage.removeItem(key); } };

/// The projects of every computer of the person, by `partKey`: each `{ project, place, location }`,
/// `place` empty here, `location` where its files are when that is not here, `away` when its
/// computer does not answer.
export function partsOf(projects, agents, hiddenFolders) {
  const hidden = new Set(hiddenFolders);
  const far = agents.filter((a) => a.place && a.session).map((a) => ({ project: a.project, place: a.place, location: a.location, away: a.online === false }));
  return new Map([...projects.map((p) => ({ project: p.id, place: "" })), ...far].filter((at) => !hidden.has(at.project)).map((at) => [partKey(at), at]));
}

export const partKey = (at) => `${at.project}\n${at.place || ""}`;

export class SectionStore {
  /// `call(method, params)`, `runtime()`, `loadAgents()`, `hidden()` the hidden folders. A part is
  /// what `partsOf` lists.
  constructor(deps) {
    this.deps = deps;
    this.parts = new Map();
    this.listeners = new Set();
    this.drafts = read(DRAFTS);
  }

  on(fn) { this.listeners.add(fn); return () => this.listeners.delete(fn); }
  /// `at`: the project that changed, none for any of them.
  changed(at, rows = true) { for (const fn of this.listeners) fn(at, rows); }

  recall() {
    if (this.parts.size) return;
    this.parts = new Map(read(LAST)[this.deps.runtime()] || []);
    if (this.parts.size) this.changed(null, false);
  }

  /// Asks at the same time share one read.
  refresh() {
    this.reading ||= this.read().finally(() => { this.reading = null; });
    return this.reading;
  }

  async read() {
    const [listed, agents] = await Promise.all([this.deps.call("projects", {}), this.deps.loadAgents()]).catch(() => []);
    if (!listed) return;
    const all = partsOf(listed, agents, this.deps.hidden());
    for (const key of this.parts.keys()) if (!all.has(key)) this.parts.delete(key);
    for (const [key, at] of all) if (at.away && this.parts.has(key)) this.parts.get(key).away = true;
    await Promise.all([...all.values()].filter((at) => !at.away).map((at) => this.readOne(at)));
    write(LAST, { [this.deps.runtime()]: [...this.parts] });
    this.changed(null);
  }

  /// When a project does not answer, what it last said stays, and reads as old.
  async readOne(at) {
    try {
      const got = await this.ask(at, "list");
      this.parts.set(partKey(at), { at: { project: at.project, place: at.place, location: at.location, chat: got.chat || "" }, sections: got.sections, offers: got.offers, decimals: got.decimals || {} });
    } catch { if (at.place && this.parts.has(partKey(at))) this.parts.get(partKey(at)).away = true; }
  }

  /// An event of another computer names the project as that one does: each of those is read again.
  heard(message) {
    if (message?.event?.type !== "sections") return;
    const all = [...this.parts.values()].map((part) => part.at);
    const known = message.ref ? all.filter((at) => at.place) : [{ project: message.event.project, place: "" }];
    clearTimeout(this.soon);
    this.stale ||= new Map();
    for (const at of known) this.stale.set(partKey(at), at);
    this.soon = setTimeout(async () => {
      const stale = [...this.stale.values()];
      this.stale = null;
      await Promise.all(stale.map((at) => this.readOne(at)));
      write(LAST, { [this.deps.runtime()]: [...this.parts] });
      for (const at of stale) this.changed(at);
    }, 60);
  }

  async ask({ project, place }, op, input = {}) {
    const got = await this.deps.call("folder_sections", { project, op, input, ...(place ? { place } : {}) });
    if (got?.refused) throw new Refused(got);
    return got;
  }

  /// The projects on this computer.
  localProjects() { return [...this.parts.values()].filter((part) => !part.at.place).map((part) => part.at.project); }

  /// Every section, and every new one that waits for the person's Save, by title.
  list() {
    const all = [], known = new Set();
    for (const part of this.parts.values()) {
      const offers = part.offers || [];
      for (const { section, rows } of part.sections || []) {
        const waits = offers.filter((o) => o.offer.section === section.id);
        // One project of another computer can be reached by two of its names.
        if (known.has(section.id)) continue;
        known.add(section.id);
        all.push({ ...part.at, away: !!part.away, section, rows, decimals: part.decimals, offer: waits[0] || null });
      }
      for (const o of offers) if (o.offer.proposal === "new" && o.shape && !known.has(o.shape.id)) all.push({ ...part.at, away: !!part.away, section: o.shape, rows: 0, decimals: part.decimals, offer: o, unsaved: true });
    }
    return all.sort((a, b) => a.section.title.localeCompare(b.section.title, undefined, { sensitivity: "base", numeric: true }));
  }

  find(id) { return this.list().find((s) => s.section.id === id) || null; }

  /// The first rows of every list that hold `words`, as `{ at, row, names }`. A list that does not answer
  /// gives none.
  async search(words) {
    const lists = this.list().filter((s) => !s.unsaved && !s.away && s.rows);
    const found = await Promise.all(lists.map((at) => this.ask(at, "rows", { section: at.section.id, search: words })
      .then((got) => got.rows.slice(0, 5).map((row) => ({ at, row, names: got.names })), () => [])));
    return found.flat();
  }

  /// Writes `ops` once. `key` undoes them.
  async write(at, ops, key = crypto.randomUUID()) {
    await this.ask(at, "write", { key, ops });
    return key;
  }

  draft(id) { return this.drafts[id] || null; }
  setDraft(id, draft) {
    if (draft) this.drafts[id] = draft; else delete this.drafts[id];
    write(DRAFTS, this.drafts);
  }
}
