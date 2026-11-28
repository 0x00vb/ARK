# 0135. The person is told once when a request ends

Status: Accepted. Date: 2026-11-28. Builds on 0047 (notifications), 0118, 0126.

## Context

The owner (2026-11-28): agents "letting me know once finished (notification on my phone)". A
person's request that went to colleagues ends in a continuation (0126). A continuation has no
`report_to`, so the attention list, which the desktop and Web Push notices read, never listed
it. `ark-bench` `teamwork`: 0 notices, simulated and live Haiku (3 of 3).

## Decision

| Part | Decision |
|---|---|
| Item | One finished item for the task that ends the request (`TaskRecord::ends_request`): the last continuation of the person's turn once it started no more colleagues; or the turn itself when it waited for work it delegated and started none |
| Words | Title: the person's request. Line: the answer, scrubbed, clipped (the reply rule of 0118). The notice body is that line cut at 140 characters, on the lock screen as 0118's replies already are |
| Chat | The turn's chat (its thread, else the agent's default chat), so opening the chat clears it (`seen_chat`) |
| Not listed | Colleagues' own results (they report to the agent, not the person); a turn with no colleagues; a request whose last answer started more work |
| Path | No new path: `TaskFinished` already calls `notify_soon`, which reads this list |

## Consequences

- The attention list also reads open tasks an agent started and open continuations (not
  every open task), to know whether work is still going.
- A turn that a continuation carries on is never the end. A continuation comes only from
  colleagues started with `agents.start`, which already keep their turn from ending; this rule
  guards that order. A turn that delegated and waited makes no continuation: one item
  (`request_end.rs`).
- A request with no colleagues sends no notice; a failed one still does (`Failed`, as before).

## Check

`crates/ark-orchestrate/tests/teamwork.rs`
`a_request_that_went_to_colleagues_ends_once_on_its_last_answer`;
`crates/ark-interact/tests/request_end.rs`: one item for a started batch, one for a turn that
delegated and waited, the same item id after a restart with no window (marked notified once).
`ark-bench` `teamwork`,
score `notices` (counts the real `attention::list`).
