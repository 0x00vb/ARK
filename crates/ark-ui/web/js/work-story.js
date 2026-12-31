// What is known of one piece of work, under its properties: what the agent does now, while it
// works, then its comments and activity, oldest first. Nothing to show is nothing drawn.

import { h, icon, agentFace, ago, waitingWords } from "./dom.js";
import { linked } from "./links.js";
import { liveLine, waitOf } from "./sidebar.js";
import { PERSON } from "./plan-store.js";

// This close to the end, the person is reading the newest.
const END = 32;

/// A step of a ticket's history as the person reads it. It is stored as agents read it too.
export const stepWords = ({ text, kind }) => kind !== "comment" && text === "gave it to the person" ? "gave it to you" : text;

export function workStory() {
  const doing = h("p.work-now", { hidden: true });
  const list = h("ol.work-log", { "aria-label": "Activity", "aria-live": "polite", "aria-relevant": "additions", hidden: true });
  const element = h("div.work-story", doing, list);
  const drawn = new Map();
  let line = "";

  function entry(step, find) {
    const { at_ms, by, kind } = step;
    const text = stepWords(step);
    const agent = by !== PERSON && by !== "chat" ? find(by) : null;
    const name = by === PERSON ? "You" : by === "chat" ? "ARK" : agent?.title || by;
    const when = h("time", { datetime: new Date(at_ms).toISOString() });
    if (kind !== "comment") return h("li.work-step", { title: `${name} ${text}` }, h("span", `${name} ${text}`), when);
    return h("li.work-comment", by === PERSON ? h("span.work-face", icon("person")) : agentFace(agent?.name || name, 24, agent?.look || ""),
      h("div.work-said", h("p.work-head", h("span.work-by", name), when), h("p.work-text", linked(text))));
  }

  function drawNow(agent, title) {
    const said = agent ? liveLine(agent, title) : null;
    const wait = agent && waitOf(agent);
    const next = wait ? JSON.stringify(wait) : said ? `${said.words}\n${said.when}` : "";
    if (next === line) return;
    line = next;
    doing.hidden = !said;
    doing.replaceChildren(...(said ? [h("span.agent-live-state", { "data-state": "working", "aria-hidden": "true" }), h("span.work-doing", wait ? waitingWords(wait) : said.words), wait ? null : h("time", said.when)].filter(Boolean) : []));
  }

  /// `agent` is the one at work now, else null. `log`: `[{ at_ms, by, text, kind? }]`.
  /// `find(name)` is an agent of the same project.
  function draw({ agent = null, title = "", log = [], find = () => null }) {
    drawNow(agent, title);
    const seen = new Map();
    const rows = log.map((step) => {
      const same = `${step.at_ms}\n${step.by}\n${step.kind || ""}\n${step.text}`;
      const nth = seen.get(same) || 0;
      seen.set(same, nth + 1);
      return [`${same}\n${nth}`, step];
    });
    const pane = element.closest(".pane-body");
    const atEnd = !!pane && pane.scrollHeight - pane.scrollTop - pane.clientHeight <= END;
    const kept = new Set(rows.map(([id]) => id));
    for (const [id, row] of drawn) if (!kept.has(id)) { row.remove(); drawn.delete(id); }
    let added = false;
    rows.forEach(([id, step], i) => {
      let row = drawn.get(id);
      if (!row) { row = entry(step, find); drawn.set(id, row); added = true; }
      row.querySelector("time").textContent = ago(step.at_ms);
      // A row that stays is not moved: a link in it keeps the focus.
      if (list.children[i] !== row) list.insertBefore(row, list.children[i] || null);
    });
    list.hidden = !rows.length;
    if (added && atEnd) pane.scrollTop = pane.scrollHeight;
  }

  return { element, draw };
}
