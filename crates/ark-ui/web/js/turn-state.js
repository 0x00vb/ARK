// Where a turn is, and how it ended: one state, moved only by `turnNext` (ADR 0131 amendment,
// 2026-12-29).

export const turnStart = () => ({ running: [], asking: [], writing: false, ended: null });

/// Whether an ended turn, live or stored, gave its answer.
export const isAnswered = ({ ok, answer, cancelled, error, unfinished }) => !!(ok || answer) && !cancelled && !error && !unfinished;

/// `event`: `step` and `end` (a call), `write` (the answer streams), `ask` and `answered` (a
/// question, by id), `stopped` (cut, and it may go on), `done` with `answered`. `ended` is
/// then "answered" or "unanswered".
export function turnNext(state, event) {
  if (state.ended) return state;
  switch (event.type) {
    case "step": return { ...state, writing: false, running: [...state.running, event.call] };
    case "end": return { ...state, running: state.running.filter((call) => call !== event.call) };
    case "write": return { ...state, writing: true };
    case "ask": return { ...state, asking: [...state.asking.filter((id) => id !== event.id), event.id] };
    case "answered": return { ...state, asking: state.asking.filter((id) => id !== event.id) };
    case "stopped": return { ...state, writing: false, running: [], asking: [] };
    case "done": return { ...state, running: [], asking: [], ended: event.answered ? "answered" : "unanswered" };
    default: return state;
  }
}

/// `ended`, `waiting` (for the person), `step`, `writing` or `thinking`.
export function turnPhase(state) {
  if (state.ended) return "ended";
  if (state.asking.length) return "waiting";
  if (state.running.length) return "step";
  return state.writing ? "writing" : "thinking";
}
