// Notes: a page per goal, with its tasks in it. A note is a board's page (ark-orchestrate's
// `Board.body`): the agents of the project read it and write on it, and the tasks under it are
// the same ones Tasks shows. What the person answered on those tasks is listed as decided.

import { h, clear, icon, agentFace, clip } from "./dom.js";
import { bindContextMenu, contextMenu } from "./context-menu.js";
import { plain } from "./text.js";
import { draggable } from "./drag.js";
import { drawLinks, linksTo, offerLinks, relink } from "./note-links.js";
import { emptyState } from "./empty.js";
import { inlineEditor, keepBoth, mergeText } from "./md-inline.js";
import { taskForm, taskRow } from "./task-form.js";

const UNDO_MS = 6000;
/// The folders closed in the list.
const CLOSED = "ark.notes.closed";
const byName = (a, b) => a.localeCompare(b, undefined, { sensitivity: "base", numeric: true });

export function registerNotes(ark, deps) {
  ark.view({ id: "notes", title: "Notes", icon: "file", nav: "Notes", when: () => deps.hasAgents(), render: (el, params) => notes(el, ark, deps, params) });
}

function notes(el, ark, deps, params) {
  const { store, kept } = deps;
  el.classList.add("notes");
  const list = h("nav.note-list", { "aria-label": "Notes" });
  const page = h("article.note-page");
  const find = h("input.note-find", { type: "search", placeholder: "Search", "aria-label": "Search notes", spellcheck: "false", oninput: () => drawList(store.notes()) });
  const rows = h("div.note-rows");
  list.append(h("div.note-list-head", find, h("button.btn.primary.small", { type: "button", onclick: () => void create() }, "New")), rows);
  el.append(list, page);
  let closed = new Set();
  try { closed = new Set(JSON.parse(localStorage.getItem(CLOSED)) || []); } catch { /* nothing kept that can be read: every folder is open */ }
  let shown = null, open = null, form = null, editor = null, parts = null, alive = true;

  const current = () => store.notes().find((n) => n.id === shown) || null;

  function pick(id) {
    if (shown === id) return;
    close();
    shown = id;
    el.dataset.reading = id ? "true" : "false";
    draw();
  }

  function close() {
    editor?.dispose();
    editor = null; parts = null; open = null;
    deps.side.hide(el); clear(page);
  }

  /// A new note, in the folder it was asked from, else beside the note in view.
  async function create({ folder = current()?.folder || "", name: asked, beside = null } = {}) {
    const same = (a, b) => a.project === b.project && (a.place || "") === (b.place || "");
    const homes = folder ? store.notes().filter((n) => n.folder === folder && !n.away) : [];
    const at = beside || [current(), store.target()].find((p) => p && homes.some((n) => same(n, p))) || homes[0] || store.target();
    if (!at) return;
    const taken = new Set(store.notes().map((n) => n.goal));
    let name = asked || "Untitled";
    for (let n = 2; taken.has(name); n++) name = `${asked || "Untitled"} ${n}`;
    try {
      const made = await store.addNote(at, name);
      if (folder) { closed.delete(folder); await store.changeNote(made, { folder }); }
      find.value = "";
      pick(made.id);
      if (asked) return;
      parts?.title.focus(); parts?.title.select();
    } catch { ark.toast("The note was not made. Try again."); }
  }

  function remove(note) {
    const back = store.remove(note, "board_remove", UNDO_MS);
    if (shown === note.id) pick(null);
    list.querySelector("button")?.focus();
    ark.toast("Note deleted", { action: { label: "Undo", run: () => { back(); pick(note.id); } } });
  }

  const folders = () => [...new Set(store.notes().map((n) => n.folder).filter(Boolean))].sort(byName);
  const move = (note, folder) => { if ((note.folder || "") !== folder) void store.changeNote(note, { folder }); };

  /// One field in a popover; Enter keeps it.
  function ask(anchor, label, value, done) {
    const input = h("input.menu-input", { value, placeholder: label, "aria-label": label, maxlength: "60" });
    input.onkeydown = (e) => {
      if (e.key !== "Enter" || e.isComposing) return;
      e.preventDefault();
      const words = input.value.trim();
      document.querySelector(".popover")?.remove();
      if (words) done(words);
    };
    ark.popover(anchor, [input]);
    input.focus(); input.select();
  }

  function moveItems(note, anchor) {
    return [
      ...folders().map((name) => ({ label: name, icon: "folder", current: name === note.folder, run: () => move(note, name) })),
      { label: "New folder", icon: "plus", apart: folders().length > 0, run: () => ask(anchor(), "New folder", "", (name) => move(note, name)) },
      note.folder ? { label: "Take out of folder", run: () => move(note, "") } : null,
    ].filter(Boolean);
  }

  const noteItems = (note, anchor) => note.away ? [] : [
    { label: "Move to folder", items: () => moveItems(note, anchor) },
    kept.item({ kind: "note", id: note.id }),
    { label: "Delete note", danger: true, run: () => remove(note) },
  ];

  const folderItems = (name, anchor) => [
    { label: "New note", run: () => void create({ folder: name }) },
    { label: "Rename", run: () => ask(anchor(), "Folder name", name, (to) => { for (const n of store.notes()) if (n.folder === name && !n.away) move(n, to); }) },
  ];

  const under = {
    target: (at) => {
      const into = at.closest?.(".note-rows")?.contains(at) && (at.closest(".note-folder") || rows);
      return into ? { element: into, value: into.dataset.folder || "" } : null;
    },
  };

  function noteRow(n, many, words) {
    const at = words ? plain(n.body || "").indexOf(words) : -1;
    const row = h("button.note-item", { type: "button", "data-id": n.id, "aria-current": n.id === shown ? "true" : null, onclick: () => { pick(n.id); } },
      h("span.note-name", n.goal), many ? h("span.note-where", store.projectName(n.project)) : null,
      at >= 0 ? h("span.note-found", clip(`${at > 20 ? "…" : ""}${n.body.slice(Math.max(0, at - 20))}`, 80)) : null);
    bindContextMenu(row, () => noteItems(n, () => rows.querySelector(`[data-id="${CSS.escape(n.id)}"]`) || find));
    if (!n.away) draggable(row, { ...under, drop: (folder) => move(n, folder) });
    return row;
  }

  function folderRow(name, inside, many) {
    const open = !closed.has(name);
    const toggle = h("button.note-folder-btn", { type: "button", "data-id": `folder:${name}`, "aria-expanded": String(open), onclick: () => {
      if (open) closed.add(name); else closed.delete(name);
      try { localStorage.setItem(CLOSED, JSON.stringify([...closed])); } catch { /* it opens again next time */ }
      drawList(store.notes());
    } }, icon("chevron-right"), h("span.note-name", name), h("span.note-count", inside.length));
    const anchor = () => rows.querySelector(`[data-id="${CSS.escape(`folder:${name}`)}"]`) || find;
    const more = h("button.icon-btn.note-more", { type: "button", "aria-label": `${name}: options`, "aria-haspopup": "menu", onclick: (e) => contextMenu(e, more, folderItems(name, anchor)) }, icon("more"));
    bindContextMenu(toggle, () => folderItems(name, anchor));
    return h("section.note-folder", { "data-folder": name, "aria-label": name }, h("div.note-folder-head", toggle, more), open ? inside.map((n) => noteRow(n, many)) : null);
  }

  let drawn = "";
  /// Rows that would be the same stay: a menu, a press or a drag on one goes on.
  function drawList(all) {
    const same = JSON.stringify([all, all.map((n) => store.projectName(n.project)), shown, find.value, [...closed]]);
    if (same === drawn && rows.childElementCount) return;
    const focused = rows.contains(document.activeElement) ? document.activeElement.dataset.id : null;
    const many = new Set(all.map((n) => n.project)).size > 1;
    const words = plain(find.value.trim());
    clear(rows);
    if (words) {
      const found = all.filter((n) => plain(`${n.goal}\n${n.folder || ""}\n${n.body || ""}`).includes(words));
      rows.append(...found.map((n) => noteRow(n, many, words)));
      if (!found.length) rows.append(h("p.note-none", "No notes found"));
    } else {
      rows.append(...folders().map((name) => folderRow(name, all.filter((n) => n.folder === name), many)), ...all.filter((n) => !n.folder).map((n) => noteRow(n, many)));
    }
    if (focused) rows.querySelector(`[data-id="${CSS.escape(focused)}"]`)?.focus();
    drawn = same;
  }

  /// The note a link of `from` names: one of the same project on the same computer first.
  const named = (name, from) => {
    const found = store.notes().filter((n) => n.goal.toLocaleLowerCase() === name.toLocaleLowerCase());
    return found.find((n) => n.project === from?.project && (n.place || "") === (from.place || "")) || found.find((n) => n.project === from?.project) || found[0];
  };

  /// The notes whose link leads to this one, and not to another note of the same name.
  const linkers = (note) => store.notes().filter((n) => !n.away && n.id !== note.id && linksTo(n.body, note.goal) && named(note.goal, n)?.id === note.id);

  /// Those notes keep pointing at a note that got another name, also when an agent writes in
  /// one meanwhile.
  async function follow(notes, from, to) {
    for (const linker of notes) {
      const { id, project, place, goal } = linker;
      const write = async () => {
        const n = store.notes().find((x) => x.id === id);
        if (!n || !linksTo(n.body, from)) return;
        store.put(linker, "boards", await store.op(linker, "board_change", { board: id, change: { body: relink(n.body, from, to), was: n.body } }));
        const draft = store.draft(id);
        if (draft) store.setDraft(id, { text: relink(draft.text, from, to), base: relink(draft.base, from, to) });
      };
      try {
        await write().catch(async (error) => {
          if (!/changed since/.test(error?.message || "")) throw error;
          await store.readOne(project, place);
          await write();
        });
      } catch { ark.toast(`The link in “${goal}” still says “${from}”.`); }
    }
  }

  /// The page is built once per note: what changes behind it never touches an open line.
  function build(note) {
    const far = !!note.away;
    const title = h("textarea.note-title", { rows: 1, "aria-label": "Title", maxlength: "120", readonly: far, spellcheck: "true", enterkeyhint: "done" }, note.goal);
    const fit = () => { title.style.height = "0"; title.style.height = `${title.scrollHeight}px`; };
    title.oninput = () => { if (/\n/.test(title.value)) title.value = title.value.replace(/\s*\n\s*/g, " "); fit(); };
    let wide = 0;
    new ResizeObserver(([seen]) => { if (seen.contentRect.width !== wide) { wide = seen.contentRect.width; requestAnimationFrame(fit); } }).observe(title);
    const rename = () => {
      const now = current(), goal = title.value.trim();
      if (!now || !goal) { title.value = now?.goal || ""; fit(); return; }
      if (goal === now.goal) return;
      const from = now.goal, notes = linkers(now);
      void store.changeNote(now, { goal }).then((ok) => { if (ok) void follow(notes, from, goal); else { title.value = current()?.goal || ""; fit(); } });
    };
    title.onblur = rename;
    title.onkeydown = (e) => { if (e.key === "Enter" && !e.isComposing) { e.preventDefault(); rename(); shownEditor.start(); } };
    const more = far ? null : h("button.icon-btn", { type: "button", title: "More", "aria-label": "Note options", "aria-haspopup": "menu", onclick: (e) => contextMenu(e, more, noteItems(current(), () => more)) }, icon("more"));
    const where = h("button.note-crumb", { type: "button", "aria-haspopup": "menu", disabled: far, onclick: (e) => contextMenu(e, where, moveItems(current(), () => where)) });
    const back = h("button.icon-btn.note-back", { type: "button", "aria-label": "All notes", onclick: () => pick(null) }, icon("chevron-left"));
    const body = h("div.note-body.md", { "data-empty": String(!note.body), "data-placeholder": far ? "" : "Write something" });
    const tasks = h("div.note-tasks", { role: "list", "aria-label": "Tasks" });
    const adding = h("input.note-add", { placeholder: "Add a task", "aria-label": "Add a task", enterkeyhint: "done" });
    adding.onkeydown = async (e) => {
      if (e.key !== "Enter" || e.isComposing || !adding.value.trim()) return;
      e.preventDefault();
      const words = adding.value.trim();
      adding.value = "";
      try { await store.add(note, words, { board: note.id, owner: "user" }); }
      catch { adding.value ||= words; ark.toast("Not saved. Try again."); }
    };
    const decided = h("div.note-decided");
    const mentions = h("div.note-mentions");
    page.append(h("div.note-where", back, where), h("header.note-head", title, more), body, tasks, ...(far ? [] : [h("label.note-adding", icon("plus"), adding)]), decided, mentions);
    offerLinks(body, () => store.notes().filter((n) => n.id !== note.id).map((n) => n.goal));
    const draft = store.draft(note.id);
    let base = draft?.base ?? (note.body || "");
    // An agent may have written on the page meanwhile: both changes are kept when they touch
    // different lines, else the page as it is now comes back with the person's new lines after
    // it. Words that cannot be saved wait as the note's draft, also once it is closed.
    const save = async (text) => {
      const send = (next, was) => store.op(note, "board_change", { board: note.id, change: { body: next, was } });
      try {
        let got;
        try { got = await send(text, base); } catch (error) {
          if (!/changed since/.test(error?.message || "")) throw error;
          await store.readOne(note.project, note.place);
          const theirs = store.notes().find((n) => n.id === note.id)?.body || "";
          got = await send(mergeText(base, text, theirs) ?? keepBoth(base, text, theirs), theirs);
        }
        base = got.body || "";
        store.setDraft(note.id, null);
        store.put(note, "boards", got);
        return base;
      } catch (error) {
        if (!store.draft(note.id)) ark.toast("Not saved yet. It is tried again.");
        store.setDraft(note.id, { text, base });
        throw error;
      }
    };
    const shownEditor = inlineEditor(body, { text: draft?.text ?? base, readOnly: far, drawn: (root) => drawLinks(root, {
      known: (name) => !!named(name, note),
      open: (name) => { const to = named(name, note); if (to) pick(to.id); else if (!far) void create({ name, beside: note }); },
    }), save });
    editor = shownEditor;
    const retry = () => {
      const kept = store.draft(note.id);
      if (!kept || shownEditor.dirty()) return;
      void save(kept.text).then((next) => { if (editor === shownEditor) shownEditor.set(next); }, () => {});
    };
    retry();
    body.addEventListener("focusin", () => { body.dataset.empty = "false"; });
    body.addEventListener("focusout", () => { body.dataset.empty = String(!editor?.content().trim()); });
    parts = { id: note.id, title, fit, body, tasks, decided, mentions, where, retry, take: (next) => { if (!store.draft(note.id) && editor.set(next)) { base = next; body.dataset.empty = String(!next.trim()); } } };
  }

  function openTask(task) {
    open = task;
    form = taskForm({ store, ark, task, note: current(), leave: (kept) => {
      open = null; deps.side.hide(el);
      parts?.tasks.querySelector(`[data-id="${CSS.escape(kept?.id || task?.id || "")}"] .task-open`)?.focus();
    } });
    deps.side.show(el, form, () => { open = null; });
    form.querySelector("textarea")?.focus();
  }

  function draw() {
    if (open) {
      if (!store.removing.has(open.id) && form.orphan()) openTask(null);
      else form.update(store.items().find((w) => w.id === open.id));
    }
    const all = store.notes();
    if (shown && !all.some((n) => n.id === shown)) { close(); shown = null; }
    if (!shown && all.length && el.clientWidth >= 700) shown = all[0].id;
    el.dataset.reading = shown ? "true" : "false";
    const bare = store.loaded && !all.length;
    el.dataset.bare = String(bare);
    if (bare) {
      if (!page.querySelector(":scope > .empty")) { clear(rows); clear(page); page.append(emptyState({ pose: "friendly", line: "Write a goal. Your agents read it.", action: { label: "New note", run: () => void create() } })); }
      return;
    }
    drawList(all);
    const note = current();
    if (!note) { clear(page); parts = null; return; }
    if (parts?.id !== note.id) { clear(page); build(note); } else {
      if (document.activeElement !== parts.title) { parts.title.value = note.goal; parts.fit(); }
      parts.take(note.body || "");
    }
    parts.where.replaceChildren(icon("folder"), note.folder || "No folder");
    parts.where.toggleAttribute("data-none", !note.folder);
    const from = all.filter((n) => n.id !== note.id && linksTo(n.body, note.goal));
    parts.mentions.replaceChildren(...(from.length ? [h("h2", "Mentioned in"), ...from.map((n) => h("button.note-mention", { type: "button", onclick: () => pick(n.id) }, icon("file"), h("span.note-name", n.goal)))] : []));
    const focused = parts.tasks.contains(document.activeElement) ? [document.activeElement.closest("[data-id]")?.dataset.id, document.activeElement.className] : null;
    const items = store.items().filter((w) => w.board === note.id).sort((a, b) => (a.state === "done") - (b.state === "done"));
    parts.tasks.replaceChildren(...items.map((task) => taskRow({ store, ark, task, open: openTask })));
    if (focused?.[0]) parts.tasks.querySelector(`[data-id="${CSS.escape(focused[0])}"] .${focused[1]}`)?.focus();
    const answers = store.decisions(note);
    parts.decided.replaceChildren(...(answers.length ? [h("h2", "Decided"), ...answers.map(({ item, owner, question }) => h("div.note-decision",
      owner ? agentFace(owner, 24, store.agent(note.project, owner)?.look || "") : null,
      h("span.note-decision-text", h("span", question.title || question.line || item.title), h("span.note-answer", answered(question)))))] : []));
  }

  const off = store.on(() => { if (alive && !el.hidden) draw(); });
  // A side pane that closes gives the room a page needs after the list was drawn.
  const roomier = new ResizeObserver(() => { if (!shown) requestAnimationFrame(() => { if (alive && !el.hidden && !shown) draw(); }); });
  roomier.observe(el);
  const onScope = () => { if (alive && !el.hidden) draw(); };
  document.addEventListener("ark:scope", onScope);
  const take = (p) => {
    if (p?.note) { pick(p.note); draw(); }
    if (p?.new) void create();
  };
  store.recall();
  draw();
  take(params);
  void store.refresh();
  return {
    refresh: () => { draw(); parts?.retry(); void store.refresh(); },
    show: draw,
    update: take,
    hide() { editor?.flush(); open = null; deps.side.hide(el); },
    dispose() { alive = false; off(); roomier.disconnect(); document.removeEventListener("ark:scope", onScope); close(); },
  };
}

/// The person's answer in words.
function answered(question) {
  const decision = typeof question.answer === "string" ? question.answer : question.answer?.decision;
  return question.choices?.find((c) => c.decision === decision)?.label || (decision === "deny" ? "No" : "Yes");
}
