# ADR 0172: A run ends for silence, not by the clock

Status: accepted (2026-12-28). Amends ADR 0154 (the time row) and ADR 0159 (the time limit row of a schedule).

## Context

`Budget::timeout_secs` ended a run at a fixed time, also while it worked. The owner saw many runs
end with "budget exceeded: time: 3600s". Of the harnesses read for this (Claude Code, Codex,
OpenHands, SWE-agent, LangGraph, OpenAI Agents SDK, Temporal), none of the interactive ones
documents ending a working run by its total time. They end a silent one, and bound a busy one by
steps, cost and repetition.

## Decision

| Point | Decision |
|---|---|
| Meaning | `timeout_secs` is the longest a run may do nothing: no text, no model call, no action. Every event of the run starts the count over |
| Delegated work | An event of a task counts for the tasks that wait for it |
| The person | Time spent waiting for the person's answer, by the run or by a task it delegated, does not count. Such a run has no end of its own: it uses no model, shows as waiting, and ends with an answer or Stop |
| Default | An unattended run: 90 minutes of silence, also the most. A chat has none, as before |
| Never endless | A run that works is still ended by 4,000,000 tokens, 250 model calls, 200 steps, a call repeated three times, five steps without progress, and the agent's daily tokens (ADR 0154). `LONGEST_RUN`, 24 hours, closes what those miss, such as an agent program that reports no tokens |
| Nobody picks a time | The time row in a schedule's form is gone and `agents.schedule` no longer offers `max_minutes`. Kept values, and `ark job start --minutes`, have the new meaning |
| Not an error | The owner: "let the agent work, or define when it repeats too much, and an early exit, but never an error". A run that a limit or a repeated step ended reads "Stopped early", muted, with one line why: "Nothing new was happening, so it stopped here.", "It kept repeating the same step, so it stopped here.", "It stopped here before it was done.", or, at the day's tokens, "It has done its work for today. It goes on tomorrow." No limit's name, no numbers, no red, on every client and in Notifications |
| Still not done | The stored state and error keep their names, so old records read the same way. The board item of such a run stays open with the line on it. Work that runs after a run a limit ended does not start, and says so in the same calm way. A run that ended its steps or a loop was made to answer: work that runs after it starts with that answer, as before. `TaskRecord::stopped_early` is the one place that decides, `TaskNode.stopped` carries the line |
| Continue | The chat's last turn offers Continue. The next message in that chat, whatever it says, tells the agent what the turns that stopped early just before it already did. It is told, not refused: the same call may be the tests again. A schedule goes on by itself and does not make a change twice (ADR 0154) |
| A schedule that never gets anywhere | A run that stopped early with no successful call still counts toward the pause after three (ADR 0154) |
| A missing file | A run that did not leave a file it was asked for is still a failure, whatever ended it |

## Consequences

One action that is silent for longer than the limit still ends its run: a command of over 90 minutes
needs to run in the background. A run cut by a limit after
making progress is continued up to 3 times, as before (ADR 0154).

## Amendment 2026-12-30: cached tokens do not end a run

The token limit counts new tokens: the prompt that did not come from the provider's cache, and the completion. A run that works was ended because each step sends the same conversation again (0154).

## Amendment (2026-12-30)

| Point | Decision |
|---|---|
| Words on a board item | `WorkItem.blocked` holds no task id, limit name or seconds. A stopped run: the lines of `stopped_words`. A failed one: "It did not finish.". The reason stays on the task and in its chat. Older records are said the same way when read (`board::shown`) |
| A run that goes on by itself | Its item stays in progress with no line. If the next run cannot start, the item says it stopped |

