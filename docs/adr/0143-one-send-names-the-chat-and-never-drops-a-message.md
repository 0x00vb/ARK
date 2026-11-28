# 0143. One send names the chat and never drops a message

Status: Accepted. Date: 2026-11-28.

## Context

One chat turn had three wire paths with copied logic: the window's `send` (the window's chat),
`chat_send` (a chat by `session`) and the phone's `chat.send` mutation. The execution-mode check
was copied word for word. A message sent while a turn ran was refused by `send` and
`chat_send` ("the agent is already working"), and the phone's path answered "accepted" and kept
nothing; only a client that retried later got it in (architecture audit, top finding 2, step 3).

## Decision

| Part | Rule |
|---|---|
| One operation | `Host::send_message(chat, Message)` (`ark-ui/src/host/send.rs`). `send` and `chat_send` are one method: `session` names the chat; without it `send` means the window's chat. `chat_send` is the same method with `session` required, kept as an alias until clients move. The phone's `chat.send` calls the same function |
| Idle chat | The model given is applied, the mode the client showed is checked, pictures are read, the turn starts. Answer `{started: true}` |
| Running turn | The message waits in the chat's queue (record `chat_queue`, one per chat, in the store) and starts a later turn, one message a turn, in order, with the model and mode it was sent with. A message to a chat that already has messages waiting waits behind them. Answer `{queued: true}`. A restart starts what waited |
| One step | The queue is read and written only under the host's `switching` lock, the lock under which a turn clears its running mark. So a sender sees a running turn and queues, or sees none and starts, with nothing in between; the turn's end takes the oldest message and starts it |
| Leaving the queue | A message leaves the queue once its turn started (a crash in between runs it again rather than lose it). One that cannot start (its mode changed, its chat refuses it) is kept in the chat as a failed turn with the reason, and the next one starts. One whose chat is gone is dropped with a log line: there is nowhere to show it |
| Phone | The message is queued with the phone's request id, then its receipt is marked queued: a retry or a restart queues it once while it waits. A crash in the instant between a message's start and its leaving the queue runs it again after the restart: a message may run twice in that window, never zero times. The receipt reads `accepted` "Queued" while the message waits and `completed` "Sent" once it started its turn |
| Stop | Stop ends the running turn; messages that waited still run after it, as the page's own queue does |
| Following live | A client that shows its own turn as it runs (the terminal's remote client) sends `queue: false` and is refused while the chat is busy, as before; it does not wait on a turn that is not its own |
| Pictures | Refused while a turn runs ("send the pictures when it is done"): they are read when the turn starts |
| Steering | Unchanged: `steer` puts text into the running turn |
| The page's queue | The page keeps its own queue of messages typed while a turn runs and sends them when it ends; it lives in the window and is not durable. What reaches the runtime while a turn runs is the runtime's queue |
| Scope | Only `send` takes `session` as one operation now. `steer`, `cancel`, `approve`, `model`, `execution_mode` and `rename` keep their `chat_*` twins (audit step 3 names them; later work) |

## Rejected

| Option | Why not |
|---|---|
| Steer the running turn with a message sent | Text the turn did not read is handed back to the page (`undelivered`); a phone has no page to send it again, and the page would send it twice |
| Keep the queue in memory | A restart would lose a message the phone was told was kept |
| Drop `chat_send` now | Desktop and older pages call it; removed after one minor |

## Check

`ark-ui/tests/host.rs` `a_message_sent_while_a_turn_runs_is_the_next_turn` (`send` and
`chat_send` both refused before). `ark-ui/tests/serve.rs` phone `chat.send` during a running
turn: receipt `accepted` "Queued", the message runs once as the next turn, then `completed`; a
retry and a restart do not repeat it (it was dropped before). `ark-ui/tests/host.rs`
`overlapping_stops_and_new_turn_wait_for_a_held_commit`: a message sent while a turn stops runs
after its commit.
