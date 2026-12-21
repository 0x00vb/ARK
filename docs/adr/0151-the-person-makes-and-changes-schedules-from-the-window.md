# 0151. The person makes and changes schedules from the window

Status: Accepted. Date: 2026-12-15. Builds on 0120 (an agent schedules work from its own chat)
and 0110 (the sidebar lists agents).

## Context

Schedules were made by agents (0120: `agents.schedule`, at most 10 an agent, at most once an
hour) or by an app through `schedule`. The window could list, pause, resume, run and delete a
schedule only from one agent's chat details. The owner asked for one view of every schedule
where a person can also make and change one (2026-12-14, "view, edit, pause, run, delete,
create"), kept as simple as Grok's apps.

## Decision

| Part | Decision |
|---|---|
| View | A Schedules button in the sidebar foot (only while the app draws agents' chats) opens one list of the schedules of every folder this computer shows: running first, then the soonest, paused last. A row opens in place: words, time, Pause or Resume, Run now, Open chat, Delete |
| Call | The window call `folder_schedule {project, op, input}` on a top folder of this computer, built like `agent_end`: the view lists every folder whichever chat is shown, so a chat's resource reference (which acts only on that chat's folder) cannot carry it. `op` is `list`, `set`, `pause`, `resume`, `run` or `delete`; the last four use the existing schedule controls |
| Operation | `set` (`ark_interact::orchestration::set_schedule`). With `schedule`: changes its words or time (`change_schedule`). Without: makes one for `agent` with `objective` and `when`; its runs post into the agent's default chat, or `chat` when it is one of that agent's (`reply` on). An agent that never ran gets its default chat at that moment (`Orchestrator::default_thread`), the one its runs then open |
| Limits, checked in the host | A repeat at least every 15 minutes; no cron line (an existing one keeps its line until its time is changed); a once date still to come; at most 50 schedules a folder, counted under the same lock as the insert (`Orchestrator::schedule_within`), so two makes at once cannot pass 50; an ended agent is refused |
| Limits and files (amendment, 2026-12-21) | `set` also takes `budget {max_minutes, max_tokens}` (cut to the ADR 0154 ceilings; a field left out keeps what the schedule has, `0` clears it) and `expect` (files each run must leave, checked like a job's in ADR 0159: a path outside the folder or with an empty segment is refused; an empty list clears it). Both are kept on the schedule's task, so every run has them. The editor has one row, a select of the minutes a run may work (up to 15, 30, 60, 90; 90 is the ceiling and is sent only when changed); tokens and `expect` stay RPC and CLI. `ScheduleView` carries `max_minutes`, `max_tokens`, `expect` and `last_run` (`end`, `says`, `tokens`, `used_model`, `missing`; `RunView` carries the same). The list adds the last run's words to its line when it did not complete ("Stopped at its limit", "Missing report.md"), computed once in `ark_interact::orchestration::end_says`. `/schedules set {json}` takes the same fields through the same `set_schedule` |
| Who | The window's own scopes. The hub's and a joined computer's scopes refuse it (`hub_scope.rs`, `member_scope.rs`), and the phone protocol only reads schedules |
| Time zone | A change of words alone sends no `when`, so the kept time and its zone stay. A new time is written in the schedule's own zone |
| Projects | With a project picked in the sidebar the list shows that project's schedules, and New offers its agents |
| Wire | `ScheduleView.when` carries the kept time so the form opens on it. It is not in `ark-protocol` |
| Delete | Pause at once, Undo for 6 s resumes, then `unschedule`. A window that closes inside the 6 s leaves the id in local storage and the next window sends it |
| Lost answer | A make whose answer is lost reloads the list: if the schedule is there, the form closes on it; Save is never sent again blindly. A change whose answer is lost may be saved again: it sets the same words and time, so a second send changes nothing |
| Errors | A folder that does not answer is named under the list with Try again, never shown as having no schedules. A save or an action that worked, followed by a list that fails to read, says the list failed, not the save. A delete left for a folder or schedule that is gone is dropped |
| Default chat | A make for an agent that never ran starts its default chat before the limits are checked, so a refused make can leave that chat (it is the agent's own, the one its first run would open). Two makes at once for such an agent can each start one; the first kept wins and the other stays empty and unlisted |
| Ended agents | A new schedule for an ended agent is refused. A change of one it already has is not: the change only rewrites the kept record |

## Consequences

- A person's schedules start unattended runs of their agents, as agents' and apps' schedules do.
  Approvals are unchanged: a run asks as any scheduled run does.
- The 50 a folder counts every schedule, agents' included, so an agent's own `agents.schedule`
  may leave the person fewer.
- Runs are not tested end to end from this view: Run now and paused schedules use the existing
  operations and their tests.
