// Notes: a page per goal, with its tasks in it. A note is a board's page (ark-orchestrate's
// `Board.body`): the agents of the project read it and write on it, and the tasks under it are
// the same ones Plan shows. What the person answered on those tasks is listed as decided.

import { h, clear, icon, agentFace } from "./dom.js";
import { emptyState } from "./empty.js";
import { inlineEditor, keepBoth, mergeText } from "./md-inline.js";
import { taskForm, taskRow } from "./task-form.js";

const UNDO_MS = 6000;

export function registerNotes(ark, deps) {
  ark.view({ id: "notes", title: "Notes", icon: "file", nav: "Notes", when: () => deps.hasAgents(), render: (el, params) => notes(el, ark, deps.store, params) });
}

function notes(el, ark, store, params) {
  el.classList.add("notes");
  const list = h("nav.note-list", { "aria-label": "Notes" });
  const page = h("article.note-page");
  const panel = h("div.sched-panel", { hidden: true });
  el.append(list, page, panel);
  let shown = null, open = null, editor = null, parts = null, alive = true;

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
    panel.hidden = true; clear(panel); clear(page);
  }

  async function create() {
    const project = store.target();
    if (!project) return;
    const taken = new Set(store.notes().map((n) => n.goal));
    let name = "Untitled";
    for (let n = 2; taken.has(name); n++) name = `Untitled ${n}`;
    try {
      const made = await store.addNote(project, name);
      pick(made.id);
      parts?.title.focus(); parts?.title.select();
    } catch { ark.toast("The note was not made. Try again."); }
  }

  function remove(note) {
    const back = store.remove(note, "board_remove", UNDO_MS);
    if (shown === note.id) pick(null);
    list.querySelector("button")?.focus();
    ark.toast("Note deleted", { action: { label: "Undo", run: () => { back(); pick(note.id); } } });
  }

  function drawList(all) {
    const focused = list.contains(document.activeElement) ? document.activeElement.dataset.id : null;
    const many = new Set(all.map((n) => n.project)).size > 1;
    clear(list);
    list.append(h("div.note-list-head", h("button.btn.primary.small", { type: "button", onclick: () => void create() }, "New")),
      ...all.map((n) => h("button.note-item", { type: "button", "data-id": n.id, "aria-current": n.id === shown ? "true" : null, onclick: () => { pick(n.id); } },
        h("span.note-name", n.goal), many ? h("span.note-where", store.projectName(n.project)) : null)));
    if (focused) list.querySelector(`[data-id="${CSS.escape(focused)}"]`)?.focus();
  }

  /// The page is built once per note: what changes behind it never touches an open line.
  function build(note) {
    const far = !!note.place;
    const title = h("textarea.note-title", { rows: 1, "aria-label": "Title", readonly: far, spellcheck: "true", enterkeyhint: "done" }, note.goal);
    const fit = () => { title.style.height = "0"; title.style.height = `${title.scrollHeight}px`; };
    title.oninput = () => { if (/\n/.test(title.value)) title.value = title.value.replace(/\s*\n\s*/g, " "); fit(); };
    let wide = 0;
    new ResizeObserver(([seen]) => { if (seen.contentRect.width !== wide) { wide = seen.contentRect.width; requestAnimationFrame(fit); } }).observe(title);
    const rename = () => {
      const now = current(), goal = title.value.trim();
      if (!now || !goal) { title.value = now?.goal || ""; fit(); return; }
      if (goal !== now.goal) void store.changeNote(now, { goal }).then((ok) => { if (!ok) { title.value = current()?.goal || ""; fit(); } });
    };
    title.onblur = rename;
    title.onkeydown = (e) => { if (e.key === "Enter" && !e.isComposing) { e.preventDefault(); rename(); body.querySelector("[data-lines]")?.focus(); } };
    const more = far ? null : h("button.icon-btn", { type: "button", title: "More", "aria-label": "Note options", "aria-haspopup": "menu", onclick: () => ark.popover(more, [
      h("button.menu-item.danger", { type: "button", role: "menuitem", onclick: () => { document.querySelector(".popover")?.remove(); remove(current()); } }, "Delete note"),
    ], { end: true }) }, icon("more"));
    const back = h("button.icon-btn.note-back", { type: "button", "aria-label": "All notes", onclick: () => pick(null) }, icon("chevron-left"));
    const body = h("div.note-body.md", { "data-empty": String(!note.body), "data-placeholder": far ? "" : "Write something" });
    const tasks = h("div.note-tasks", { role: "list", "aria-label": "Tasks" });
    const adding = h("input.note-add", { placeholder: "Add a task", "aria-label": "Add a task", enterkeyhint: "done" });
    adding.onkeydown = async (e) => {
      if (e.key !== "Enter" || e.isComposing || !adding.value.trim()) return;
      e.preventDefault();
      const words = adding.value.trim();
      adding.value = "";
      try { await store.add(note.project, words, { board: note.id, owner: "user" }); }
      catch { adding.value ||= words; ark.toast("Not saved. Try again."); }
    };
    const decided = h("div.note-decided");
    page.append(h("header.note-head", back, title, more), body, tasks, ...(far ? [] : [h("label.note-adding", icon("plus"), adding)]), decided);
    const draft = store.draft(note.id);
    let base = draft?.base ?? (note.body || "");
    // An agent may have written on the page meanwhile: both changes are kept when they touch
    // different lines, else the page as it is now comes back with the person's new lines after
    // it. Words that cannot be saved wait as the note's draft, also once it is closed.
    const save = async (text) => {
      const send = (next, was) => store.op(note.project, "board_change", { board: note.id, change: { body: next, was } });
      try {
        let got;
        try { got = await send(text, base); } catch (error) {
          if (!/changed since/.test(error?.message || "")) throw error;
          await store.readOne(note.project);
          const theirs = store.notes().find((n) => n.id === note.id)?.body || "";
          got = await send(mergeText(base, text, theirs) ?? keepBoth(base, text, theirs), theirs);
        }
        base = got.body || "";
        store.setDraft(note.id, null);
        store.put(note.project, "boards", got);
        return base;
      } catch (error) {
        if (!store.draft(note.id)) ark.toast("Not saved yet. It is tried again.");
        store.setDraft(note.id, { text, base });
        throw error;
      }
    };
    const shownEditor = inlineEditor(body, { text: draft?.text ?? base, readOnly: far, drawn: () => {}, save });
    editor = shownEditor;
    const retry = () => {
      const kept = store.draft(note.id);
      if (!kept || shownEditor.dirty()) return;
      void save(kept.text).then((next) => { if (editor === shownEditor) shownEditor.set(next); }, () => {});
    };
    retry();
    body.addEventListener("focusin", () => { body.dataset.empty = "false"; });
    body.addEventListener("focusout", () => { body.dataset.empty = String(!editor?.content().trim()); });
    parts = { id: note.id, title, fit, body, tasks, decided, retry, take: (next) => { if (!store.draft(note.id) && editor.set(next)) { base = next; body.dataset.empty = String(!next.trim()); } } };
  }

  function openTask(task) {
    open = task;
    clear(panel);
    panel.append(taskForm({ store, ark, task, note: current(), leave: (kept) => {
      open = null; panel.hidden = true; clear(panel);
      parts?.tasks.querySelector(`[data-id="${CSS.escape(kept?.id || task.id)}"] .task-open`)?.focus();
    } }));
    panel.hidden = false;
    panel.querySelector("textarea")?.focus();
  }

  function draw() {
    const all = store.notes();
    if (shown && !all.some((n) => n.id === shown)) { close(); shown = null; }
    if (!shown && all.length && el.clientWidth >= 700) shown = all[0].id;
    el.dataset.reading = shown ? "true" : "false";
    const bare = store.loaded && !all.length;
    el.dataset.bare = String(bare);
    if (bare) {
      if (!page.querySelector(":scope > .empty")) { clear(list); clear(page); page.append(emptyState({ pose: "friendly", line: "Write a goal. Your agents read it.", action: { label: "New note", run: () => void create() } })); }
      return;
    }
    drawList(all);
    const note = current();
    if (!note) { clear(page); parts = null; return; }
    if (parts?.id !== note.id) { clear(page); build(note); } else {
      if (document.activeElement !== parts.title) { parts.title.value = note.goal; parts.fit(); }
      parts.take(note.body || "");
    }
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
    hide: () => editor?.flush(),
    dispose() { alive = false; off(); document.removeEventListener("ark:scope", onScope); close(); },
  };
}

/// The person's answer in words.
function answered(question) {
  const decision = typeof question.answer === "string" ? question.answer : question.answer?.decision;
  return question.choices?.find((c) => c.decision === decision)?.label || (decision === "deny" ? "No" : "Yes");
}
