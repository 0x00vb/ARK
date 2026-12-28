// The line an agent's change of the person's other agents leaves in the chat, with Undo
// (ADR 0175). It reads what the call gave the model (`agents.permissions`, `agents.move`): the kept
// change, the agents it changed and the ones it left as they were; then where the kept change
// stands now, so a line drawn again after Undo says what was put back.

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
  if (left.kind === "no_answer") return `${left.place} did not answer, ${who} not changed.`;
  if (left.kind === "clock") return `${left.place}'s clock is off, ${who} not changed. Set the time on both computers.`;
  if (left.kind === "not_changed") return `${who} not changed on ${left.place}.`;
  if (left.kind === "unknown") return `${left.place} did not answer, ${who} may not have changed.`;
  return "One agent was left as it is.";
}

/// The agents of other computers that went to Ask first, by chat title, one sentence a computer,
/// and the chats that stayed as they were. There is no Undo for them: putting them back would be
/// a raise, which that computer asks itself.
function farWords(far) {
  const places = [...new Set(far.map((f) => f.place))];
  const named = (f, titles) => (titles.length ? `${f.agent} (${titles.join(", ")})` : f.agent);
  return places.flatMap((place) => {
    const here = far.filter((f) => f.place === place);
    const kept = here.filter((f) => (f.not_changed || []).length);
    return [
      `Set ${agents(here.map((f) => f.agent))} to Ask first on ${place}: ${here.map((f) => named(f, f.chats || [])).join(", ")}.`,
      ...(kept.length ? [`Not changed on ${place}: ${kept.map((f) => named(f, f.not_changed)).join(", ")}.`] : []),
    ];
  });
}

/// Undone: the agents the call put back, and each one left as it is, with why.
function undoneWords(done, left) {
  return [
    done.length ? `Put back ${agents(done)}.` : "Nothing was put back.",
    left.map((l) => leftWords(l).replace(/ since\.$/, " since, left as is.")).join(" "),
  ];
}

/// The line, in one of two states: the call as made ("changed"), or put back ("undone").
export function agentChangeLine(output, api) {
  // What this computer changed, then Undo, then what happened on other computers: Undo reads as
  // covering the first part only.
  const text = h("span");
  const rest = h("span");
  const button = h("button.link.notice-action", { type: "button" });
  const line = h("div.notice.tone-muted.agent-change", { role: "status" }, text, " ", button, " ", rest);
  let timer = 0;

  const changed = (names, left) => {
    clearTimeout(timer);
    const kept = names.length && !output.change ? "It cannot be put back from here." : null;
    const far = output.far || [];
    text.textContent = [names.length ? `Changed ${agents(names)}.` : far.length ? null : "Not changed.", kept].filter(Boolean).join(" ");
    rest.textContent = [...farWords(far), ...left.map(leftWords)].join(" ");
    button.textContent = "Undo";
    button.hidden = !(output.change && names.length);
    button.onclick = () => ask(false);
  };
  const undone = (result) => {
    [text.textContent, rest.textContent] = undoneWords(result.agents || [], result.left || []);
    button.textContent = "Redo";
    button.hidden = !(result.agents || []).length;
    button.onclick = () => ask(true);
    // Redo stays a few seconds, then the line is plain text.
    timer = setTimeout(() => (button.hidden = true), REDO_MS);
  };
  let pressed = false;
  const ask = async (redo) => {
    pressed = true;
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
  // The call's output says what it did then; the kept change says where it stands now (put back
  // since, in this window or another, before a reload).
  if (output.change && api.call) {
    api.call("agent_change_state", { change: output.change }).then((now) => {
      if (pressed || (now.changed || []).length || !(now.back || []).length) return;
      text.textContent = `Put back ${agents(now.back)}.`;
      rest.textContent = "";
      button.hidden = true;
    }, (error) => console.error("ark: could not read where an agent change stands", error));
  }
  return line;
}

registry.toolRenderers.push({
  // The result of the call in the chat, not its details.
  match: (action) => action === "agents.permissions" || action === "agents.move",
  renderInline(box, detail, api) {
    const output = detail?.invocation?.output;
    if (output) box.append(agentChangeLine(output, api));
  },
});
