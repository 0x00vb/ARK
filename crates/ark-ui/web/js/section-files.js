// The files of one field, in order: equal squares, and a plus while there is room. A section's form
// and a plugin's `files` part draw them; the runtime's own calls read and add them.

import { h, clear, icon } from "./dom.js";
import { uploadFiles } from "./drop.js";
import { draggable } from "./drag.js";
import { bindContextMenu } from "./context-menu.js";
import { isVideo, lazyFile, typeOf } from "./lazy-file.js";
import { baseName } from "./thumbs.js";
import { MOST, tooMany } from "./section-values.js";
import { t } from "./words.js";

const MB = 1024 * 1024;
/// What a plugin's picker takes, and the most of each.
const TAKES = [[/\.(jpe?g|png|webp)$/i, "picture", 25 * MB], [/\.(mp4|mov)$/i, "video", 650 * MB]];
const ACCEPT = "image/jpeg,image/png,image/webp,video/mp4,video/quicktime";
const WRONG = t("This has to be a picture or a video: JPG, PNG, WebP, MP4 or MOV");

function refused(file) {
  if (/\.hei[cf]$/i.test(file.name)) return t("Save it as JPG");
  const taken = TAKES.find(([ends]) => ends.test(file.name));
  if (!taken) return WRONG;
  const [, kind, most] = taken;
  if (file.size <= most) return "";
  const has = { name: file.name, size: Math.round(file.size / MB), most: most / MB };
  return kind === "picture" ? t("{name} is {size} MB. A picture can be up to {most} MB", has) : t("{name} is {size} MB. A video can be up to {most} MB", has);
}

/// The runtime's calls on the files of the project `at` a section is in. Null without a chat of
/// that project, and while its computer has not said where its files are: nothing is put on this
/// one instead.
export const filesAt = (ark, at) => (!at?.chat || (!!at.place && !at.location) ? null : ark.at({ ...(at.location || { ...ark.summary().location, project: at.project }), session: at.chat }));

/// `files`: the runtime's calls at the project, null where nothing can be read or added (`why`
/// then says it, when the person can do something). `media`: only pictures and videos come in.
/// `change(paths)` when the person adds, orders or takes out; `busy(on)` while files are sent.
export function fileSquares({ ark, files, label, media = false, change, busy = () => {} }) {
  const box = h("div.sect-files", { role: "group", "aria-label": label });
  const says = h("p.sched-why", { role: "alert" }), heard = h("span.sr-only", { "aria-live": "polite" }), note = h("p.sect-files-why");
  const element = h("div.sect-files-box", box, says, note, heard);
  const input = h("input", { type: "file", multiple: true, hidden: true, accept: media ? ACCEPT : null });
  const made = new Map();
  let paths = [], edit = false, away = false, why = "", adding = [], upload = null, open = null;

  input.onchange = () => { void add([...input.files]); input.value = ""; };
  const taking = (e) => edit && !away && [...e.dataTransfer.types].includes("Files");
  box.ondragover = (e) => { if (taking(e)) { e.preventDefault(); e.stopPropagation(); } };
  box.ondrop = (e) => { if (!taking(e)) return; e.preventDefault(); e.stopPropagation(); void add([...e.dataTransfer.files]); };

  const can = () => edit && !away;
  const tell = (path) => { heard.textContent = t("{at} of {count}", { at: paths.indexOf(path) + 1, count: paths.length }); };
  const take = (next) => { paths = next; change([...next]); draw(); };

  function move(path, by) {
    const from = paths.indexOf(path), to = from + by;
    if (!can() || from < 0 || to < 0 || to >= paths.length) return;
    const next = [...paths];
    next.splice(to, 0, ...next.splice(from, 1));
    take(next);
    tell(path);
    made.get(path)?.focus();
    open?.draw();
  }

  function takeOut(path) {
    if (!can()) return;
    const at = paths.indexOf(path);
    open?.close();
    take(paths.filter((p) => p !== path));
    (made.get(paths[Math.min(at, paths.length - 1)]) || box.querySelector("button"))?.focus();
    ark.toast(t("Taken out"), { action: { label: t("Undo"), run: () => { if (!paths.includes(path) && paths.length < MOST) take([...paths.slice(0, at), path, ...paths.slice(at)]); } } });
  }

  /// A picture or a video large, with what can be done to it under the thumb.
  function large(path) {
    const title = h("div.title"), body = h("div.media-body"), foot = h("footer");
    const dialog = h("dialog.sect-open", h("div.pane-head", title, h("button.icon-btn", { type: "button", "aria-label": t("Close"), onclick: () => dialog.close() }, icon("x"))), body, foot);
    lazyFile(body, files, path, { large: true });
    const view = {
      close: () => dialog.close(),
      draw() {
        const at = paths.indexOf(path);
        title.textContent = t("{at} of {count}", { at: at + 1, count: paths.length });
        dialog.setAttribute("aria-label", title.textContent);
        foot.hidden = !can();
        const step = (words, by) => h("button.btn", { type: "button", disabled: at + by < 0 || at + by >= paths.length, onclick: () => move(path, by) }, words);
        clear(foot).append(h("div", step(t("Move earlier"), -1), step(t("Move later"), 1)), h("button.btn.ghost", { type: "button", onclick: () => takeOut(path) }, t("Take out")));
      },
    };
    dialog.addEventListener("close", () => { dialog.remove(); if (open === view) open = null; made.get(path)?.focus(); });
    open = view;
    view.draw();
    document.body.append(dialog);
    dialog.showModal();
  }

  function show(path) {
    const seen = typeOf(path);
    if (seen && (isVideo(path) || matchMedia("(pointer: coarse), (max-width: 640px)").matches)) large(path);
    else files.openFile(path);
  }

  function square(path) {
    const el = h("button.sect-square", { type: "button", "data-path": path, onclick: () => show(path) });
    lazyFile(el, files, path, {});
    el.onkeydown = (e) => {
      if (e.altKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) { e.preventDefault(); move(path, e.key === "ArrowLeft" ? -1 : 1); }
      if (e.key === "Delete" || e.key === "Backspace") { e.preventDefault(); takeOut(path); }
    };
    bindContextMenu(el, () => {
      const at = paths.indexOf(path);
      return [
        { label: t("Open"), run: () => show(path) },
        can() && at > 0 ? { label: t("Move earlier"), run: () => move(path, -1) } : null,
        can() && at < paths.length - 1 ? { label: t("Move later"), run: () => move(path, 1) } : null,
        can() ? { label: t("Take out"), apart: true, run: () => takeOut(path) } : null,
      ];
    });
    draggable(el, {
      // The others move to where they will stand, and the lifted one is the gap.
      target: (under) => {
        const over = under.closest?.(".sect-square[data-path]");
        if (!can() || over?.parentElement !== box) return null;
        if (over !== el) box.insertBefore(el, el.compareDocumentPosition(over) & Node.DOCUMENT_POSITION_FOLLOWING ? over.nextSibling : over);
        return { element: el };
      },
      drop: () => { const next = [...box.querySelectorAll("[data-path]")].map((s) => s.dataset.path); if (next.join("\n") !== paths.join("\n")) { take(next); tell(path); } },
      done: () => draw(),
    });
    return el;
  }

  const ring = (part) => {
    const span = h("span.sect-ring"), round = 2 * Math.PI * 14;
    span.innerHTML = `<svg viewBox="0 0 32 32" aria-hidden="true"><circle cx="16" cy="16" r="14"/><circle cx="16" cy="16" r="14" stroke-dasharray="${round}" stroke-dashoffset="${round * (1 - part)}" ${part ? "" : 'opacity="0"'}/><rect x="12" y="12" width="8" height="8" rx="2"/></svg>`;
    return span;
  };

  function draw() {
    for (const [path, el] of made) if (!paths.includes(path)) { el.remove(); made.delete(path); }
    const squares = paths.map((path, i) => {
      const el = made.get(path) || made.set(path, square(path)).get(path);
      el.setAttribute("aria-label", t("{name}, {at} of {count}", { name: baseName(path), at: i + 1, count: paths.length }));
      return el;
    });
    const sending = adding.map((a) => a.el ||= h("button.sect-square", { type: "button", "data-adding": "", "aria-label": t("Stop adding {name}", { name: a.file.name }), onclick: () => stop() }, a.url ? h("img", { src: a.url, alt: "", draggable: "false" }) : null, ring(a.part)));
    const room = paths.length + adding.length < MOST;
    const plus = edit && room ? h("button.sect-square.sect-add", { type: "button", "aria-label": t("Add to {field}", { field: label }), disabled: away, onclick: () => input.click() }, icon("plus")) : null;
    const held = box.contains(document.activeElement) ? document.activeElement : null;
    box.replaceChildren(...squares, ...sending, ...(plus ? [plus] : []), input);
    if (held?.isConnected) held.focus({ preventScroll: true });
    box.toggleAttribute("data-away", away);
    note.textContent = why;
    note.hidden = !why;
  }

  async function add(picked) {
    if (!can() || !picked.length) return;
    const wrong = media ? picked.map(refused).find(Boolean) : "";
    const fit = media ? picked.filter((f) => !refused(f)) : picked;
    const taken = fit.slice(0, Math.max(0, MOST - paths.length - adding.length));
    const over = fit.length - taken.length;
    says.textContent = over ? tooMany(over) : wrong || "";
    if (!taken.length) return;
    const mine = taken.map((file) => ({ file, part: 0, url: /^image\//.test(file.type) ? URL.createObjectURL(file) : null }));
    const total = taken.reduce((n, f) => n + f.size, 0);
    let sent = 0;
    const going = {
      stopped: false,
      sent(bytes) {
        sent += bytes;
        let start = 0;
        for (const a of mine) {
          a.part = a.file.size ? Math.min(1, Math.max(0, (sent - start) / a.file.size)) : Number(sent >= total);
          start += a.file.size;
          a.el?.lastElementChild.replaceWith(ring(a.part));
        }
      },
    };
    upload = going;
    adding = mine;
    busy(true);
    draw();
    try {
      const added = await uploadFiles(files, taken, going);
      if (added && !going.stopped) { adding = []; take([...paths, ...added].slice(0, MOST)); }
    } catch (error) {
      if (!going.stopped) says.textContent = t("Not added: {why}", { why: error.message });
    } finally {
      for (const a of mine) if (a.url) URL.revokeObjectURL(a.url);
      if (upload === going) { upload = null; adding = []; busy(false); draw(); }
    }
  }

  function stop() {
    if (!upload) return;
    upload.stopped = true;
    upload = null;
    adding = [];
    busy(false);
    draw();
  }

  return {
    element,
    stop,
    /// What the row holds now. `edit`: the person may change it here; `away`: its computer does
    /// not answer; `why`: what to do before they can; `api`: the calls on the files, when there
    /// were none.
    set(next, how = {}) {
      if (how.api && !files) { files = how.api; for (const el of made.values()) el.remove(); made.clear(); }
      paths = [...next];
      ({ edit = false, away = false, why = "" } = how);
      draw();
      open?.draw();
    },
  };
}
