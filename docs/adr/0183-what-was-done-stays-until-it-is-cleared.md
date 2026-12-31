# 0183. What was done stays until it is cleared, with what it left

Status: Accepted
Date: 2026-12-29
Amends: 0043 (the mark of an item)

## Context

The attention list (ADR 0043) held one mark for an item: cleared. Opening a result, or its chat, wrote
that mark. So the person lost the only list of what their agents did by reading it. A row also said
only the title of the request, though the task keeps the answer, its files and its time.

## Decision

| Question | Decision |
|---|---|
| Read and cleared | The mark gains `seen: true`. A mark without it is a cleared item, as every mark written before. Opening an item or its chat writes `seen`; only Clear writes a clear, and `attention_restore` turns it back into `seen` |
| Two lists over the same records | `attention` is what waits: questions, failures and results nobody read. `attention` with `done: true` adds what was read and the ends of the person's own turns and schedules, for 7 days. Counts, notifications, `/waiting` and the phone read the first |
| The person's own turns | Listed as read, never as new: they asked in that chat, and its answer is there. Now counts only what was reported to them |
| What work left | `Item.done`: the start of the answer (500 characters, secrets hidden), the files it wrote inside its folder, the agent's chat, the time it ran, and whether it was read. Computed from the task each time. Nothing of it is stored |
| Linked computers | A link reads its computer with `done: true`. `Links::items()` gives only what waits, without `done`; `Links::done()` gives all. A computer that joined this one never gets `done` |

## Consequences

- An older runtime ignores `done: true` and sends what waits, without `done`. Its rows show its one line and offer no Undo.
- An older ARK that opens this store reads `seen` as cleared: those rows are gone from its list. The work is not.
- At most 200 finished turns travel with a list. No model writes a summary: the first sentences are the agent's own.

## Amendment, 2026-12-30: no tasks by date in Now

Now listed the tasks due today or late, which Tasks also lists. It no longer does. Now holds what
needs the person (a question, a task that waits, a failure), what is being done and what was done.
A day with only due tasks reads "Nothing needs you", and the Tasks row carries no count.
