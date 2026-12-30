# 0114. An agent runs on a computer the person picks

Status: Accepted. Date: 2026-11-09.

## Context

A chat can run on another computer (ADR 0052). The owner wants the same for agents: pick which
computer or server an agent runs on, from the agent's details pane.

## Decision

| Part | Decision |
|---|---|
| Call | Window call `agent_move {agent, project, place}`. `place` is a link name, or null for this computer. `project` is this runtime's top folder |
| Move | Spawn the agent's spec on the target (`SpawnAgent` on a chat held there), keep a `placed_agent` record here, then end it here (as `agent_end`; its old chats stay readable). Moving back spawns the remote spec here, ends it there and drops the record |
| Retry | Safe at any step: an agent already on the target is not spawned again, a record for the same place only finishes ending it here, an agent already back is not spawned again |
| Failure | A target that does not answer fails closed (`<name> is not answering`) before anything changes. A project too large to send without asking stops the move with a message |
| Anchor | A chat held on the target (ADR 0052) names the project replica there. It is reused, else made. Operations on the agent cross as the existing resource operations through it, so no new route exists |
| Listing | `agents {all}` adds one row per placed agent, with `place`, `session` (the anchor) and `location {runtime, project, session}`. A reachable computer's own record of the agent refreshes it. One that does not answer leaves the row as remembered. The phone's `/client/v1/agents` lists only this runtime's agents |
| Moving between two computers | Back to this computer first, then to the target |
| Delete | `agent_end` on a placed agent ends it there and forgets the record |

## Not decided

| Item | Why |
|---|---|
| Phone | Placed agents are not in `client/v1` yet |
| Chat history of a placed agent in the sidebar | History search reads this runtime's chats only |

## Consequences

An agent has one home at a time. Its work and chats after the move live on the target; the
chats before it stay here. The record here holds a copy of the agent's last known state, not a
second source of truth.

## Amendment (2026-11-09): folder, model and Stop on the other computer

Found from the owner's first move to a real second Mac: Stop looked dead, the Model row stayed on
"Checking…", and the Folder row offered this computer's folders.

| Item | Decision |
|---|---|
| Folder | A placed agent's folder is a folder on its computer. `agent_folder` routes there (resource op `agent_folder`); that computer checks the path. Rows carry its `folder` and `own_folder`. The page asks for a typed path: Core has no remote folder browser |
| Model | Replaced by the amendment of 2026-12-29: a model the target cannot run refuses the move |
| Stop | `cancel_task` asks the task to stop and answers within 3 s, `{stopping: true}` while a step that cannot be cut short still runs. A link call times out at 8 s, so waiting for the task to end made Stop fail |
| Old target | A target without the `agent_folder` op shows the project folder; a change there fails with that computer's error |

Authority of the `agent_folder` resource op: it takes only a project reference to a chat this
runtime owns (a terminal or file reference is refused; another runtime's location finds no
chat). It reaches only the agents of that chat's project, by name. It reads the agent's folder,
sets it to an existing absolute folder on that computer, or gives the project's back; it never
changes the project's own folder, files or other agents. Over a link it arrives as
`chat_resource` for a held chat on a computer the person linked. Tests:
`the_agent_folder_operation_stays_within_its_chats_project`, `an_agents_folder_is_a_full_path_or_null`.

## Amendment (2026-12-29): a move carries the agent, and it arrives asleep

| Ten lines | |
|---|---|
| On the computer that has it | `agent_away/{scope}` `{id, agent, to, stay: held \| sealed}`: nothing of it starts or changes |
| On the one it goes to | `agent_arrival/{id}` `asleep(bundle, from, since) \| awake(agent) \| never`: asleep is one record, not an agent. It is listed as "Waiting for" the first computer, with "Use it here" |
| On the computer the person uses | `agent_move/{project:agent}` `{id, place, runtime, session, way: out \| back, step: taking \| starting, refused}`; `agent_owed/{id}` a call still to deliver |
| On the agent | `AgentRecord.moves`: the ids of the moves it went through |
| The three calls | `take(id, from, bundle) -> done`, `start(id) -> started(agent)`, `stop(id, agent) -> done` |
| Hole 1 | The link is one way, so to bring back, the holder cannot call. The computer the person uses drives both sides |
| Fix | The holder's local steps are typed calls too: `hold(id) -> bundle`, `seal(id)`, `release(id)`. Deleting the sealed copy is `stop` |
| Hole 2 | "Asleep there: dropped" must hold for the holder's copy too: `stop` deletes a copy held or sealed for this move; `release` adds the id to `moves`, so a later `stop` pauses it instead. It also notes the id as `never`, so a `hold` that arrives late is refused |
| May it start | One place, `may_start`: awake (no record), held, sealed. Asleep is no agent, so nothing can start it |
| First computer gone | The copy that arrived is started by the person where it is. A later `start` answers that it is awake, a later `stop` pauses it |

| Item | Decision |
|---|---|
| Order | `take` while held; then one write "it lives there" and the seal; then `start`; only after its answer is the sealed copy (schedules, memory, notes) deleted, by a `stop` kept until it is answered |
| Lost answer | The same call again, on start, on a link change and after growing pauses |
| Cancel (before the seal) | The holder's copy wakes, the sleeping one is dropped at the next contact |
| Use it here (after the seal) | This computer's copy runs; the other is told `stop` when it answers. If it ran, its schedules are paused and it stays an agent of its own |
| The way out | Needs no chat on the other computer, so it works when that computer was removed |
| May also run on X | Said after "Use it here" until the person dismisses it or removes that computer. A copy that moved further refuses `stop`, which stays owed |
| Checked by `take` | All that `start` needs: profile, program, model, name and limits. Nothing swaps a model. On the way out, one the computer cannot run refuses the move. On the way back it is not checked: the agent arrives with it and this computer asks for another when it is used. A refusal is before the seal |
| A start refused | On the way out the row says why, in place of "Waiting for". On the way back the move is given up and the other copy wakes |
| A paused agent | Arrives paused. It is neither paused nor resumed while it moves |
| A program's schedules | Post to a new chat of that program there, which asks. Only Plan in such a chat counts towards the agent's mode |
| A name placed elsewhere | No agent is made under it on the computer that placed it (`placed_agent`): not by a person, not by an agent. Ended over there, the name is free, and making one drops the row. A delete is not undone while another of the name lives here |
| Never by name | No step ends an agent because it carries the name of another. A move ARK 0.76.2 left half done is not repaired: bringing it back is refused |
| Not heard yet | No new move to a computer that still has a call of an earlier one of this agent to hear. A call goes only to the runtime it was made for, whatever took its name |
| Retries | Only a move asked for wakes them at once; a try that fails waits for the pause |
| One computer to another | Refused: bring it here first |
| A sealed copy of the same name | Replaced only by the agent it became (its `moves` holds the sealed move). Ids of schedules and memory kept there for another agent refuse the move |
| Sign-ins | "Always for this agent" is dropped when an agent is made again under the name, or arrives and is not the one that left |
| A runtime this computer joined | Refused `agent_carry`, as `lower_agents` is: what a move brings counts as the person's. Such a computer is not offered as a destination |
| What travels | Spec, instructions, mode (the strictest of its chats), schedules, every memory, notes, undelivered messages. Not chats, not the agent's own folder or files |
| Notes and memory | Joined by id on arrival. Deleted only by `stop`, after the other said it started |
| Refused before anything is copied | The computer does not answer or runs an older ARK (its `hello` has no `agent_move`) |
| Refused with nothing changed, after the project may have been copied | The agent works or asks; a schedule has files, tasks to wait for, rules or a board item; the name is taken, there is no room, or an id is taken there. Token, time and step limits travel |

## Amendment (2026-12-30): "Keep agents on"

The person picks one computer in Settings › Computers (`home_computer` `{place, since_ms}`), and a sweep moves each agent made after the choice there with the move above, once, when it is idle, never one that needs this computer's screen or signed-in browser.
The same section says how many agents stay and why (screen or browser, own folder, or the words of a refused move, kept in memory only).
`home_computer {place, all: true}` stores `since_ms: 0`, so the same sweep also takes the agents made before; an agent the person brought back stays.
