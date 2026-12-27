# 0167. State changes go through one transition

Status: Accepted. Date: 2026-12-27. Records the pattern of the S1 cleanup (commits 1fa1cc5, a43218e, 2e4b6cc, e70e50d).

## Context

A state was a bool, a status string or a few fields, written from many places. Each writer kept its own idea of what could follow what, so a combination nobody meant to write could be stored, and no test said which changes were allowed.

## Decision

Every state that changes over time has one enum of states, one enum of events, one pure function, and one writer.

| Part | Rule |
|---|---|
| `enum State` | Every state there is. Stored fields it replaces stay as they were; the state is read from them |
| `enum Event` | Every reason the state changes. An event carries what the change needs (a next time, an error) |
| `transition(from, event)` | Pure. Returns the new state or a refusal. Holds the table of allowed rows and the invariants. No I/O, no lock, no clock |
| `apply` | The only writer of the fields. Calls `transition`, then writes. A refusal leaves the state as it was |
| Fields | Private. Read through getters or one `outcome()` that returns the state |
| Refusal | Logged with `tracing::error` and a `debug_assert`, after every lock is dropped, so the assert cannot poison it |
| Stored JSON | Unchanged. A test freezes one literal per state, taken from `serde_json::to_string` at the parent commit |
| Hygiene | `scripts/hygiene.sh` fails when the fields are written outside the writer. The checks match guard names: they are a heuristic, not a proof |

## Where it is used

| State | State enum | Event enum | Writer |
|---|---|---|---|
| A task | `TaskState` | `TaskEvent` | `TaskRecord::apply` (record.rs) |
| A schedule | `Lifecycle` | `ScheduleEvent` | `ScheduleRecord::apply` (schedule.rs) |
| A stored turn | `TurnOutcome` | `OutcomeEvent` | `Turn::apply` (session.rs) |
| A chat's live turn | `TurnState` | `TurnEvent` | `end` (ark-ui host/turn.rs) |
| A work item | `WorkState` | the column asked for | `WorkItem::move_to` (board.rs) |

## Rules for a new state

| Rule | Detail |
|---|---|
| Behavior is kept | A combination ever written reads as it did. A reading that differs is an open question in the commit body, not a silent change |
| Tests | A table of rows from each state, one test per refusal, and the frozen JSON |
| Readers | Decide by the state, not by the raw fields |
| Live state | An atomic cell moved with `fetch_update`, so it moves even while a lock is poisoned |

## Rejected

| Option | Why not |
|---|---|
| A state machine crate | A table of a dozen rows needs no dependency |
| A trait for all states | The events differ; a shared trait would carry no rule |
| Changing the stored JSON to carry the state | Older apps and other computers read it |

## Consequences

A new write path is a new event and a new row, reviewed in one place. A refused change is in the log with the state and the event.
