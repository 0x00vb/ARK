// The line an agent's change of the person's other agents leaves in the chat, with Undo
// (ADR 0175). It reads what the call gave the model (`agents.permissions`): the kept change, the
// agents it changed and the ones it left as they were.

import { h } from "./dom.js";
import { registry } from "./ext.js";

/// How long Redo stays after Undo.
const REDO_MS = 10_000;

const agents = (names) => (names.length === 1 ? names[0] : `${names.length} agents`);

/// An agent a call left as it was, in the words the person reads.
function leftWords(left) {
  const who = left.agent || "An agent";
  if (left.kind === "ended") return `${who} was deleted.`;
  if (left.kind === "moved") return `${who} is on ${left.place || "another computer"} now.`;
  if (left.kind === "changed") return `${who} was changed since.`;
  return "One agent was left as it is.";
}

/// Undone: the agents the call put back, and each one left as it is, with why.
function undoneWords(done, left) {
  const back = done.length ? `Put back ${agents(done)}.` : "Nothing was put back.";
  return [back, ...left.map((l) => leftWords(l).replace(/ since\.$/, " since, left as is."))].join(" ");
}

/// The line, in one of two states: the call as made ("changed"), or put back ("undone").
export function agentChangeLine(output, api) {
  const text = h("span");
  const button = h("button.link.notice-action", { type: "button" });
  const line = h("div.notice.tone-muted.agent-change", { role: "status" }, text, " ", button);
  let timer = 0;

  const changed = (names, left) => {
    clearTimeout(timer);
    const kept = names.length && !output.change ? "It cannot be put back from here." : null;
    text.textContent = [names.length ? `Changed ${agents(names)}.` : "Not changed.", kept, ...left.map(leftWords)].filter(Boolean).join(" ");
    button.textContent = "Undo";
    button.hidden = !(output.change && names.length);
    button.onclick = () => ask(false);
  };
  const undone = (result) => {
    text.textContent = undoneWords(result.agents || [], result.left || []);
    button.textContent = "Redo";
    button.hidden = !(result.agents || []).length;
    button.onclick = () => ask(true);
    // Redo stays a few seconds, then the line is plain text.
    timer = setTimeout(() => (button.hidden = true), REDO_MS);
  };
  const ask = async (redo) => {
    button.disabled = true;
    clearTimeout(timer);
    try {
      const result = await api.call("agent_change_undo", { change: output.change, redo });
      if (redo) changed(result.agents || [], result.left || []);
      else undone(result);
    } catch {
      api.toast(redo ? "Could not change the agents again" : "Could not put back the agents");
      if (redo) button.hidden = false;
    } finally {
      button.disabled = false;
    }
  };
  changed(output.agents || [], output.left || []);
  return line;
}

registry.toolRenderers.push({
  // The result of the call in the chat, not its details.
  match: (action) => action === "agents.permissions",
  renderInline(box, detail, api) {
    const output = detail?.invocation?.output;
    if (output) box.append(agentChangeLine(output, api));
  },
});
