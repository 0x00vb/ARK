// Where a click on work leads, decided in one place. The destinations are closed: an agent's
// chat, a plain chat, or the work's own details. Nothing here starts a chat.

import { viewOf } from "./state.js";

const PERSON = "user";

/// The run of a piece of work that speaks for it: the one that goes on, else its last.
export function latestRun(work, task) {
  const runs = [...(work.tasks || [])].reverse().map(task).filter(Boolean);
  return runs.find((run) => !viewOf(run).ended) || runs[0] || null;
}

/// `{to: "agent", agent, conversation?, fallback?}`, `{to: "session", session}` or
/// `{to: "details"}`. An agent's run is in one of the agent's chats: its `thread`, or the
/// default one (no `conversation`). `work.conversation` is the work's own record, which opens
/// as a plain chat where no app draws agents' chats.
export function destination(work, run = null) {
  const agent = run?.owner || (work.owner && work.owner !== PERSON ? work.owner : "");
  if (agent && (run || work.conversation)) {
    return { to: "agent", agent, ...(run?.thread ? { conversation: run.thread } : {}), ...(work.conversation ? { fallback: work.conversation } : {}) };
  }
  if (work.conversation) return { to: "session", session: work.conversation };
  return { to: "details" };
}

/// Goes to `to`, a chat. `at`: `{ project, session? }`, where the work is. False when `to` is
/// the work's details: the view that has the work shows them.
export function goToChat(ark, to, at = {}) {
  if (to.to === "details") return false;
  if (to.to === "session") void ark.openSession(to.session);
  else {
    const { agent, conversation, fallback } = to;
    void ark.openAgentChat(agent, { ...at, ...(conversation ? { conversation } : {}), ...(fallback ? { fallback } : {}) });
  }
  return true;
}

/// Opens a listed agent's chat for a piece of its work: Now, Tasks and the search all come here.
/// `conversation` is the chat its run is in; none or its own `session`: the default one.
export function openWork(ark, agent, { conversation, fallback } = {}) {
  return ark.openAgentChat(agent.name, {
    project: agent.project,
    ...(conversation && conversation !== agent.session ? { conversation } : {}),
    ...(fallback ? { fallback } : {}),
    ...(agent.place ? { session: agent.session } : {}),
  });
}

/// The chat of a listed agent that works (or, with `asking`, waits for the person): none for
/// its default chat.
export function liveChat(agent, asking = false) {
  const chat = (agent.live || []).find((c) => !!(c.asking || c.mark === "asking") === asking);
  return chat && !chat.default ? chat.id : undefined;
}
