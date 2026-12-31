// One row of a section: its fields, and what links to it. The same form makes a row and changes it.

import { h, clear, icon } from "./dom.js";
import { fileSquares, filesAt } from "./section-files.js";
import { inputs } from "./section-inputs.js";
import { MOST, filesOf, isAmount, mergedFiles, parse, refusal, show, showNamed, showWhole, shownFields, tooMany } from "./section-values.js";
import { Refused } from "./section-store.js";
import { t } from "./words.js";

const FOUND = 8;
const same = (a, b) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);

/// What an input shows for `value`: a day as the date control keeps it, an id as it is.
const typedOf = (field, value, by) => (field.kind === "file" ? filesOf(value?.file) : isAmount(field) || field.kind === "text" ? show(field, value, by) : value?.[field.kind] || "");

/// `at` is the section as the store lists it. `row` is null for a new one, which starts with
/// `start`. `saved(key, row, undo)` after a save; `leave()` closes; `open(section, row, start)`
/// goes to another row; `remove(row)` takes it away.
export function rowForm({ store, ark, at, row = null, names = {}, start = {}, saved, leave, open, remove, listName = (section) => section.title }) {
  const { section, decimals } = at;
  const by = { names: { ...names }, decimals };
  const fields = shownFields(section);
  const id = row?.id || `new:${section.id}`;
  const kept = store.draft(id) || {};
  const first = row?.values || start;
  // A draft kept by the version before may hold one file as text.
  const typed = Object.fromEntries(fields.map((f) => { const word = kept.words?.[f.id] ?? typedOf(f, first[f.id], by); return [f.id, f.kind === "file" ? filesOf(word) : word]; }));
  const parts = new Map();
  let base = row, saving = false, gone = false, sent = kept.sent || null, sending = 0;
  const uploads = [];

  const box = h("div.sched-form.sect-form", { role: "group", "aria-label": row ? show(fields[0], row.values[fields[0].id]) : t("New in {title}", { title: listName(section) }) });
  const why = h("p.sched-why", { role: "alert" });
  const save = h("button.btn.primary.small", { type: "button", onclick: () => void submit() }, t("Save"));
  const links = h("div.sect-links");
  const drop = row ? h("button.btn.ghost.small.sched-delete", { type: "button", disabled: true, onclick: () => remove(base) }, t("Delete")) : null;

  const before = (f) => (base ? base.values : start)[f.id];
  const changed = (f) => !same(typed[f.id], typedOf(f, before(f), by));
  /// What was typed is kept until it is saved or cancelled, also when the window closes.
  const keep = () => {
    const words = Object.fromEntries(fields.filter(changed).map((f) => [f.id, typed[f.id]]));
    const made = !base && sent;
    store.setDraft(id, made || Object.keys(words).length ? { words, ...(made ? { sent } : {}) } : null);
    ready();
  };
  const away = () => !!store.find(section.id)?.away;
  const ready = () => { save.disabled = saving || gone || sending > 0 || away() || !typed[fields[0].id].trim() || (!!base && !fields.some(changed)); };
  const say = (f, words) => { const p = parts.get(f.id); p.why.textContent = words || ""; p.element.toggleAttribute("data-wrong", !!words); };
  const set = (f, value) => { typed[f.id] = value; say(f, ""); keep(); };

  function link(f) {
    const button = h("button.sect-pick", { type: "button", "aria-haspopup": "dialog", "aria-label": f.label });
    const put = () => { button.textContent = by.names[typed[f.id]] || ""; button.setAttribute("aria-label", by.names[typed[f.id]] ? `${f.label}: ${by.names[typed[f.id]]}` : t("{field}: none", { field: f.label })); };
    const take = (to, name) => { by.names[to] = name; set(f, to); put(); };
    button.onclick = () => {
      const target = store.find(f.section);
      if (!target) return;
      const naming = shownFields(target.section)[0];
      const find = h("input.menu-input", { type: "search", placeholder: t("Search"), "aria-label": t("Search {title}", { title: listName(target.section) }) });
      const list = h("div.sect-found");
      const pop = ark.popover(button, [find, list]);
      let asked = 0;
      const pick = (run) => () => { pop.close(); run(); button.focus(); };
      const draw = async () => {
        const text = find.value.trim(), mine = ++asked;
        const got = await store.ask(at, "rows", { section: f.section, search: text }).catch(() => null);
        if (mine !== asked || !got) return;
        const name = (r) => r.values[naming.id]?.text || "";
        const exact = got.rows.some((r) => name(r).toLocaleLowerCase() === text.toLocaleLowerCase());
        clear(list);
        list.append(...got.rows.slice(0, FOUND).map((r) => h("button.menu-item", { type: "button", "aria-current": String(r.id === typed[f.id]), onclick: pick(() => take(r.id, name(r))) }, h("span.sect-found-name", name(r)))));
        if (typed[f.id] && !text) list.append(h("button.menu-item", { type: "button", onclick: pick(() => { set(f, ""); put(); }) }, t("None")));
        if (text && !exact) list.append(h("button.menu-item", { type: "button", onclick: pick(() => void make(text)) }, h("span.sect-found-name", t("New “{name}”", { name: text }))));
      };
      const make = async (name) => {
        const key = crypto.randomUUID(), made = `${key}-0`;
        try { await store.write(at, [{ op: "add", section: f.section, row: made, values: { [naming.id]: { text: name } } }], key); take(made, name); } catch (error) { say(f, wordsFor(error).words); }
      };
      find.oninput = () => void draw();
      pop.onkeydown = (e) => {
        const items = [...list.querySelectorAll("button")], i = items.indexOf(document.activeElement);
        if (e.key === "Enter" && e.target === find && !e.isComposing) { e.preventDefault(); items[0]?.click(); }
        if (e.key === "ArrowDown") { e.preventDefault(); items[Math.min(i + 1, items.length - 1)]?.focus(); }
        if (e.key === "ArrowUp") { e.preventDefault(); (items[i - 1] || find).focus(); }
      };
      void draw();
      find.focus();
    };
    put();
    return { control: button, put };
  }

  function file(f) {
    // Without them the list asks again by itself.
    const files = filesAt(ark, at);
    const squares = fileSquares({ ark, files, label: f.label, change: (paths) => set(f, paths), busy: (on) => { sending += on ? 1 : -1; ready(); } });
    const put = () => squares.set(typed[f.id], { edit: true, away: !files || away() });
    uploads.push({ stop: squares.stop, put });
    put();
    return { control: squares.element, put };
  }

  const own = { link, file };
  for (const f of fields) {
    const { control, put } = own[f.kind]?.(f) || inputs[f.kind](f, { typed: () => typed[f.id], set: (text) => set(f, text), wrong: (words) => say(f, words), by });
    const theirs = h("div.sect-theirs"), wrong = h("p.sched-why");
    const element = h("div.sect-field", { "data-field": f.id, "data-kind": f.kind === "file" ? f.kind : null }, h("span.sect-label", { "aria-hidden": "true" }, f.label), control, wrong, theirs);
    parts.set(f.id, { element, put, why: wrong, theirs });
    box.append(element);
  }
  box.append(links, why, h("div.sched-actions", h("div.sched-left", drop), h("div.sched-right", h("button.btn.ghost.small", { type: "button", onclick: cancel }, t("Cancel")), save)));

  const wordsFor = (error) => error instanceof Refused ? refusal(error.refused, section) : { at: null, words: error.message?.startsWith("Update ARK") ? error.message : t("Not saved. Try again.") };

  /// The row changed elsewhere: what the person did not touch follows it, and what they did
  /// shows the other value beside theirs.
  function take(now) {
    if (!base || now.rev === base.rev) return;
    const mine = fields.filter(changed), was = base.values;
    base = now;
    for (const f of fields) {
      const { put, theirs } = parts.get(f.id), other = typedOf(f, now.values[f.id], by);
      clear(theirs);
      if (!mine.includes(f)) { typed[f.id] = other; put(); continue; }
      // Files merge: nobody has to choose between an order and a new photo.
      if (f.kind === "file") {
        const all = mergedFiles(filesOf(was[f.id]?.file), typed[f.id], other);
        typed[f.id] = all.slice(0, MOST);
        put();
        if (all.length > MOST) say(f, tooMany(all.length - MOST));
        continue;
      }
      if (typed[f.id] === other) continue;
      const use = h("button.btn.ghost.small", { type: "button", onclick: () => { typed[f.id] = other; put(); clear(theirs); keep(); } }, t("Use this"));
      theirs.append(h("span.sect-found-name", showWhole(f, now.values[f.id], by) || t("Empty")), use);
    }
    keep();
  }

  async function submit() {
    if (save.disabled) return;
    const values = {};
    for (const f of fields) {
      if (base && !changed(f)) continue;
      const got = parse(f, typed[f.id], by);
      if (got.wrong) { say(f, got.wrong); parts.get(f.id).element.querySelector("input, textarea")?.focus(); return; }
      if (base ? !same(got.value, base.values[f.id]) : got.value) values[f.id] = got.value;
    }
    saving = true; ready(); why.textContent = "";
    try {
      // A write nobody answered may have landed. The same one is sent again: its key makes it
      // one. What was typed since is then a change of that row.
      if (sent && !same(sent.op.values, values)) {
        await store.write(at, [sent.op], sent.key);
        base = (await store.ask(at, "row", { row: sent.op.row })).row;
        sent = null; saving = false; ready();
        return void submit();
      }
      const key = sent?.key || crypto.randomUUID();
      const op = sent?.op || (base ? { op: "set", row: base.id, rev: base.rev, values } : { op: "add", section: section.id, row: `${key}-0`, values });
      sent = { key, op };
      keep();
      await store.write(at, [op], key);
      store.setDraft(id, null);
      saved(key, op.row);
    } catch (error) {
      saving = false;
      if (error instanceof Refused) { sent = null; keep(); }
      if (error instanceof Refused && error.rows[0]) take(error.rows[0]);
      const { at, words } = wordsFor(error);
      if (at && parts.has(at)) say(fields.find((f) => f.id === at), words); else why.textContent = words;
      ready();
      // The button lost the focus while it was off: the keys work again from where they were.
      if (document.activeElement === document.body) (save.disabled ? box.querySelector("textarea, input") : save)?.focus();
    }
  }

  const stop = () => { for (const u of uploads) u.stop(); };
  function cancel() { stop(); store.setDraft(id, null); leave(); }

  async function readLinks() {
    const got = await store.ask(at, "row", { row: base.id }).catch((error) => error);
    if (got instanceof Refused && got.refused.code === "unknown_row") { gone = true; why.textContent = t("Someone deleted this one."); drop.hidden = true; ready(); return; }
    if (got instanceof Error) return;
    Object.assign(by.names, got.names);
    take(got.row);
    clear(links);
    for (const l of got.linking) {
      const from = store.find(l.section);
      if (!from) continue;
      const [naming, ...rest] = shownFields(from.section), extra = rest.find(isAmount) || rest.find((f) => f.kind === "date");
      const total = extra && l.totals[extra.id] ? showNamed(extra, l.totals[extra.id], from) : "";
      links.append(h("section.sect-link", { "aria-label": listName(from.section) },
        h("header", h("span", listName(from.section)), h("span.sect-count", l.count), h("span.sect-total", total),
          h("button.icon-btn", { type: "button", "aria-label": t("New in {title}", { title: listName(from.section) }), disabled: !!from.away, onclick: () => open(from, null, { [l.field]: { link: base.id } }, { [base.id]: show(fields[0], base.values[fields[0].id]) }) }, icon("plus"))),
        l.rows.map((r) => h("button.sect-link-row", { type: "button", onclick: () => open(from, r.id) }, h("span.sect-found-name", show(naming, r.values[naming.id])), extra ? h("span.sect-total", showNamed(extra, r.values[extra.id], from)) : null))));
    }
    const used = got.linking.filter((l) => l.count && l.section);
    if (!drop) return;
    drop.disabled = used.length > 0 || away();
    drop.title = used.length ? t("Used in {titles}", { titles: used.map((l) => store.find(l.section)?.section).filter(Boolean).map(listName).join(", ") }) : "";
  }

  box.onkeydown = (e) => {
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); stop(); leave(); }
    if (e.key === "Enter" && !e.isComposing && !e.target.closest("button, select") && (e.metaKey || e.ctrlKey || !e.shiftKey)) { e.preventDefault(); void submit(); }
  };
  ready();
  if (row) void readLinks();
  return { element: box, focus: () => box.querySelector("textarea, input")?.focus(), again: () => { ready(); for (const u of uploads) u.put(); if (drop && away()) drop.disabled = true; if (base && !saving) void readLinks(); } };
}
