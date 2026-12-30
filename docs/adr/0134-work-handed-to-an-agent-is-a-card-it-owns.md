# 0134. Work handed to an agent is a card it owns

Status: Accepted. Date: 2026-11-28. Amends 0083 (a board per goal opens beside the chat).

## Context

The owner (2026-11-28): agents "coordinating through the tasks on the board". Work an agent
handed on (`agents.start`, `agents.delegate`, `work.later`) made a board card only when the
model passed an `item`. `ark-bench` `teamwork`: 0 of 2 parts carded, simulated and live Haiku
(3 of 3 runs).

## Decision

| Part | Decision |
|---|---|
| When | A task created from `agents.start`, `agents.delegate` (origin an agent) or `work.later`, with no `item` |
| Board | The board whose goal is the first line of the request the work serves (its conversation root), cut near 60 characters. The same goal is the same board (0083). It keeps no chat, so no pane opens beside a chat (the page is another lane's decision) |
| Card | Title: the first line of the brief, scrubbed. Owner: the agent doing it. State: to do, then doing when its run starts (amended 2026-12-30). The task is linked (`TaskRecord.item`), so 0023's rules move it: done when the task is done, blocked when it fails. A stopped hand-off's card goes to done (nothing will pick it up again); a planned item still goes back to todo |
| Approvals | The card does not change the task's origin, so work through a group asks as 0117 and 0128 say (`groups.rs` asserts the card on such a hand-off). Changed 2026-12-28 (ADR 0140 amendment, ADR 0175): a hand-off from a chat in Ask first or Plan asks even of an agent that acts alone; from an Auto chat it does not |
| Brief | A card made here (`WorkItem.handed`) with no note and no earlier steps is not repeated in the worker's brief |
| Unchanged | A hand-off that names an `item` links it as before. Scheduled, automation and person turns make no card |

## Rejected

| Option | Why not |
|---|---|
| Ask the model to `board.add` first | One more call per hand-off; Haiku never did it unprompted |
| A card for the person's own turn | The chat already shows it; the board is who does which part |

## Consequences

- Apps that delegate a lot get one board per request goal. Two requests that start with the
  same first line share a board.
- `TaskRecord.item` is set on handed-on work.
- `WorkItem.handed` (serde default, left out when false) marks a card made here.
- Simulated suite: the 23 earlier workloads have the same calls and tokens (`team` was +297 tokens before the brief rule, 0 after).

## Check

`crates/ark-orchestrate/tests/teamwork.rs`
`work_handed_to_colleagues_is_on_the_board_owned_by_each_and_done_with_it` (fails without the
change). `ark-bench` `teamwork`, score `board`.

## Amendment (2026-12-30)

Cards had titles cut near 60 characters with "…". `board::titled` is now the one way words
become a title and a description, for every way an item or a goal is made.

| Part | Decision |
|---|---|
| Title | At most 80 characters, whole words, never "…". Longer words give their first line, sentence or whole words |
| Description | `WorkItem.note`, up to 8,000 characters: all the words when the title does not hold them |
| Hand-off | `agents.start`, `agents.delegate` and `work.later` take an optional `title`. With it the brief is the description |
| Brief | A card made here whose description is the brief is not repeated in the worker's brief. A worker's brief carries the whole description, less what its objective already says |
| Over the limit | A written description over 8,000 characters is refused (`OrchError::DescriptionTooLong`). One made from a brief ends at its last whole line that fits |
| Old records | Not migrated. A hand-off card's cut title is made again from its task's brief when read; saving another field does not store it |

## Amendment (2026-12-30, work from outside and comments)

The owner saw many agents working and no ticket in progress: 20 open tasks sent by a program
had none, and no words about the work were kept anywhere a person looks.

| Part | Decision |
|---|---|
| Outside work | `send_task` makes a card through the same function as a hand-off, on the project's first board ("Board"), by the program. Title: its optional `title`, else from the work, without "From <program>:". Work that names an item, and scheduled runs, keep what they had |
| Waiting | A card is made To do. It moves to In progress, with "started it", when its run really starts (`WorkItem::run_started`, the table's `Start`). A hand-off to another computer has started already. A task linked to an item that exists still moves it at once, as before. A restart or a requeue of a started run moves nothing. Items saved as doing with a waiting run read so until it starts |
| Ends before it starts | A cancelled card is Done (the table: `Cancel { done: true }` from To do). A failed run that never started shows as stopped, as before |
| Starting again | `give` on an item whose run of that agent still waits returns that run |
| Comments | `WorkStep.kind`: `activity` (left out) or `comment`. The last 50 comments are kept beside the last 30 steps of activity |
| Writing one | `WorkChange.comment`, made only by `WorkItem::comment`: secrets scrubbed, at most 500 characters of whole words. `board.update` takes `comment`, and `item` may be left out for the run's own. A comment alone claims no item and moves nothing. From a program's run it marks the item as that program's, as a title or note does (ADR 0163) |
| Brief | A run with an item is asked in one line to comment, and has `board.update` loaded. An agent program has none of ARK's tools, so it is not asked |

