// What an answer changed in the project (source, config, tests, text): one line under it, which
// opens the diff of exactly that answer's changes beside the chat. What it made for the person
// to open or send stays a card.

import { h, icon, clear } from "./dom.js";
import { kindOf } from "./file.js";
import { diffLines, diffView, unified } from "./diff.js";

const MADE = new Set(["sheet", "document", "pdf", "image", "map", "model"]);
/// Made to open or send, though ARK has no viewer of its own for them.
const PACKED = /\.(pptx?|key|odp|odt|ods|rtf|epub|zip|gz|tar|7z|mp4|mov|webm|mp3|wav|m4a|psd|fig|blend|stl|step|dxf|dwg)$/i;
/// The most of one version that is read to compare it.
const LIMIT = 512 * 1024;
/// Past this many files each starts closed.
export const OPEN = 8;

/// Whether a file of a turn is a card of its own. A Markdown file is one when the turn wrote it
/// new (a report); a change to one that was there is a change to the project's text.
export const deliverable = (path, isNew) => MADE.has(kindOf(path)) || PACKED.test(path) || (isNew && kindOf(path) === "markdown");

/// Restore, then Undo, for one file, never over a later change unless the person says so a
/// second time. `before`: the artifact with the file as it was before the answer. `left()`: the
/// one the answer wrote, null when it removed the file, undefined when it was not kept. The
/// host compares the file with it. `note` says why a restore waits, with the step that does it
/// anyway. `run()` answers "done", "changed" or "failed".
export function restorer(api, { name, before, left, after = () => {} }) {
  let restored = false;
  let undo = null;
  const label = h("span");
  const btn = h("button.file-restore", { type: "button" }, icon("undo"), label);
  const note = h("span.file-note", { role: "status", hidden: true });
  const paint = () => {
    label.textContent = restored ? "Undo" : "Restore";
    btn.setAttribute("aria-label", restored ? `Undo restore of ${name}` : `Restore ${name}`);
    btn.title = restored ? "Put back this answer's version" : "Put the file back as it was before this answer";
    // A file that was not there before the restore has nothing to undo to.
    btn.hidden = restored && !undo;
  };
  const run = async (force = false) => {
    btn.disabled = true;
    try {
      const artifact = restored ? undo : before;
      const expect = restored ? before : await left();
      const r = await api.call("file_restore", force ? { artifact, force } : { artifact, expect: expect === undefined ? "" : expect });
      if (r.state === "changed") {
        const why = restored ? "This file changed since it was restored."
          : expect === undefined ? "Could not check this file for later changes." : "This file changed since this answer.";
        note.hidden = false;
        clear(note).append(why, " ", h("button.link", { type: "button", "aria-label": `${restored ? "Undo" : "Restore"} ${name} anyway`, onclick: () => say(true) }, restored ? "Undo anyway" : "Restore anyway"));
        return "changed";
      }
      note.hidden = true;
      restored = !restored;
      undo = r.undo;
      paint();
      after(restored);
      return "done";
    } catch (e) {
      api.toast(e.message);
      return "failed";
    } finally {
      btn.disabled = false;
    }
  };
  const say = async (force) => {
    if (await run(force) === "done") api.toast(restored ? `${name} is back as it was before this answer.` : `${name} has this answer's changes again.`);
  };
  btn.onclick = () => say(false);
  paint();
  /// Offer Undo again for a restore made before this view was opened.
  const recall = async () => {
    const r = await api.call("file_restore", { artifact: before, check: true });
    if (!r.restored) return;
    restored = true;
    undo = r.undo;
    paint();
    after(restored);
  };
  return { btn, note, run, recall, restored: () => restored };
}

/// What the answer's calls left at each of `paths`: the artifact it wrote, null when it removed
/// the file, undefined when it was not kept. `detail(call)` answers the call's record, whose
/// invocation names what it kept.
async function written(api, paths, calls, detail) {
  const left = new Map(paths.map((path) => [path, undefined]));
  for (const call of calls) {
    const mine = new Set(call.before.map((b) => b.artifact));
    for (const b of call.before) if (left.has(b.path) && !call.files.includes(b.path)) left.set(b.path, null);
    const wrote = call.files.filter((path) => left.has(path));
    if (!wrote.length) continue;
    for (const path of wrote) left.set(path, undefined);
    const produced = (await detail(call)).invocation?.produced || [];
    const read = await Promise.all(produced.filter((id) => !mine.has(id)).map((id) => api.call("artifact", { id, length: LIMIT })));
    for (const r of read) if (wrote.includes(r.artifact.path)) left.set(r.artifact.path, r);
  }
  return left;
}

/// The id a restore compares one file with, for a card that was not opened as a diff.
export async function leftAt(api, path, calls, detail) {
  const r = (await written(api, [path], calls, detail)).get(path);
  return r && r.artifact.id;
}

/// The two versions of each file of the answer: path -> `{ before, after, left, lost }`, the
/// texts (null where there is no file), and why they cannot be shown.
async function versions(api, { files, calls, detail }) {
  const left = await written(api, files.map((f) => f.path), calls, detail);
  const text = (r) => (r && r.text != null && r.total <= LIMIT ? r.text : undefined);
  return new Map(await Promise.all(files.map(async (f) => {
    const before = f.before ? await api.call("artifact", { id: f.before, length: LIMIT }) : null;
    const after = left.get(f.path);
    const lost = after === undefined ? "This version was not kept."
      : [before, after].some((r) => r && text(r) === undefined) ? "Too large or not text to compare." : "";
    return [f.path, { before: before && text(before), after: after && text(after), left: after && after.artifact.id, lost }];
  })));
}

/// One file of a list of changes: its name, which opens and closes its diff. `empty` stands in
/// for a diff with no lines.
export function fileSection({ id, path, tag, open, text, empty, location, actions = [], note = null }) {
  const cut = path.lastIndexOf("/") + 1;
  const body = h("div.turn-diff-body", { id, hidden: !open });
  // Lines are drawn when the file is opened.
  let lines = null;
  const fill = () => {
    if (lines) return;
    lines = diffLines(text).length ? diffView({ path, text, location }).el : h("div.turn-diff-note", empty);
    body.append(lines);
  };
  if (open) fill();
  const toggle = h("button.turn-diff-name", { type: "button", title: path, "aria-expanded": String(open), "aria-controls": id, onclick: () => {
    body.hidden = !body.hidden;
    toggle.setAttribute("aria-expanded", String(!body.hidden));
    fill();
  } },
    icon("chevron-right"),
    h("span.turn-diff-file", h("span", path.slice(cut)), cut ? h("span.turn-diff-dir", path.slice(0, cut - 1)) : null),
    tag ? h("span.turn-diff-tag", tag) : null);
  return { el: h("section", h("div.turn-diff-head", toggle, ...actions), note, body) };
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
      read = await versions(api, turn);
    } catch (error) {
      if (own !== shown) return;
      drawn = null;
      console.error("ark: could not read the changes", error);
      return void clear(el).append(h("div.turn-diff-note", "Could not read the changes. ", h("button.link", { type: "button", onclick: () => draw(turn) }, "Retry")));
    }
    if (own !== shown) return;
    const restores = [];
    const location = api.location;
    const summary = h("div.turn-diff-note", { role: "status", hidden: true });
    const all = h("button.btn.small.ghost.turn-diff-all", { type: "button", onclick: async () => {
      all.disabled = true;
      const undo = restores.every((r) => r.restored());
      const left = { changed: [], failed: [] };
      for (const r of restores) if (r.restored() === undo) left[await r.run()]?.push(r.name);
      const lines = [
        left.changed.length && `Left as they are, changed since: ${left.changed.join(", ")}.`,
        left.failed.length && `Could not restore: ${left.failed.join(", ")}.`,
      ].filter(Boolean);
      summary.hidden = !lines.length;
      summary.textContent = lines.join(" ");
      all.disabled = false;
    } }, "Restore all");
    const word = () => { all.textContent = restores.every((r) => r.restored()) ? "Undo all" : "Restore all"; };
    const rows = turn.files.map((file, i) => {
      const { before, after, left, lost } = read.get(file.path);
      const cut = file.path.lastIndexOf("/") + 1;
      const name = file.path.slice(cut);
      // A removed file that is back can be opened.
      const opener = h("button.link.turn-diff-open", { type: "button", hidden: true, "aria-label": `Open ${name}`, onclick: () => api.openFile(file.path) }, "Open");
      const restore = file.before ? restorer(api, { name, before: file.before, left: () => left, after: (restored) => {
        opener.hidden = !(file.removed && restored);
        word();
      } }) : null;
      if (restore) {
        restores.push({ ...restore, name: file.path });
        restore.recall().catch((error) => console.error("ark: could not ask about a restore", error));
      }
      const text = lost ? "" : unified(before, after);
      return fileSection({
        id: `turn-diff-${own}-${i}`, path: file.path, open: turn.files.length <= OPEN, text, location,
        tag: file.removed ? "Removed" : !file.before && !lost ? "New" : "",
        empty: [lost || (file.removed || before == null ? "An empty file." : "No change in the text."),
          lost && !file.removed ? [" ", h("button.link", { type: "button", onclick: () => api.openFile(file.path) }, "Open file")] : null],
        actions: [opener, restore?.btn], note: restore?.note,
      }).el;
    });
    // A file the answer wrote new has nothing to go back to: Restore all leaves it, and says so.
    const fresh = turn.files.filter((f) => !f.before).map((f) => f.path);
    const many = restores.length > 1;
    clear(el).append(h("div.turn-diff-top", many ? all : null),
      ...(many && fresh.length ? [h("div.turn-diff-note", `New files stay: ${fresh.join(", ")}.`)] : []), summary, ...rows);
  };
  void draw(first);
  return { update: (turn) => turn && void draw(turn), dispose: () => { shown++; } };
}
