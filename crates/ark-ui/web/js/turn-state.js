// Where a turn is, and how it ended: one state, moved only by `turnNext` (ADR 0131 amendment,
// 2026-12-29).

export const turnStart = () => ({ asking: [], ended: null });

/// Whether an ended turn, live or stored, gave its answer.
export const isAnswered = ({ ok, answer, cancelled, error, unfinished }) => !!(ok || answer) && !cancelled && !error && !unfinished;

/// `event`: `ask` and `answered` (a question, by id), `stopped` (cut, and it may go on), `done`
/// with `answered`. `ended` is then "answered" or "unanswered".
export function turnNext(state, event) {
  if (state.ended) return state;
  switch (event.type) {
    case "ask": return { ...state, asking: [...state.asking.filter((id) => id !== event.id), event.id] };
    case "answered": return { ...state, asking: state.asking.filter((id) => id !== event.id) };
    case "stopped": return { ...state, asking: [] };
    case "done": return { ...state, asking: [], ended: event.answered ? "answered" : "unanswered" };
    default: return state;
  }
}

/// `ended`, `waiting` (for the person) or `working`.
export function turnPhase(state) {
  if (state.ended) return "ended";
  return state.asking.length ? "waiting" : "working";
}
