# 0131. A finished turn shows its answer, not its steps

Status: Accepted. Date: 2026-11-28. Amends 0076 (an app's conversation keeps its work block open while work goes on).

## Context

The owner on 2026-11-27: lines like "Writing videos/censu-sales-demo/package.json and 1 more
step" clutter the chat; remove them. Every finished turn had one, folded over its tool rows,
and a running turn showed every row as it came.

## Decision

| State | What the chat shows |
|---|---|
| Running | The steps stay folded. The working line names the step that runs ("Writing notes.md"), then "Writing" while the answer streams |
| A step failed, was denied or was refused | At once, while the turn runs: one line naming the first such step. It opens the block's steps. After a turn that answered, only a denied or refused step keeps the line: a failure it got past is one of the steps (amended 2026-12-29) |
| Finished, nothing went wrong | No line. The block is hidden |
| A step an app shows for review (a `toolRenderer` with `render`) | Its line, and the block stays open: the review is there to act on (amended 2026-11-28, v0.56.1, after Desktop's design proposal could not be opened) |
| A picture the Computer took | Under the folded steps, outside the block, so it stays in sight |
| Stopped | The "Stopped." notice, as before; a step the stop cut short gets no line |
| Cut (the app restarted) and went on to an answer | Nothing outside. The stop is one of the steps, where it happened (2026-12-29) |
| Cut or stopped, no answer | Its notice, and the failed step's line (2026-12-29) |

A step's call details still open from the line of a step that went wrong. The rows stay in the
page, so an app that reopens a row (`carry`) still can.

## Alternatives

| Option | Why not |
|---|---|
| Keep the summary with shorter words | The owner asked for no line; the answer already says what was done |
| Hide the block during the turn too, with no live label | The person could not tell what runs for minutes (gulf of evaluation) |
| Show a line for a cut step | "Stopped." already says the turn ended early |

## Consequences

- Inspecting a successful call from the chat is gone. The trace keeps every call.
- `page.mjs` scenarios and `work-lines.test.mjs` hold the rule.

## Amendment 2026-12-15: how long it worked

The owner approved one quiet line on a finished turn that took steps, "Worked for 1m 12s" with a
chevron (Grok, the UI reference, says "Thought for"). It is the only way into steps that went
right, which this ADR had left with none. A click opens every block of the turn and again closes
them. A turn with no step has no line; a turn without a time says "Steps". A failed step keeps
its own line. The time is `elapsed_ms` of `turn_finished` and of a stored turn; an app's
`chatView` turn may pass it (ARK Desktop passes its task's time).

## Amendment 2026-12-29: a running turn shows its progress

The owner watched one line, a finished step named with the whole turn's time, for two minutes
while the agent made 14 calls. It replaces the "Running" row of the table above. A finished turn
is unchanged.

| While it runs | What the chat shows |
|---|---|
| Steps | The last 4, newest last, each settled as it ends. From 6 steps on, the older ones fold into one line ("2 earlier steps"). A step that failed or waits for a review stays |
| The current step | Its own row shimmers. Its own time from 3 s on; none when its start is not known |
| Between steps | "Thinking" and the turn's time, never the last step's words |
| The answer streams | "Writing" and the turn's time |
| A question waits | The card only |
| What the agent says between calls | Stays as text |

The turn has one state, moved by `turnNext` and read by `turnPhase` (`web/js/turn-state.js`):
`thinking`, `step`, `writing`, `waiting`, `ended`. A step's start travels as `at` on the event,
or on the activity of an app's turn (`ark.chatView`). A process start reads "Running git show"
(`ark-interact` labels); the command as written stays in the call's details and its approval.

## Amendment 2026-12-30: the messages are the story, the steps the detail

The owner saw "81 earlier steps" and no word from the agent. The agent is now told to say, in
the reply that makes its calls, what it understood and how it will go about it, and later one
line when something changes. It replaces the single fold of the whole turn above.

| Question | Decision |
|---|---|
| While it runs | Steps before a message fold into one line under the message that started them ("3 steps"). The latest message keeps its last 4 steps in sight ("2 earlier steps") |
| Finished | The messages stay in sight, above the answer. The steps go behind "Worked for" |
| Why not hide the messages too | A model may write its answer beside its last call; hiding messages would hide it. They are short (median 90 to 125 characters in 74 recent turns) |

A reworded `purpose` makes a repeated command look new to the loop guard, as it already does
for `code.run`.

## Amendment 2026-12-31: a running turn hides its steps too

The owner still saw "33 earlier steps", "Running a command", "Waiting for a command" and asked
for Grok's way: the agent's messages say what it does. Agents now talk while they work, so this
replaces what the two amendments above show of the steps of a running turn.

| While it runs | What the chat shows |
|---|---|
| What the agent says | Its messages, as they come |
| The work | One line at the end, "Working" and the turn's time. A click opens every step, and again closes them, as "Worked for" does after |
| A step runs for 3 s or more | The same line says what the agent said it is for, else what it waits for ("Waiting for the tests"), and the step's own time. The words are `Labels::working`, over the `Labels::waiting` that Now and the sidebar show, and travel in the step (`Activity::working`) |
| The work waits for something else (a usage limit, another agent, a turn to start) | The same line says for what, before any step's words: nothing goes on |
| A step failed | Nothing: the agent goes on, and it is one of the steps. A denied or refused one keeps its line |
| A step to review, a picture the Computer took, a question | As before |
| The turn ends | "Working" becomes "Worked for" in the same place, under the answer and above its files: no text moves. Before, it stood above the first steps |

The turn's state is `working`, `waiting` or `ended`. The folds per message are gone.
