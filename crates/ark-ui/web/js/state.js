// What a task, agent or schedule row means: ended, working, needs the person. The runtime sends it
// as `view`; a row from an older runtime has none, so it is read from `state` the way it always was.

const ENDED = ["done", "failed", "cancelled"];

export function viewOf(row) {
  if (row?.view) return row.view;
  const state = row?.state;
  return { ended: ENDED.includes(state), working: state === "running", needs_you: state === "asking", ...(state === "failed" ? { tone: "error" } : {}) };
}

/// An agent is busy: it runs, or it waits on its helpers.
export const agentBusy = (agent) => viewOf(agent).working || agent?.state === "waiting";

/// How a schedule row's line is coloured: red when it did not finish, amber when it waits for the person.
export const scheduleTone = (row) => {
  const view = viewOf(row);
  return view.tone === "error" ? "err" : view.needs_you ? "warn" : "";
};

/// One of the item's tasks waits for the person's answer: the runtime keeps the question on the task.
export const asking = (work, task) => (work.tasks || []).some((id) => {
  const t = task(id);
  return t && t.question && !t.question.answer && !viewOf(t).ended;
});

export const running = (work, task) => (work.tasks || []).some((id) => task(id) && viewOf(task(id)).working);

/// The latest task of the item that has not ended, as `[id, task]`.
export const openTask = (work, task) => [...(work.tasks || [])].reverse().map((id) => [id, task(id)]).find(([, t]) => t && !viewOf(t).ended);

/// Waiting for the person: an agent asks a question on it, or it is theirs, and blocked or left
/// for them in To do by an agent.
export const needsYou = (work, task, person) =>
  work.state !== "done" && (asking(work, task) || work.owner === person
    && (!!work.blocked || work.state === "todo" && !!work.by && ![person, "you", "person", "chat"].includes(work.by)));
