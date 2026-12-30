# 0188. A question nobody answers closes

Date: 2026-12-30. Status: accepted. Extends ADR 0036.

## Context

A task's question had no time limit, and waiting does not count as silence. One `ps` command
held an agent for 210 minutes.

## Decision

- A question closes 10 minutes after it was asked, or after the person's last message in the
  chat the work came from, whichever is later. A schedule's run waits until the schedule's next
  time. A tap that starts an install restarts the clock.
- Closing is never a yes. The call does not run, nothing is granted and no default changes.
- The outcome is `ApprovalDecision::Unanswered`, not the person's no. The task keeps what did
  not run (`TaskRecord::missed`). Until the person writes there again, the same call is refused
  without asking, and so are later questions of that task, except a capability and a change
  that was cut short.
- The stored `answered` event says `decision: "deny"` with `unanswered: true`, so an older
  build or client parses it and reads it as not allowed. A person cannot answer `unanswered`.
- Direct chat turns keep no question and never close.

## Other clients

- Web: an answer to a closed question says "This question closed. Nothing ran."
- iPhone: the card leaves with the next event; it shows the runtime's words on a late tap.

## What a run says after

- A run that ends with closed questions says so first, on its result: "Not done: nobody answered
  in time." and each call. Every client and whoever delegated the work read that one text.
- A scheduled run that fails with a closed question is not one of the three failures that pause
  the schedule.
- A drafted message is listed as not sent. It is not cleared: that would run an action nobody
  allowed.
