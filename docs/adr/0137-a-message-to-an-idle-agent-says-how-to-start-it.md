# 0137. A message to an idle agent says how to start it

Status: Accepted. Date: 2026-11-28. Amends 0130 (`agents.message` on the person's turn).

## Context

Live Haiku, `ark-bench` `teamwork`: in 3 of 3 runs the agent's first call gave the work to
idle colleagues with `agents.message`. The result said "kept for its next task". In 1 of 3 the
agent stopped there and answered that it had nothing; nothing ran.

## Decision

On the person's own chat turn, a message to an agent with no open task is kept as before, and
its result says: "kept unread: x is not working now and reads it only when given work; for it
to do this now, call agents.start (it reads this message there)". Other turns and messages to
a working agent are unchanged.

## Rejected

| Option | Why not |
|---|---|
| Refuse the message | A note, then a start, is a valid way to pass context (`exchanges.rs`) |
| Turn the message into a started task | The model would not know work started; a plain note would cost a turn |

## Check

`crates/ark-orchestrate/tests/teamwork.rs`
`a_message_to_an_idle_agent_on_the_persons_turn_says_how_to_start_it`. Live `teamwork`.
