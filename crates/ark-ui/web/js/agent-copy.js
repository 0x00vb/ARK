// A chat's own copy of the person's folder (ADR 0190): one line over its composer with
// the branch it is on and what changed there, and the view that shows the changes and brings
// them. The words for why they cannot be brought come from the runtime.

import { h, icon, clear } from "./dom.js";
import { fileSection, OPEN } from "./turn-changes.js";

/// The line asks again at most this often while agents work.
const EVERY = 4000;
const files = (n) => `${n} file${n === 1 ? "" : "s"}`;
const chatOf = (of) => ({ project: of.project, agent: of.agent, session: of.session || "" });
const read = async (api, of, more) => (await api.call("agent_copy", { ...chatOf(of), copy: true, ...more })).copy || null;

/// What the agent is asked when only it can settle why its work cannot be brought.
const ASK = {
  conflict: (copy) => `Merge ${copy.into} into ${copy.branch} and settle the conflicts in ${copy.conflicts.join(", ")}.`,
  unfinished: () => "You stopped in the middle of a merge or a rebase. Finish it, or undo it without losing your work.",
  repository: (copy) => `${copy.repositories.join(", ")} is a repository of its own inside mine. If its files belong here, make them plain files of this repository and commit them. If not, move it out of the folder.`,
};

/// The line. `target()` is `{ project, agent, session, name }` of the chat on screen, or null; `write`
/// puts text in its composer.
export function copyLine(api, { target, write }) {
  const el = h("div.place-line", { role: "status", "data-tone": "branch", hidden: true });
  let drawn = "";
  let asked = 0;
  let timer = 0;
  const same = (of) => { const now = target(); return !!now && JSON.stringify(chatOf(now)) === JSON.stringify(chatOf(of)); };
  const draw = (of, copy) => {
    const n = copy?.files.length || 0;
    const sig = copy && (n || copy.working || copy.says) ? JSON.stringify([of, copy.branch, n, !!copy.says]) : "";
    if (sig === drawn) return;
    drawn = sig;
    el.hidden = !sig;
    clear(el);
    if (!sig) return;
    el.append(icon("branch"), h("span.place-line-text", h("span.place-branch", { title: copy.branch }, copy.branch), n ? h("span", `\u00a0· ${files(n)} changed`) : null));
    if (n || copy.says) el.append(h("button.btn.small", { type: "button", onclick: () => {
      api.openSide("agent-copy", "Changes", copyView, { of, write, after: () => void refresh() });
    } }, "Review"));
  };
  async function refresh() {
    clearTimeout(timer);
    timer = 0;
    const own = ++asked, of = target();
    if (!of) return draw(null, null);
    try {
      const copy = await read(api, of);
      if (own === asked && same(of)) draw(of, copy);
    } catch (error) {
      // The line keeps what was last known; the next piece of news asks again.
      console.warn("ark: could not read an agent's copy", error);
    }
  }
  return {
    el,
    refresh,
    /// Another chat is on screen: the line of the one before goes at once.
    reset() { asked++; draw(null, null); return refresh(); },
    later() { timer ||= setTimeout(refresh, EVERY); },
    dispose() { asked++; clearTimeout(timer); },
  };
}

/// The side pane's view of a copy. `first`: `{ of, write, after }`, as the line gives it.
export function copyView(el, api, first) {
  el.classList.add("turn-diff");
  let shown = 0;
  let now = first;
  const note = (...said) => h("div.turn-diff-note", { role: "status" }, ...said);
  const again = (label) => h("button.link", { type: "button", onclick: () => void draw() }, label);
  async function bring(button, copy) {
    button.disabled = true;
    const { of, after } = now;
    try {
      const { brought } = await api.call("agent_copy", { ...chatOf(of), bring: copy.seen });
      api.toast(`${files(brought)} brought into ${copy.into}`);
      after();
    } catch (error) {
      api.toast(error.message);
    }
    await draw();
  }
  async function draw() {
    const own = ++shown;
    const { of, write } = now;
    if (!el.childElementCount) el.append(note("Reading changes…"));
    let copy;
    try {
      copy = await read(api, of, { diffs: true });
    } catch (error) {
      if (own !== shown) return;
      console.error("ark: could not read the changes", error);
      return void clear(el).append(note("Could not read the changes. ", again("Retry")));
    }
    if (own !== shown) return;
    if (!copy?.files.length && !copy?.says) return void clear(el).append(note("No changes to bring."));
    const button = h("button.btn.small.primary.turn-diff-all", { type: "button", disabled: copy.working || copy.state !== "ready" }, `Bring to ${copy.into || "your folder"}`);
    button.onclick = () => void bring(button, copy);
    const ask = !copy.working && write && ASK[copy.state]?.(copy);
    const settle = ask
      ? h("button.btn.small", { type: "button", onclick: () => write(ask) }, `Ask ${of.name || of.agent}`)
      : again("Look again");
    clear(el).append(
      h("div.turn-diff-top", h("span.turn-diff-note", copy.branch), button),
      ...(copy.says ? [note(copy.says, " ", settle)] : []),
      ...copy.files.map((file, i) => fileSection({
        id: `agent-copy-${own}-${i}`, path: file.path, tag: { added: "New", removed: "Removed" }[file.kind], open: copy.files.length <= OPEN,
        text: file.diff || "", empty: file.diff == null ? "Too large to show." : "Nothing to compare as text.", location: api.location,
      }).el),
    );
  }
  void draw();
  return { update: (next) => { if (next) { now = next; clear(el); void draw(); } }, dispose: () => { shown++; } };
}
