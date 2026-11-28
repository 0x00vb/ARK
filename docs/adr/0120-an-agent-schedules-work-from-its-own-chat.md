# 0120. An agent schedules work from its own chat

Status: Accepted, with one point for the owner to confirm (an agent with `allow_mutate` does not ask in ask mode). Date: 2026-11-13. Builds on 0025 and 0053 (schedules report into a chat), 0107 (a chat starts in Auto; schedules asked in Auto), 0113 and 0117 (group-only work asks), 0118 (an answer arrives as the agent's next message).

## Context

The owner (2026-11-12): a named agent schedules work from its own chat, and each run answers in that chat as the agent's message. `agents.schedule` and `agents.unschedule` were only in `ChatTools`, the old assistant chat. Desktop has named agents only (0115).

## Decision

| Part | Decision |
|---|---|
| Tools | `agents.schedule` and `agents.unschedule` are offered to a chat turn of a named agent (`TaskRecord::is_chat_turn`, not an agent program, `AgentSpec.tools` allows each) unless the chat is in Plan. One code path with `ChatTools` (`Scheduling`); the assistant chat is unchanged |
| Not offered | A scheduled run is not a chat turn, so it has no schedule tool, `work.later`, `groups.set` or `role.set`: a schedule never makes schedules. Work another agent started, even through a group, is not a chat turn either |
| Answer | The schedule's task has `reply` and `report_to` = the chat that asked. Each run posts its answer once as `Post.kind = message`, scrubbed, as in 0118. The pause after 3 failures (0025) stays a result card |
| Approval | The chat's mode, read once when the turn's tools are built (`task.thread` or the agent's chat; a chat with no record yet is a new one, Auto). Auto: making a schedule asks nothing. Ask mode (Manual): it asks every time, no grant covers it. An agent with `allow_mutate` acts alone by its own setting; since 0123 it still asks for what asks every time, so it asks for a schedule in ask mode. Stopping or pausing never asks (Observe, as before) |
| Runs | The run's own state-changing actions ask as scheduled runs do. A schedule's own agent is a colleague of the asker (its tools and model, `allow_mutate` off, parent = the asker), never more than the asker |
| Targets | `to` is the asker or empty (an agent of its own). Never another agent, whether reached by delegation, kinship or a group: in Auto nothing asks, a run has origin External, and the run would act with that agent's own authority (`allow_mutate`) and without a group's ask (0113). For other agents the asker uses `agents.delegate` or `agents.start` |
| What it sees | Only schedules the asker made for itself (`reply`) or that run on an agent made for the asker, not by the chat they report to: the person's own tools may report into the same chat. A schedule the person made is the person's to change. A chat with no record yet counts as a new chat in Auto; one whose record cannot be read gets no schedule tools. Change, resume, run now and stop refuse the rest. At most 10 at once. A run at most once an hour (the gap between its next two runs) |
| Refused schedule | If the schedule cannot be made after its own agent was, that agent ends |
| Admission | A schedule's result chat is checked outside the project transaction: an agent's chat lives in that agent's own scope, which the project transaction cannot read. The chat must exist in the project or one of its agents' scopes |
| Calendar | Reads every schedule record, so a schedule made from an agent chat is listed (tested) |
| Page | No change: a `message` post already draws as the agent's turn |

## Consequences

- In Auto a page the agent reads can set up work that runs unattended (0107 kept this asking). Bounds: the 10 and once-an-hour limits, the run's own actions ask, it is in the Calendar and the agent can stop it, the person can say "ask me before changes". No per-run budget or daily ceiling is added.
- Amended by 0123: a person's own turn in a named agent's chat now follows the chat's mode for every action, not only the schedule tools, and an agent with `allow_mutate` asks for an action that asks every time, a schedule in ask mode included.
- A run posts as its owner: an agent's answer lands in its own chat as its message. A deleted result chat is not handled: the post fails with a warning, the result stays in the task record and the schedule goes on.
- The 10 is per agent, with no total over all agents.
- A schedule made on a group turn is the member's own: its answers copy into the group as that member's message (0118).
- A schedule keeps its own agent's context between runs; its growth is not measured. Change, resume, run now and stop of the schedules it sees are Observe in Auto, as the creation is: they only touch work the asker or its own agent made. A chat whose mode cannot be read is offered no schedule tools.
- Not verified: the real app (no dogfood, the page is unchanged); a live model choosing to schedule at the right moment and not for a one-off request.

## Amendment 2026-11-28: the agent says it is a schedule's

A schedule's own agent was marked only on the schedule (`own_agent`), after the agent was made.
One list filtered it by reading another crate's raw records; the others listed it as one of the
person's agents (architecture audit step 2).

| Part | Rule |
|---|---|
| Kind | `AgentRecord.kind: AgentKind` (`colleague`, the default, or `for_schedule`), written in the same record write that makes the agent (`spawn_for_schedule`) |
| Older stores | When a project loads, the agent a schedule says it made (`own_agent`) is marked `for_schedule` and saved |
| Lists | `Orchestrator::colleagues()` and `AgentRecord::is_colleague()`. Not listed: `agents` and `agents {all}` (so `client/v1/agents` and the sidebar), `agent_contacts`, the phone's chats and home, the board's agents, `agents.delegate`, the roster in chat tools, and the names a person's turn can reach (ADR 0130) |
| Still shown | The graph keeps every agent: it shows the work that runs, a schedule's runs too. The schedule's own tools, runs and calendar are unchanged |

Check: `ark-orchestrate/tests/schedules.rs` `the_chat_schedules_without_naming_an_agent_and_manages_it_in_words`,
`ark-ui/tests/orchestration.rs` `an_agent_made_for_a_schedule_is_not_listed_as_an_agent` (a store
from before the kind, after a reload).
