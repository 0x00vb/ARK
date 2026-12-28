// Documents: the documents, sheets and PDFs of the person's projects and of their agents, on each
// of their computers, last changed first. Nothing is stored here: each computer looks in its
// folders when it is asked.

import { h, icon, ago } from "./dom.js";
import { bindContextMenu } from "./context-menu.js";
import { echo, emptyState } from "./empty.js";
import { KIND_ICON } from "./file.js";
import { partsOf } from "./section-store.js";

const nameOf = (path) => path.split("/").pop();

/// What each part last said with no search, so the page opens with it.
const last = new Map();

export function registerDocuments(ark, deps) {
  ark.view({ id: "documents", title: "Documents", icon: "doc", nav: "Documents", when: () => deps.hasAgents(), render: (el) => documents(el, ark, deps) });
}

/// The row that keeps `document` in the sidebar.
const rowFor = (at, document) => ({ kind: "file", project: at.project, place: at.place, path: document.path, session: document.session });

function documents(el, ark, { call, loadAgents, hidden, kept, open }) {
  el.classList.add("docs");
  const find = h("input.note-find.docs-find", { type: "search", placeholder: "Search", "aria-label": "Search documents", spellcheck: "false" });
  const list = h("div.docs-rows", { role: "list" });
  const stage = h("div.docs-stage", { hidden: true });
  el.append(h("div.docs-head", find), list, stage);
  let parts = null, found = last, asked = 0, alive = true, soon, reading = true, missed = false;

  async function read() {
    const mine = ++asked, words = find.value.trim();
    reading = true;
    const [listed, agents] = await Promise.all([call("projects", {}), loadAgents()]).catch(() => []);
    if (mine !== asked || !alive) return;
    if (listed) parts = partsOf(listed, agents, hidden());
    const next = words ? new Map() : last;
    if (!words && listed) for (const key of last.keys()) if (!parts.has(key)) last.delete(key);
    let silent = !listed;
    const take = (key, got) => {
      if (mine !== asked || !alive) return;
      next.set(key, got);
      found = next;
      draw();
    };
    // Each computer's come as they are read; what a computer that is away said last stays.
    await Promise.all([...parts || []].map(async ([key, at]) => {
      if (at.away) { if (next.has(key)) take(key, { ...next.get(key), at }); else silent = true; return; }
      const got = await call("folder_documents", { project: at.project, search: words, ...(at.place ? { place: at.place } : {}) }).catch(() => null);
      if (got) take(key, { at, ...got });
      else silent = true;
    }));
    if (mine !== asked || !alive) return;
    reading = false;
    missed = silent;
    found = next;
    draw();
  }

  /// Newest first. Two projects can share a folder: a file is listed once.
  function all() {
    const seen = new Set(), rows = [];
    for (const { at, documents } of found.values()) {
      for (const document of documents) {
        const key = `${at.place}\n${document.folder}\n${document.path}`;
        if (seen.has(key)) continue;
        seen.add(key);
        rows.push({ at, document, key });
      }
    }
    return rows.sort((a, b) => b.document.modified - a.document.modified);
  }

  function draw() {
    const rows = all(), words = find.value.trim(), focused = list.contains(document.activeElement) ? document.activeElement.dataset.id : null;
    const none = !rows.length && !reading;
    find.hidden = none && !words;
    list.hidden = none; stage.hidden = !none;
    if (none) {
      stage.replaceChildren(emptyState(missed ? { line: "Not everything answered", status: true, action: { label: "Look again", ghost: true, run: () => { void read(); draw(); } } } : words
        ? { line: `Nothing for ${echo(words)}`, status: true, action: { label: "Clear search", ghost: true, run: () => { find.value = ""; find.focus(); void read(); } } }
        : { pose: "organizes", line: "No documents yet", action: { label: "Ask ARK for one", run: () => void ark.compose("Write a document about ") } }));
      return;
    }
    if (!rows.length) {
      if (!words) list.replaceChildren(...Array.from({ length: 3 }, () => h("div.recent-ghost", { "aria-hidden": "true" }, h("span"), h("span"))));
      return;
    }
    const more = [...found.values()].reduce((sum, part) => sum + part.more, 0);
    const top = list.scrollTop;
    list.replaceChildren(...rows.map(line), ...(more ? [h("p.docs-more", `${more.toLocaleString()} older. Search finds them.`)] : []));
    list.scrollTop = top;
    if (focused) [...list.children].find((row) => row.dataset.id === focused)?.focus();
  }

  function line({ at, document, key }) {
    const where = nameOf(document.folder.replaceAll("\\", "/")), inside = document.path.split("/").slice(0, -1);
    const row = h("button.docs-row", { type: "button", role: "listitem", "data-id": key, title: document.path, disabled: !!at.away, onclick: () => open(rowFor(at, document)) },
      icon(KIND_ICON[document.kind] || "file"), h("span.docs-name", nameOf(document.path)), h("span.docs-where", [where, ...inside].filter(Boolean).join(" / ")), h("span.docs-when", ago(document.modified)));
    bindContextMenu(row, () => [{ label: "Open", run: () => open(rowFor(at, document)) }, kept.item(rowFor(at, document))]);
    return row;
  }

  find.oninput = () => { clearTimeout(soon); soon = setTimeout(() => void read(), 150); };
  el.addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.isComposing || e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.target === find) {
      if (e.key === "Escape" && find.value) { e.preventDefault(); find.value = ""; void read(); }
      if (e.key === "ArrowDown") { e.preventDefault(); list.querySelector(".docs-row:enabled")?.focus(); }
      return;
    }
    if (e.key === "/") { e.preventDefault(); find.focus(); return; }
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (!step || !e.target.matches(".docs-row")) return;
    e.preventDefault();
    const rows = [...list.querySelectorAll(".docs-row:enabled")], next = rows[rows.indexOf(e.target) + step];
    (next || (step < 0 ? find : null))?.focus();
  });
  draw();
  void read();
  return { refresh: () => void read(), dispose() { alive = false; clearTimeout(soon); } };
}
