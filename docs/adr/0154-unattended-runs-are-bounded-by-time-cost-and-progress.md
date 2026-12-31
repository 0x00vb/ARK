# 0154. Unattended runs are bounded by time, cost and progress

Status: Accepted. Date: 2026-12-17. Amends the Steps row of 0125 (`UNATTENDED_STEPS` was 16). Builds on 0053 (`done_before`) and 0120 (schedules from a chat). Plan: workspace `board/evidence/alfred-migration-20261217/spec-cambios-ark.md`, section 4.

## Context

A scheduled run or an automation step stopped at 16 steps (`UNATTENDED_STEPS`), in practice for every schedule made from a chat: `agents.schedule` gave the task no budget. Work that needs 40 useful steps (for example 14 pieces of content) never finished, and the next run started from scratch. A step count is a poor unit: what matters is time, cost, real progress and loops.

## Decision

| Part | Rule |
|---|---|
| Defaults | `Budget::unattended()`: `max_steps` 200 (a ceiling, `UNATTENDED_STEPS`), `timeout_secs` 90 minutes, `max_tokens` 4,000,000, `max_model_calls` 250 |
| Precedence | `Budget::resolve(task, agent)`: the task's budget, else the agent's (`AgentSpec.budget`, already merged into the task record at admission), else the defaults, field by field. Used by the orchestrator for tasks with a `schedule` or a `run`, and by an automation step run in line (`runs.rs`), which has no task and takes the defaults. The resolved budget is written on the task record, so the token and call limits and the time limit are enforced as for any task |
| `agents.schedule` | An optional `budget {max_minutes, max_tokens}`, stored on the task spec of the schedule and cut to the defaults' ceilings (90 minutes, 4,000,000 tokens). A cut is said in the result (`budget_note`) |
| Loops | `Harness::ending_loops(true)`: the same call (name and canonical input) three times within ten steps, or the same error text three times, ends the run and forces the answer (`HarnessEvent::Looping { reason }`). A change that worked, or a wait, starts the count over. On for unattended runs only: in a chat the stall guard stays the stop, because `retrying_a_failing_call_forever_is_stopped` pins that behavior |
| Waits | `ActionDescriptor::waits()`: a step whose calls all wait is not idle for the stall guard, and a wait is not part of a loop. The flag is generic. An action that waits sets it |
| Daily cap | `max_tokens_per_day`, default 20,000,000 (`OrchestratorBuilder::unattended_tokens_per_day`), per agent and local day, summed from the model calls of its scheduled and automation runs (`AgentRecord.unattended_tokens`). At the cap the agent's next such run fails with "Daily token limit reached: ..." without calling the model. The schedule does not count it as a failure |
| Continuation | A scheduled run that ends on a limit (time, tokens, model calls: `budget exceeded`) or on `ran_out` (step ceiling or stall), and made at least one successful call, queues one run that continues it: the same objective, the earlier run's final answer in its context, and its changes as `done_before`, so none is made again (0053). At most 3 per slot (`MAX_CONTINUATIONS`), then the schedule says why in `ScheduleRecord.partial` and in its chat. A run that went in circles is not continued. A partial run is not a failure of the schedule unless no continuation follows it because of the limit of 3 or a refused admission (a pause or stop by the person is not counted; ADR 0159) |
| Fields | `ScheduleRecord`: `continuations`, `continue_next`, `partial`. `TaskRecord`: `ran_out`, `looped`, `previous_run`. `TaskSpec.previous_run`. `AgentRecord`: `unattended_day`, `unattended_tokens`. All `#[serde(default)]`: old records load |

Review amendment (2026-12-18):

| Rule | Detail |
|---|---|
| Ceilings always hold | `Budget::resolve` clamps steps (200), model calls (250), tokens and time for unattended runs, whatever the task or the agent spec asks |
| The day cap is checked per call | the agent's day count is stored on every unattended model call; a run that crosses the cap stops there with "Daily token limit reached", is not continued and is not a schedule failure |
| Waits are bounded | more than six wait-only steps in a row count toward the stall guard again |

## Cost

The worst case of one unattended run moves from 768,000 tokens (16 steps x 48,000) to the 4,000,000 token limit, and a slot with 3 continuations to 16,000,000. The daily cap is 20,000,000 per agent. The 250 model call limit and the 90 minute limit end a run before the step ceiling when steps are slow.

## Not decided here

| Topic | State |
|---|---|
| A wait for an approval | The timer counts it, as before (it runs while the task runs) |
| A checkpoint after each external effect | Not built: `done_before` already carries the effects |
| The Computer or browser wait action | Another change adds it with `waits()` |
| Per-schedule budget after creation | `agents.schedule` sets it when the schedule is made. Since 0159 the window call `folder_schedule` set and `/schedules set` (`ScheduleSet.budget {max_minutes, max_tokens}`, `ScheduleChange.budget`) set and change it, cut to the same ceilings; a field left out keeps the schedule's, `0` clears it. It is the task's budget, so each run gets it through `Budget::resolve`. The window offers the time only (one row); tokens and `expect` are RPC and CLI only. Hubs and joined computers are refused the call |

## Consequences

- `UNATTENDED_STEPS` stays public and is now 200.
- Continuations start at once, not after a pause. A schedule's next slot is skipped while one is open (`skipped`), as with any open run.
- The daily total is kept on the agent record and restarts each local day. A crash can lose the last unsaved tokens of a run.

## Note 2026-12-27

Automation steps no longer exist (ADR 0169), so the bounds, the daily cap and the continuations apply to scheduled runs only. Where this decision says "automation step" or `runs.rs`, read nothing: that code is gone.

## Amendment 2026-12-28

The time limit counts only silence: a run that works is not ended by the clock (ADR 0172).

## Amendment 2026-12-30: a token limit counts new tokens

The limits of a run and of a day count prompt tokens that did not come from the provider's cache, and completion tokens. A review of 82 steps was ended at 4,007,240 tokens, 3,155,480 of them cached. Model calls, steps, silence and repetition bound a run whose prompt is cached.

## Amendment, 2026-12-31: no small fixed number

`max_steps` is no longer 200: see the amendment of 2026-12-31 in 0125.
