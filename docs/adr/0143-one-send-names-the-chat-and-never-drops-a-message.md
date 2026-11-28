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
| Running turn | The message waits in the chat's queue (record `chat_queue`, one per chat, in the store) and starts the next turn when the running one ends, one message a turn, in order. Answer `{queued: true}`; the phone's receipt is `completed`, "Queued", and a retry does not queue it again. A restart starts what waited |
| Pictures | Refused while a turn runs ("send the pictures when it is done"): they are read when the turn starts |
| Steering | Unchanged: `steer` puts text into the running turn; the page's own queue and its steer key still work |

## Rejected

| Option | Why not |
|---|---|
| Steer the running turn with a message sent | Text the turn did not read is handed back to the page (`undelivered`); a phone has no page to send it again, and the page would send it twice |
| Keep the queue in memory | A restart would lose a message the phone was told was kept |
| Drop `chat_send` now | Desktop and older pages call it; removed after one minor |

## Check

`ark-ui/tests/host.rs` `a_message_sent_while_a_turn_runs_is_the_next_turn` (`send` and
`chat_send` both refused before). `ark-ui/tests/serve.rs` phone `chat.send` during a running
turn: receipt `completed` "Queued", the message runs once as the next turn, a retry and a
restart do not repeat it (it asserted `accepted` before).
