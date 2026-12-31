// A section: a list the person keeps, with its own fields. One view for every section; what it
// shows comes from the section's own description. What an agent proposes draws in place and
// changes nothing until the person saves it.

import { h, clear, icon } from "./dom.js";
import { NUMBERS } from "./numbers.js";
import { boardCard, boardColumn } from "./board.js";
import { bindContextMenu, contextMenu } from "./context-menu.js";
import { draggable } from "./drag.js";
import { base64 } from "./drop.js";
import { echo, emptyState } from "./empty.js";
import { registry } from "./ext.js";
import { canChart, drawChart, grouping } from "./section-chart.js";
import { rowForm } from "./section-form.js";
import { Refused, partKey } from "./section-store.js";
import { isAmount, isRound, mark, optionOf, options, refusal, show, showNamed, shownFields } from "./section-values.js";
import { pick } from "./pick.js";
import { t } from "./words.js";

/// Whether this person looks at a section as a list, a board or a chart, on this computer.
const LOOK = "ark.sections.look";
/// How the view of a section is called: this and its id.
export const SECTION = "section:";
/// The least a column takes, and what it grows by.
const WIDTH = { text: [120, "1fr"], link: [120, "1fr"], file: [120, "1fr"], choice: [112, "0.7fr"], date: [96, "96px"], number: [96, "110px"], money: [120, "130px"] };
const NAME = 180;
const NARROW = 560;
const MATCHED = "ark.sections.matched:";
const TABLE = /\.(csv|tsv|txt|xls[xmb]?)$/i;
/// The most bytes of a file a list is brought in from. The runtime has the same limit.
const MAX_FILE = 12 << 20;

/// A line of a file that could not be brought in, and why.
function wrongLine({ line, why }, section) {
  const { code, about } = why;
  if (code === "unknown_row") return t("Line {line}: there is no “{about}” to link to", { line, about });
  if (code === "unknown_option") return t("Line {line}: “{about}” is not one of the options", { line, about });
  if (code === "no_key") return t("Line {line}: it has no {about}", { line, about });
  if (code === "taken") return t("Line {line}: “{about}” is there more than once", { line, about });
  return t("Line {line}: {why}", { line, why: refusal(why, section).words });
}

/// The sidebar's own item, in the words of this screen.
const worded = (item) => item && { ...item, label: t(item.label) };

const looks = () => { try { return JSON.parse(localStorage.getItem(LOOK)) || {}; } catch { return {}; } };

/// One view of the window for each section, so the sidebar, Search and the title know it.
export function registerSections(ark, store, kept) {
  const known = new Map();
  const count = new Intl.NumberFormat(NUMBERS);
  const sync = () => {
    const now = new Map(store.list().map((s) => [`${SECTION}${s.section.id}`, s]));
    let moved = false;
    for (const id of known.keys()) {
      if (now.has(id)) continue;
      known.delete(id); registry.views.delete(id); moved = true;
      if (ark.currentView() === id) void ark.showConversation();
    }
    const order = [...now].map(([id, s]) => [id, `${s.section.title}\n${!!s.offer}`]);
    if (!moved && order.length === known.size && order.every(([id, key]) => known.get(id) === key)) return;
    // In the order of the list, so the sidebar's is the same.
    for (const [id, key] of order) {
      const { section, offer } = now.get(id);
      registry.views.delete(id);
      known.delete(id); known.set(id, key);
      ark.view({ id, title: section.title, icon: "sheet", nav: section.title, row: true, waits: !!offer, render: (el, params) => sectionView(el, ark, store, kept, section.id, params, count) });
    }
    if (!order.length) ark.refreshNavigation();
    ark.refreshViewTitle?.();
  };
  store.on(sync);
  sync();
}

/// The view of one section inside another view, as a tab of a plugin.
export const sectionInside = (el, ark, { store, kept, id, params, count, listName }) => sectionView(el, ark, store, kept, id, params, count, listName);

function sectionView(el, ark, store, kept, id, params, count, listName = (section) => section.title) {
  el.classList.add("sect");
  const find = h("input.note-find.sect-find", { type: "search", placeholder: t("Search"), "aria-label": t("Search"), spellcheck: "false" });
  const views = h("div.segs", { role: "group", "aria-label": t("View"), hidden: true }, [["list", t("List")], ["board", t("Board")], ["chart", t("Chart")]].map(([v, words]) => h("button.seg", { type: "button", "data-shows": v, onclick: () => setLook(v) }, words)));
  const more = h("button.icon-btn", { type: "button", "aria-label": t("More"), "aria-haspopup": "menu", onclick: (e) => contextMenu(e, more, moreItems()) }, icon("more"));
  const add = h("button.btn.primary.small", { type: "button", onclick: () => openRow(null) }, t("New"));
  const only = h("button.sect-only", { type: "button", hidden: true, onclick: () => leavePart() });
  const head = h("div.sect-head", find, only, views, more, add);
  const table = h("div.sect-table", { role: "grid" });
  const lanes = h("div.bd-cols.sect-cols", { hidden: true });
  const figure = h("div.sect-chart", { hidden: true });
  const stage = h("div.sect-stage", { hidden: true });
  const matches = h("div.sect-matches", { hidden: true });
  const bar = h("div.sect-bar", { hidden: true });
  const panel = h("div.sched-panel", { hidden: true });
  const said = h("div.sr-only", { role: "status" });
  const chosen = h("input", { type: "file", accept: ".csv,.tsv,.txt,text/csv,.xlsx,.xlsm", hidden: true });
  el.append(head, matches, h("div.sect-body", table, lanes, figure, stage, panel), bar, said, chosen);

  let at = store.find(id), found = null, sort = null, form = null, last = null, bring = null, landing = null;
  // The part of a chart whose rows are shown, and what the chart was drawn from.
  let part = null, charted = null;
  let alive = true, asked = 0, width = 0, opener = null, seen = new Map(), reading = false;

  const ask = (op, input) => store.ask(at, op, input);
  /// What the list is called where it is shown.
  const titled = () => listName(at.section);
  const by = () => ({ names: (bring || found)?.names || {}, decimals: at.decimals });
  const failed = (error) => ark.toast(error instanceof Refused ? refusal(error.refused, at.section).words : t("Not saved. Try again."));
  /// The section as it is, or as it would be once the person saves what is offered.
  const drawn = () => (at.offer?.shape && !bring ? at.offer.shape : at.section);
  const isNew = (field) => !at.unsaved && !at.section.fields.some((f) => f.id === field.id && !f.removed);
  const groups = () => shownFields(at.section).filter((f) => f.kind === "choice");
  const group = () => groups().find((f) => f.id === at.section.view?.by) || groups()[0] || null;
  const looksLike = () => ["list", ...(group() ? ["board"] : []), ...(canChart(at.section) ? ["chart"] : [])];
  const look = () => {
    if (bring || at.unsaved) return "list";
    const wanted = part?.look || looks()[id] || at.section.view?.view;
    return looksLike().includes(wanted) ? wanted : "list";
  };
  const nameOf = (row) => show(shownFields(at.section)[0], row.values[shownFields(at.section)[0].id]);

  function setLook(v) {
    // The rows of a mark can be seen as a list or a board; the chart is the way back.
    if (part && v !== "chart") { part.look = v; draw(); return; }
    localStorage.setItem(LOOK, JSON.stringify({ ...looks(), [id]: v }));
    if (part) return leavePart();
    // A chart has no rows and the others have no groups.
    if (v === "chart" || charted) void load(); else draw();
  }

  function takePart(field, value, words) {
    part = { field, part: value, words, look: "list", from: figure.querySelector('.chart-band[tabindex="0"]')?.dataset.at };
    void load().then(() => only.focus());
  }

  function leavePart() {
    const from = part.from;
    part = null;
    void load().then(() => requestAnimationFrame(() => figure.querySelector(`[data-at="${from}"]`)?.focus()));
  }

  /// Whether its first read has ended, well or not.
  let read = false;
  /// Reads the rows from the start, or the next page. What was shown stays until they come.
  async function load(after = null) {
    if (!at || at.unsaved) {
      const rows = (at?.offer.offer.rows || []).map((values) => ({ values }));
      found = { rows, names: at?.offer.names || {}, totals: {}, counts: {}, count: rows.length, more: false };
      draw();
      return;
    }
    const mine = ++asked;
    reading = true;
    const wanted = after ? 0 : found?.rows.length || 0;
    const input = (last) => ({ section: id, search: find.value.trim(), ...(sort ? { sort } : {}), ...(part ? { part: { field: part.field, part: part.part } } : {}), ...(last ? { after: last } : {}) });
    try {
      const how = look() === "chart" ? grouping(at.section) : null;
      const got = how && await ask("groups", { section: id, search: find.value.trim(), group: how });
      let next = got ? { rows: [], names: {}, counts: {}, count: got.count, totals: got.totals, more: false } : await ask("rows", input(after));
      if (after) next = { ...next, rows: [...found.rows, ...next.rows], names: { ...found.names, ...next.names } };
      // As many as were on screen, so a change elsewhere does not take the place of the person.
      while (next.more && next.rows.length < wanted && mine === asked) {
        const page = await ask("rows", input(next.rows.at(-1).id));
        next = { ...page, rows: [...next.rows, ...page.rows], names: { ...next.names, ...page.names } };
      }
      if (mine !== asked || !alive) return;
      read = true;
      found = next;
      charted = got && { how, got };
      el.dataset.old = String(!!at.away);
      draw();
    } catch (error) {
      if (mine !== asked || !alive) return;
      el.dataset.old = String(!!found);
      read = true;
      draw();
      // Only the person can fix this one.
      if (!found && error.message?.startsWith("Update ARK")) { table.hidden = true; stage.hidden = false; stage.replaceChildren(emptyState({ line: error.message })); }
      clearTimeout(load.again);
      load.again = setTimeout(() => { if (alive && !el.closest("[hidden]")) void load(); }, 3000);
    } finally { if (mine === asked) reading = false; }
  }

  // ---- changes -------------------------------------------------------------------------------

  async function write(ops, words = "") {
    try {
      const key = await store.write(at, ops);
      done(key, words);
      return true;
    } catch (error) { failed(error); await load(); return false; }
  }

  function done(key, words) {
    last = key;
    if (words) ark.toast(words, { action: { label: t("Undo"), run: () => void undo(key) } });
    void load();
  }

  async function undo(key = last) {
    if (!key) return;
    if (key === last) last = null;
    try { await ask("undo_write", { key }); } catch (error) {
      ark.toast(error instanceof Refused && error.refused.code === "stale" ? t("Someone changed it after. It stays.") : t("Not undone. Try again."));
    }
    void load();
  }

  async function removeRow(row) {
    if (at.away) return;
    const next = rowAt(row.id)?.nextElementSibling || rowAt(row.id)?.previousElementSibling;
    close();
    landing = next?.dataset.id || null;
    await write([{ op: "remove", row: row.id, rev: row.rev }], t("{name} deleted", { name: nameOf(row) }));
  }

  async function shape(run, undone, words) {
    try {
      await run();
      ark.toast(words, { action: { label: t("Undo"), run: () => void undone().catch(failed) } });
    } catch (error) { failed(error); }
  }

  const amounts = () => shownFields(at.section).filter(isAmount);
  const total = (field) => shape(async () => {
    const { offer } = await ask("offer", { proposal: "edit", section: id, base_rev: at.section.rev, changes: [{ change: "set_total", id: field.id, total: !field.total }] });
    await ask("save", { offer: offer.id });
  }, () => ask("undo", { section: id }), field.total ? t("No total of {field}", { field: field.label }) : t("{field} adds up", { field: field.label }));

  const removeSection = () => shape(() => ask("remove", { section: id }), () => ask("undo", { section: id }), t("{name} deleted", { name: titled() }));

  async function takeOffer(offer, save) {
    try {
      const got = await ask(save ? "save" : "discard", { offer: offer.offer.id });
      if (save && got.section) ark.toast(t("Saved"), { action: { label: t("Undo"), run: () => void ask("undo", { section: id }).catch(failed) } });
      await store.readOne(at);
      store.changed(at);
      // A new section gets its own id when it is saved.
      if (save && got.section && got.section.id !== id) ark.openView(`${SECTION}${got.section.id}`);
    } catch (error) { failed(error); }
  }

  async function exportRows() {
    try {
      const { name, text } = await ask("export", { section: id });
      const url = URL.createObjectURL(new Blob([text], { type: "text/csv" }));
      h("a", { href: url, download: name }).click();
      setTimeout(() => URL.revokeObjectURL(url), 10000);
    } catch { ark.toast(t("Not exported. Try again.")); }
  }

  const moreItems = () => [
    last && !at.away ? { label: t("Undo last change"), run: () => void undo() } : null,
    at.away ? null : { label: t("Import"), run: () => chosen.click() },
    found?.count ? { label: t("Export"), run: () => void exportRows() } : null,
    amounts().length && !at.away && !at.offer ? { label: t("Totals"), items: () => amounts().map((f) => ({ label: f.label, current: !!f.total, run: () => void total(f) })) } : null,
    { label: t("Change with ARK"), run: () => void ark.compose(t("In “{title}”: ", { title: at.section.title })) },
    at.offer ? null : worded(kept.item({ kind: "section", id })),
    at.away ? null : { label: t("Delete section"), danger: true, run: () => void removeSection() },
  ];

  // ---- bringing in a table -------------------------------------------------------------------

  async function fromFile(file) {
    if (file.size > MAX_FILE) return ark.toast(refusal({ code: "too_big" }).words);
    let table;
    try { table = /\.xls[xmb]?$/i.test(file.name) ? { book: { data: await base64(file) } } : { text: await file.text() }; }
    catch { return ark.toast(refusal({ code: "no_table" }).words); }
    await preview({ file: table, key: crypto.randomUUID() });
  }
  chosen.onchange = () => {
    const file = chosen.files[0];
    chosen.value = "";
    if (file) void fromFile(file);
  };
  el.addEventListener("dragover", (e) => { if (at && !at.unsaved && !at.away && [...e.dataTransfer.types].includes("Files")) { e.preventDefault(); e.stopPropagation(); } });
  el.addEventListener("drop", async (e) => {
    const file = [...e.dataTransfer?.files || []].find((f) => TABLE.test(f.name));
    if (!file || !at || at.unsaved || at.away) return;
    e.preventDefault(); e.stopPropagation();
    await fromFile(file);
  });

  /// Where the columns of a file like this one went the last time.
  const matched = () => { try { return JSON.parse(localStorage.getItem(MATCHED + id)); } catch { return null; } };
  const heads = (columns) => JSON.stringify(columns.map((c) => c.head));

  async function preview(next) {
    close();
    // The Undo of the change before would read as the one of this import.
    ark.toast("");
    const read = (columns, by) => ask("preview", { section: id, ...next.file, ...(columns ? { columns } : {}), ...(by ? { by } : {}) });
    try {
      let got = await read(next.columns, next.by);
      const was = next.columns ? null : matched();
      // A field that went since is matched again.
      if (was?.heads === heads(got.columns)) got = await read(was.columns, next.by).catch(() => got);
      bring = { ...next, ...got, picks: got.columns.map(({ field, style }) => ({ field, style })) };
      draw();
    } catch (error) { failed(error); laid = null; draw(); }
  }

  async function bringIn() {
    const { key, digest, file, picks, by, count: added, change_count: changed } = bring;
    bar.querySelector(".primary").disabled = true;
    try {
      await ask("import", { key, digest, section: id, ...file, columns: picks, by });
      localStorage.setItem(MATCHED + id, JSON.stringify({ heads: heads(bring.columns), columns: picks.map(({ field }) => ({ field })) }));
      bring = null;
      done(key, [added || !changed ? t("{n} added", { n: count.format(added) }) : "", changed ? t("{n} changed", { n: count.format(changed) }) : ""].filter(Boolean).join(", "));
    } catch (error) {
      if (error instanceof Refused && error.refused.code === "stale") return preview({ file, key, columns: picks, by });
      barred = null;
      failed(error); drawBar();
    }
  }

  const STYLES = { decimal_point: "1,234.50", decimal_comma: "1.234,50", day_first: "31/12/2026", month_first: "12/31/2026" };
  /// What the matches on screen were drawn from. Rows read again leave them, and a list open there.
  let laid = null;
  function drawMatches() {
    if (bring && laid?.bring === bring && laid.rev === at.section.rev) return;
    laid = bring && { bring, rev: at.section.rev };
    matches.hidden = !bring;
    clear(matches);
    if (!bring) return;
    const again = (i, change) => { const picks = bring.picks.map((p, n) => (n === i ? { ...p, ...change } : p)); void preview({ file: bring.file, key: bring.key, columns: picks }); };
    const labelOf = (fid) => at.section.fields.find((f) => f.id === fid)?.label;
    if (bring.sheets) {
      const list = pick(t("Sheet"), bring.sheets.map((name) => [name, name]), bring.sheet, { onchange: () => void preview({ file: { book: { ...bring.file.book, sheet: list.value } }, key: bring.key }) });
      matches.append(h("div.sect-match", h("span.sect-found-name", { "data-wide": "" }, t("Sheet")), list));
    }
    if (bring.keys.length) {
      const list = pick(t("Rows already here"), [...bring.keys.map((fid) => [fid, t("Change by {field}", { field: labelOf(fid) })]), ["", t("Add again")]], bring.by.field || "",
        { onchange: () => void preview({ file: bring.file, key: bring.key, columns: bring.picks, by: list.value ? { field: list.value } : "add" }) });
      matches.append(h("div.sect-match", h("span.sect-found-name", { "data-wide": "" }, t("Rows already here")), list));
    }
    // A column named as its field, and read for sure, needs no look.
    matches.append(...bring.columns.map((c, i) => {
      const field = at.section.fields.find((f) => f.id === c.field);
      if (field && !c.unsure && field.label.toLocaleLowerCase() === c.head.trim().toLocaleLowerCase()) return null;
      const list = pick(c.head || t("Column {n}", { n: i + 1 }), [["", t("Leave out")], ...shownFields(at.section).map((f) => [f.id, f.label, f.id !== c.field && bring.picks.some((p) => p.field === f.id)])], c.field || "",
        { onchange: () => again(i, { field: list.value || null, style: null }) });
      const ways = c.unsure && c.style ? (c.style.startsWith("decimal") ? ["decimal_point", "decimal_comma"] : ["day_first", "month_first"]) : [];
      return h("div.sect-match", h("span.sect-found-name", c.head || t("No name")), h("span.sect-sample", c.sample), list,
        ways.length ? h("div.segs", { role: "group", "aria-label": t("How {column} is written", { column: c.head }) }, ways.map((w) => h("button.seg", { type: "button", "aria-pressed": String(w === c.style), onclick: () => again(i, { style: w }) }, STYLES[w]))) : null);
    }).filter(Boolean));
    matches.hidden = !matches.childElementCount;
  }

  // ---- the bar under the list ----------------------------------------------------------------

  /// What an offer changes, in words.
  function changes({ offer, shape }) {
    if (offer.proposal === "new") return [];
    const label = (fid) => (shape || at.section).fields.find((f) => f.id === fid)?.label || at.section.fields.find((f) => f.id === fid)?.label || "";
    return offer.changes.map((c) => {
      switch (c.change) {
        case "add_field": return t("Adds {field}", { field: c.field.label });
        case "restore_field": return t("Brings back {field}", { field: label(c.id) });
        case "remove_field": return t("Takes out {field}", { field: label(c.id) });
        case "rename_field": return t("{old} becomes {new}", { old: at.section.fields.find((f) => f.id === c.id)?.label, new: c.label });
        case "add_option": return t("Adds “{option}” to {field}", { option: c.option.label, field: label(c.field) });
        case "set_total": return c.total ? t("Adds up {field}", { field: label(c.id) }) : t("No total of {field}", { field: label(c.id) });
        case "set_view": return c.view.view === "board" ? t("Opens as a board") : t("Opens as a list");
        case "set_title": return t("Becomes “{title}”", { title: c.title });
        default: return "";
      }
    }).filter(Boolean);
  }

  /// What the bar of an import was drawn from: rows read again leave its buttons, so a press on one holds.
  let barred = null;
  function drawBar() {
    if (bring && barred?.bring === bring && barred.away === !!at.away) return;
    barred = { bring, away: !!at.away };
    clear(bar);
    const button = (words, run, kind = "ghost") => h(`button.btn.${kind}.small`, { type: "button", onclick: run }, words);
    if (bring) {
      const { count: added, change_count: changed, same, wrong_count: wrong } = bring;
      const says = [same ? t("{n} the same", { n: count.format(same) }) : "", wrong ? t("{n} left out", { n: count.format(wrong) }) : ""].filter(Boolean).join(", ");
      const does = !changed ? t("Bring in {n}", { n: count.format(added) }) : added ? t("Change {changed}, add {added}", { changed: count.format(changed), added: count.format(added) }) : t("Change {changed}", { changed: count.format(changed) });
      bar.append(h("span.sect-says", says), button(t("Discard"), () => { bring = null; draw(); }), button(does, () => void bringIn(), "primary"));
      bar.querySelector(".primary").disabled = !added && !changed;
    } else if (at.offer) {
      const { offer, shape } = at.offer;
      const words = at.unsaved ? t("Keep “{title}”?", { title: at.section.title }) : changes(at.offer).join(". ");
      bar.append(h("span.sect-says", shape ? words : t("{words}. {title} changed since.", { words, title: titled() })), button(t("Discard"), () => void takeOffer(at.offer, false)),
        shape ? button(t("Save"), () => void takeOffer(at.offer, true), "primary")
          : button(t("Ask again"), () => { void ask("discard", { offer: offer.id }).catch(() => {}); void ark.compose(t("In “{title}”, propose this again: {words}", { title: at.section.title, words })); }, "primary"));
    }
    if (at.away) for (const b of bar.querySelectorAll("button")) b.disabled = true;
    bar.hidden = !bar.childElementCount;
  }

  // ---- drawing -------------------------------------------------------------------------------

  const rowAt = (rid) => (rid ? el.querySelector(`.sect-body [data-id="${CSS.escape(rid)}"]`) : null);

  /// The fields that fit, the first always; from the right they leave as the width shrinks.
  function columns(fields) {
    if (width < NARROW) return fields.slice(0, 1);
    let left = width - 24 - NAME;
    const fit = [fields[0]];
    for (const f of fields.slice(1)) {
      left -= least(f) + 16;
      if (left < 0) break;
      fit.push(f);
    }
    return fit;
  }

  /// The least a column takes. An amount is never cut: a part of a number reads as another one.
  function least(field) {
    if (!isAmount(field)) return WIDTH[field.kind][0];
    return Math.max(WIDTH[field.kind][0], ...held(field).map((value) => show(field, value, inColumn(field)).length * 9));
  }

  /// The rows a table would leave: those it changes with what they hold now, then the new ones.
  const brought = () => [...bring.changes.map(({ row, values }) => ({ values: { ...row.values, ...values }, was: row.values, changed: values })), ...bring.rows.map((values) => ({ values }))];
  const held = (field) => (bring ? [...bring.changes.flatMap(({ row, values }) => [row.values[field.id], values[field.id]]), ...bring.rows.map((values) => values[field.id])] : [...found.rows.map((r) => r.values[field.id]), found.totals[field.id]]);
  /// A column writes its cents when one of its amounts has some, so the digits line up.
  const inColumn = (field) => ({ ...by(), short: held(field).every((value) => isRound(field, value, by())) });

  const choiceMark = (field, value) => { const o = value && optionOf(field, value.choice); return o ? [h("span.sect-dot", { "data-tone": o.tone }), o.label] : ""; };
  const isChanged = (field, row) => !!row.changed && field.id in row.changed;
  const cell = (field, row, words = (f, value) => show(f, value, inColumn(f))) => {
    const holds = (value) => (field.kind === "choice" ? choiceMark(field, value) : words(field, value));
    const changed = isChanged(field, row);
    return h("span.sect-cell", { role: "gridcell", "data-kind": field.kind, "data-new": isNew(field) || changed ? "" : null, "data-changed": changed ? "" : null },
      changed && row.was[field.id] ? h("del.sect-was", holds(row.was[field.id])) : null, changed ? h("span", holds(row.values[field.id])) : holds(row.values[field.id]));
  };
  const alone = (field, value) => showNamed(field, value, inColumn(field));

  function listRow(row, fields, shown, i) {
    const wide = width >= NARROW;
    const others = fields.slice(1), amount = others.find((f) => isAmount(f) && isChanged(f, row)) || others.find((f) => f.kind === "money" && row.values[f.id]) || others.find((f) => isAmount(f) && row.values[f.id]) || others.find((f) => f.kind === "date" && row.values[f.id]);
    const under = others.find((f) => f !== amount && isChanged(f, row)) || others.find((f) => f !== amount && row.values[f.id]);
    const line = h("div.sect-row", { role: "row", tabindex: "-1", "data-id": row.id || null, "aria-rowindex": String(i + 2), "data-in": bring && !row.was ? "" : null },
      wide ? shown.map((f) => cell(f, row)) : [h("span.sect-two", cell(fields[0], row), under ? cell(under, row, alone) : null), amount ? cell(amount, row, alone) : null]);
    if (bring || at.unsaved) return line;
    line.onclick = () => openRow(row);
    bindContextMenu(line, () => [{ label: t("Open"), run: () => openRow(row) }, at.away ? null : { label: t("Delete"), danger: true, run: () => void removeRow(row) }]);
    if (seen.size && seen.get(row.id) !== row.rev && row.by !== "user") line.dataset.fresh = "";
    return line;
  }

  function drawList(section) {
    const fields = shownFields(section), shown = columns(fields), wide = width >= NARROW;
    const focused = table.contains(document.activeElement) ? document.activeElement.dataset.id : null;
    table.style.setProperty("--cols", shown.map((f, i) => (i ? `minmax(${least(f)}px, ${isAmount(f) ? `${Math.max(least(f), parseInt(WIDTH[f.kind][1], 10))}px` : WIDTH[f.kind][1]})` : `minmax(${NAME}px, 2fr)`)).join(" "));
    table.setAttribute("aria-label", listName(section));
    const from = bring || found;
    const rows = bring ? brought() : found.rows;
    table.setAttribute("aria-rowcount", String((from.count || 0) + (from.change_count || 0) + 1));
    const heads = h("div.sect-heads", { role: "row", hidden: !wide }, shown.map((f) => {
      const on = sort?.field === f.id;
      return h("button.sect-headcell", { type: "button", role: "columnheader", "data-kind": f.kind, "data-new": isNew(f) ? "" : null, disabled: !!bring || isNew(f), "aria-sort": on ? (sort.down ? "descending" : "ascending") : null, onclick: () => {
        // Up, down, and back to the newest first.
        sort = !on ? { field: f.id, down: isAmount(f) || f.kind === "date" } : sort.down === (isAmount(f) || f.kind === "date") ? { field: f.id, down: !sort.down } : null;
        // Drawing takes the heading away. Someone who went on meanwhile is left where they are.
        void load().then(() => document.activeElement === document.body && table.querySelector(`.sect-headcell:nth-child(${shown.indexOf(f) + 1})`)?.focus());
      } }, h("span.sect-found-name", f.kind === "money" ? `${f.label} ${mark(f.currency)}` : f.label), on ? icon(sort.down ? "arrow-down" : "arrow-up") : null);
    }));
    const totals = !bring && shown.some((f) => found.totals[f.id]) && rows.length > 1 ? h("div.sect-totals", { role: "row" }, shown.map((f, i) => h("span.sect-cell", { role: "gridcell", "data-kind": f.kind }, i ? (found.totals[f.id] ? show(f, found.totals[f.id], inColumn(f)) : "") : count.format(found.count)))) : null;
    const wrong = bring ? bring.wrong.map((w) => h("div.sect-row.sect-wrong", { role: "row" }, h("span.sect-cell", { role: "gridcell" }, wrongLine(w, section)))) : [];
    const top = table.scrollTop;
    table.replaceChildren(heads, ...rows.map((r, i) => listRow(r, fields, shown, i)), ...wrong, ...(from.more ? [h("button.sect-more", { type: "button", onclick: () => void load(found.rows.at(-1).id) }, t("Show more"))] : []), ...(totals ? [totals] : []));
    table.scrollTop = top;
    const stop = rowAt(focused) || table.querySelector(".sect-row");
    if (stop) stop.tabIndex = 0;
    if (focused) rowAt(focused)?.focus();
  }

  function drawBoard() {
    const field = group(), focused = lanes.contains(document.activeElement) ? document.activeElement.dataset.id : null;
    const counts = found.counts[field.id] || {};
    const has = options(field).concat((field.options || []).filter((o) => o.removed && counts[o.id]));
    const loose = found.count - Object.values(counts).reduce((a, b) => a + b, 0);
    const listed = [...(loose ? [{ id: "", label: t("No {field}", { field: field.label.toLocaleLowerCase() }) }] : []), ...has];
    const [naming, ...rest] = shownFields(at.section), extra = rest.filter((f) => f !== field).slice(0, 4);
    const left = lanes.scrollLeft;
    lanes.style.setProperty("--lanes", String(listed.length));
    lanes.replaceChildren(...listed.map((o) => {
      const { element, list } = boardColumn(o.id, o.label, h("span.bd-count", count.format(o.id ? counts[o.id] || 0 : loose)));
      if (o.tone) element.querySelector(".bd-col-head").prepend(h("span.sect-dot", { "data-tone": o.tone }));
      list.append(...found.rows.filter((r) => (r.values[field.id]?.choice || "") === o.id).map((row) => {
        const lines = extra.filter((f) => row.values[f.id]);
        const amount = lines.find(isAmount), other = lines.find((f) => f !== amount);
        const card = boardCard({ "data-id": row.id, onclick: () => openRow(row) }, h("div.bd-body", h("span.bd-title", show(naming, row.values[naming.id])),
          lines.length ? h("div.sect-foot", h("span.sect-found-name", other ? (other.kind === "choice" ? choiceMark(other, row.values[other.id]) : show(other, row.values[other.id], by())) : ""), amount ? h("span.sect-total", showNamed(amount, row.values[amount.id], by())) : null) : null));
        bindContextMenu(card, () => [{ label: t("Open"), run: () => openRow(row) }, ...listed.filter((c) => !at.away && c.id !== o.id && !c.removed).map((c) => ({ label: t("Move to {column}", { column: c.label }), run: () => void move(row, field, c) })), at.away ? null : { label: t("Delete"), danger: true, run: () => void removeRow(row) }]);
        draggable(card, { target: (under) => { const lane = under.closest?.(".sect-cols .bd-col"); return lane ? { element: lane, value: lane.dataset.state } : null; }, drop: (to) => { const lane = listed.find((c) => c.id === to); if (to !== o.id && !lane.removed) void move(row, field, lane); } });
        return card;
      }));
      return element;
    }), ...(found.more ? [h("button.sect-more", { type: "button", onclick: () => void load(found.rows.at(-1).id) }, t("Show more"))] : []));
    lanes.scrollLeft = left;
    if (focused) rowAt(focused)?.focus();
  }

  async function move(row, field, to) {
    if (at.away || optionOf(field, to.id)?.removed) return;
    const was = row.values[field.id];
    const put = (now, before) => {
      if (now) row.values[field.id] = now; else delete row.values[field.id];
      if (before) counts[before.choice]--;
      if (now) counts[now.choice] = (counts[now.choice] || 0) + 1;
      drawBoard();
      rowAt(row.id)?.focus();
    };
    const next = to.id ? { choice: to.id } : null, counts = found.counts[field.id] ||= {}, shown = found;
    // It is there at once. A refusal reads the rows again, and with no answer it goes back.
    put(next, was);
    said.textContent = `${nameOf(row)}: ${to.label}`;
    if (!await write([{ op: "set", row: row.id, rev: row.rev, values: { [field.id]: next } }], t("Moved to {column}", { column: to.label })) && found === shown) put(was, next);
  }

  function draw() {
    if (!at || !alive) return;
    const as = look();
    views.hidden = looksLike().length < 2 || !!bring;
    for (const b of views.children) { b.hidden = !looksLike().includes(b.dataset.shows); b.setAttribute("aria-pressed", String(b.dataset.shows === as)); }
    only.hidden = !part;
    if (part) { only.replaceChildren(h("span.sect-found-name", part.words), icon("x")); only.setAttribute("aria-label", t("Only {part}. Back to the chart", { part: part.words })); }
    find.hidden = add.hidden = !!bring || !!at.unsaved;
    add.disabled = !!at.away;
    head.hidden = !!at.unsaved || !!bring;
    more.hidden = !!at.unsaved || !!bring;
    // An empty one has its button in the middle: none shows here before that is known.
    head.toggleAttribute("data-waits", !read && !bring && !at.away);
    drawMatches(); drawBar();
    if (!found && !bring) return;
    // What was shown stays until what this look needs is read.
    if (!bring && !at.unsaved && (as === "chart") !== !!charted) return;
    const none = !bring && !found.count && !found.rows.length && !at.offer, words = find.value.trim();
    if (none && !words && !part) { find.hidden = add.hidden = views.hidden = true; }
    table.hidden = none || as !== "list"; lanes.hidden = none || as !== "board"; figure.hidden = none || as !== "chart"; stage.hidden = !none;
    if (none) {
      const action = words ? { label: t("Clear search"), ghost: true, run: () => { find.value = ""; find.focus(); void load(); } } : part ? { label: t("Back to the chart"), ghost: true, run: leavePart } : at.away ? undefined : { label: t("New"), run: () => openRow(null) };
      stage.replaceChildren(emptyState({ pose: words ? undefined : "organizes", line: words ? t("Nothing for {words}", { words: echo(words) }) : part ? t("Nothing in {part}", { part: part.words }) : t("Nothing in {title} yet", { title: titled() }), action, status: !!words }));
      if (!words && !part && !at.away) stage.querySelector(".empty-action").after(h("button.btn.ghost.empty-action", { type: "button", onclick: () => chosen.click() }, t("Import")));
    } else if (as === "board") drawBoard();
    else if (as === "chart") drawChart(figure, { at, ...charted, change: () => void load(), press: (value, words) => takePart(charted.how.field, value, words) });
    else if (width) drawList(drawn());
    seen = new Map(found?.rows.map((r) => [r.id, r.rev]) || []);
    // The row a change leaves the person on, once it is there.
    if (landing && !form && rowAt(landing)) { rowAt(landing).focus(); landing = null; }
  }

  // ---- a row ---------------------------------------------------------------------------------

  function openRow(row, start = {}, names = {}) {
    if (!at || at.unsaved || bring || (at.away && !row)) return;
    opener = row?.id || null;
    clear(panel);
    form = rowForm({ store, ark, at, listName, row, start, names: { ...found?.names, ...names }, leave: close, remove: (now) => void removeRow(now),
      saved: (key, rid) => { close(); landing = rid; done(key, row ? t("Saved") : ""); },
      open: (to, rid, from, called) => goTo(to, { row: rid, start: from, names: called }) });
    panel.append(form.element);
    panel.hidden = false;
    form.focus();
  }

  function close() {
    if (!form) return;
    form = null; panel.hidden = true; clear(panel);
    (rowAt(opener) || (add.hidden ? stage.querySelector("button") : add))?.focus();
  }

  /// A row of this section or of another one.
  const goTo = (to, p) => { if (to.section.id === id) take(p); else ark.openView(`${SECTION}${to.section.id}`, p); };

  async function take(p) {
    if (!p) return;
    if (p.row) {
      const got = await ask("row", { row: p.row }).catch(() => null);
      if (got) openRow(got.row, {}, got.names); else ark.toast(t("That is not there any more."));
    } else if (p.start || p.new) openRow(null, p.start, p.names);
  }

  // ---- keys and life -------------------------------------------------------------------------

  let soon;
  find.oninput = () => { clearTimeout(soon); soon = setTimeout(() => void load(), 120); };
  find.onkeydown = (e) => {
    if (e.key === "Escape" && find.value) { e.preventDefault(); e.stopPropagation(); find.value = ""; void load(); }
    if (e.key === "ArrowDown") { e.preventDefault(); el.querySelector(".sect-row, .bd-card")?.focus(); }
  };
  el.addEventListener("focusin", (e) => { const row = e.target.closest?.(".sect-row"); if (row) { for (const r of table.querySelectorAll('.sect-row[tabindex="0"]')) r.tabIndex = -1; row.tabIndex = 0; } });
  // Also with nothing focused, as after a button that is gone.
  const keys = (e) => {
    if (el.closest("[hidden]") || !at || (e.target !== document.body && !el.contains(e.target)) || e.defaultPrevented || e.isComposing || panel.contains(e.target) || e.target.closest("input, select, textarea")) return;
    const mod = e.metaKey || e.ctrlKey;
    if (mod && !e.shiftKey && e.key.toLowerCase() === "z" && last) { e.preventDefault(); void undo(); return; }
    if (mod || e.altKey) return;
    if (e.key === "n" && !at.unsaved && !bring) { e.preventDefault(); openRow(null); return; }
    if (e.key === "/") { e.preventDefault(); find.focus(); return; }
    const on = e.target.closest?.(".sect-row, .bd-card"), row = on && found?.rows.find((r) => r.id === on.dataset.id);
    if (!row) return;
    if (e.key === "Enter" || (e.key === " " && on.matches(".sect-row"))) { e.preventDefault(); openRow(row); return; }
    if (e.key === "Delete" || e.key === "Backspace") { e.preventDefault(); void removeRow(row); return; }
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key], across = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
    if (step && !e.shiftKey) { e.preventDefault(); const all = [...on.parentNode.querySelectorAll(".sect-row, .bd-card")]; all[all.indexOf(on) + step]?.focus(); }
    if (across && on.matches(".bd-card")) {
      e.preventDefault();
      const all = [...lanes.querySelectorAll(".bd-col")], lane = all[all.indexOf(on.closest(".bd-col")) + across];
      if (!lane) return;
      if (e.shiftKey) void move(row, group(), { id: lane.dataset.state, label: lane.getAttribute("aria-label") });
      else lane.querySelector(".bd-card")?.focus();
    }
  };
  document.addEventListener("keydown", keys);
  const sized = new ResizeObserver(([box]) => { const w = Math.round(box.contentRect.width); if (w && w !== width) requestAnimationFrame(() => { width = w; draw(); }); });
  sized.observe(table.parentNode);
  // The next page before the person reaches the end.
  table.addEventListener("scroll", () => { if (found?.more && !reading && !bring && table.scrollTop + table.clientHeight * 2 > table.scrollHeight) void load(found.rows.at(-1).id); }, { passive: true });

  const off = store.on((from, rows) => {
    const now = store.find(id);
    if (!now || !alive) return;
    if (from && at && partKey(from) !== partKey(at)) return;
    at = now;
    // A field that went takes with it what was shown by it.
    if (part && !shownFields(at.section).some((f) => f.id === part.field)) part = null;
    if (el.closest("[hidden]")) { found && (el.dataset.stale = "true"); return; }
    // What an away computer does not take is off at once; its rows cannot be read again.
    if (!rows || at.away) draw();
    if (rows) void load().then(() => form?.again());
  });
  if (at) { draw(); void load().then(() => take(params)); }
  return {
    refresh: () => { at = store.find(id) || at; void load(); },
    update: (p) => void take(p),
    dispose() { alive = false; off(); document.removeEventListener("keydown", keys); sized.disconnect(); clearTimeout(load.again); },
  };
}
