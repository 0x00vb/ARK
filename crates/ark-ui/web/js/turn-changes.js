// What an answer changed in the project (source, config, tests, text): one line under it, which
// opens the diff of exactly that answer's changes beside the chat. What it made for the person
// to open or send stays a card.

import { h, icon, clear } from "./dom.js";
import { kindOf } from "./file.js";
import { diffView, unified } from "./diff.js";

const MADE = new Set(["sheet", "document", "pdf", "image", "map", "model"]);
/// Made to open or send, though ARK has no viewer of its own for them.
const PACKED = /\.(pptx?|key|odp|odt|ods|rtf|epub|zip|gz|tar|7z|mp4|mov|webm|mp3|wav|m4a|psd|fig|blend|stl|step|dxf|dwg)$/i;
/// The most of one version that is read to compare it.
const LIMIT = 512 * 1024;
/// Past this many files each starts closed.
const OPEN = 8;

/// Whether a file of a turn is a card of its own. A Markdown file is one when the turn wrote it
/// new (a report); a change to one that was there is a change to the project's text.
export const deliverable = (path, isNew) => MADE.has(kindOf(path)) || PACKED.test(path) || (isNew && kindOf(path) === "markdown");

/// Restore, then Undo, then Restore again, for one file. `before` is the artifact with the file
/// as it was before the turn; the file as it is then is kept in turn.
export function restorer(api, name, before, after = () => {}) {
  let version = before;
  let restored = false;
  const label = h("span", "Restore");
  const btn = h("button.file-restore", { type: "button", title: "Put the file back as it was before this turn" }, icon("undo"), label);
  const run = async () => {
    btn.disabled = true;
    try {
      const r = await api.call("file_restore", { artifact: version });
      restored = !restored;
      if (r.undo) version = r.undo;
      label.textContent = restored ? "Undo" : "Restore";
      btn.title = restored ? "Put back this turn's version" : "Put the file back as it was before this turn";
      btn.hidden = !r.undo;
      after(restored);
      return true;
    } catch (e) {
      api.toast(e.message);
      return false;
    } finally {
      btn.disabled = false;
    }
  };
  btn.onclick = async () => {
    if (await run()) api.toast(restored ? `${name} is back as it was before this turn.` : `${name} has this turn's changes again.`);
  };
  return { btn, run, restored: () => restored };
}

/// The two versions of each file the turn's calls wrote or removed: path -> `{ before, after }`,
/// each the artifact's text, or null where there is no file. `lost`: it cannot be shown.
/// `detail(call)` answers the call's record, whose invocation names what it kept.
async function versions(api, { files, calls }, detail) {
  const kept = new Map(files.map((f) => [f.path, { before: f.before, after: undefined }]));
  for (const call of calls) {
    const mine = new Set(call.before.map((b) => b.artifact));
    for (const b of call.before) if (!call.files.includes(b.path)) kept.get(b.path).after = null;
    if (!call.files.length) continue;
    for (const path of call.files) kept.get(path).after = undefined;
    const produced = (await detail(call)).invocation?.produced || [];
    const read = await Promise.all(produced.filter((id) => !mine.has(id)).map((id) => api.call("artifact", { id, length: LIMIT })));
    for (const r of read) if (call.files.includes(r.artifact.path)) kept.get(r.artifact.path).after = r;
  }
  const text = (r) => (r && r.text != null && r.total <= LIMIT ? r.text : undefined);
  await Promise.all([...kept.values()].map(async (v) => {
    const before = v.before ? await api.call("artifact", { id: v.before, length: LIMIT }) : null;
    const after = v.after;
    v.lost = after === undefined ? "This version was not kept." : [before, after].some((r) => r && text(r) === undefined) ? "Too large or not text to compare." : "";
    v.before = before && text(before);
    v.after = after && text(after);
  }));
  return kept;
}

/// The side pane's view of one answer's changes. `turn`: `{ key, files: [{ path, before,
/// removed }], calls, detail(call) }`.
export function changesView(el, api, first) {
  el.classList.add("turn-diff");
  let shown = 0;
  let drawn = null;
  const draw = async (turn) => {
    if (turn.key === drawn) return;
    drawn = turn.key;
    const own = ++shown;
    clear(el).append(h("div.turn-diff-note", "Reading changes…"));
    let read;
    try {
      read = await versions(api, turn, turn.detail);
    } catch (error) {
      if (own !== shown) return;
      drawn = null;
      console.error("ark: could not read the changes", error);
      return void clear(el).append(h("div.turn-diff-note", "Could not read the changes. ", h("button.link", { type: "button", onclick: () => draw(turn) }, "Retry")));
    }
    if (own !== shown) return;
    const restores = [];
    const location = api.location;
    // A file the turn wrote new has nothing to go back to: it stays, and the button says so.
    const whole = turn.files.some((f) => !f.before) ? "Restore all but new" : "Restore all";
    const all = h("button.btn.small.ghost.turn-diff-all", { type: "button", onclick: async () => {
      all.disabled = true;
      const undo = restores.every((r) => r.restored());
      for (const r of restores) if (r.restored() === undo) await r.run();
      all.disabled = false;
    } }, whole);
    const word = () => { all.textContent = restores.every((r) => r.restored()) ? "Undo all" : whole; };
    const rows = turn.files.map((file) => {
      const { before, after, lost } = read.get(file.path);
      const cut = file.path.lastIndexOf("/") + 1;
      const restore = file.before ? restorer(api, file.path.slice(cut), file.before, word) : null;
      if (restore) restores.push(restore);
      const text = lost ? "" : unified(before, after);
      const body = h("div.turn-diff-body", { hidden: turn.files.length > OPEN });
      // Lines are drawn when the file is opened.
      let lines = null;
      const fill = () => {
        if (lines) return;
        lines = text ? diffView({ path: file.path, text, location }).el
        : h("div.turn-diff-note", lost || (file.removed || before == null ? "An empty file." : "No change in the text."),
          lost && !file.removed ? [" ", h("button.link", { type: "button", onclick: () => api.openFile(file.path) }, "Open file")] : null);
        body.append(lines);
      };
      if (!body.hidden) fill();
      const toggle = h("button.turn-diff-name", { type: "button", title: file.path, "aria-expanded": String(!body.hidden), onclick: () => {
        body.hidden = !body.hidden;
        toggle.setAttribute("aria-expanded", String(!body.hidden));
        fill();
      } },
        icon("chevron-right"),
        h("span.turn-diff-file", h("span", file.path.slice(cut)), cut ? h("span.turn-diff-dir", file.path.slice(0, cut - 1)) : null),
        file.removed ? h("span.turn-diff-tag", "Removed") : !file.before && !lost ? h("span.turn-diff-tag", "New") : null);
      return h("section", h("div.turn-diff-head", toggle, restore?.btn), body);
    });
    clear(el).append(h("div.turn-diff-top", restores.length > 1 ? all : null), ...rows);
  };
  void draw(first);
  return { update: (turn) => turn && void draw(turn), dispose: () => { shown++; } };
}
