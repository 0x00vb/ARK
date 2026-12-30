# 0186. An agent splits its task over its own chats

Status: Accepted
Date: 2026-12-30
Extends: 0087 (independent turns), 0163 (work from outside)

## Context

An agent did a task of several independent parts one after another. To run them at once it needed
other agents, and a person had to make those first.

## Decision

| Question | Decision |
|---|---|
| How | `agents.delegate` takes the agent's own name. The part runs in a new chat of the same agent, and its result comes back to the turn that asked, as from any other agent |
| What a part is | A task whose parent has the same owner. Computed from the record; nothing new is stored |
| How many | At most 4 unfinished parts per task. A part is not split again. The account's slots still hold the rest |
| Who cannot | An agent that keeps one conversation with another program |
| What it may do | What the chat it was split from may do, or less, on the same model. Work from outside ARK asks |
| What it spends | It counts against the task it was split from: at that task's token limit the task ends, and its parts with it. A part of a scheduled run counts in the day's limit |
| On the board | Nothing: a part is the same work, and its chat shows it |
| When | The tool says it: parts that need nothing from each other, take many steps and change different files |

| Work from another agent | While the first chat of an agent has unfinished work, a colleague's task runs in a free chat opened for such work, else a new one: the mode of the first chat or less, and its model. When the first chat is free it runs there, as before |
| What still waits | The person's message in a chat, a task that names its chat or waits for others, and a run of a schedule: it goes on from what its last run said |

## Consequences

- Stopping the task stops its parts. A task that has stopped hands nothing over: checked under the lock that saves the new task.
- At the day's limit the run a part was split from ends too.
- The parts share the project's folder. Two terminal commands can still collide there: work on the same files, a build or a commit is one part.
- A run that continues after a stop is told what it had handed over, and the same hand-over (same agent, same objective) returns the task made before, once each, for parts and colleagues.
- Every agent now has `agents.delegate`, also one with no contacts.
