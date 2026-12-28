# 0169. Automations and webhooks are removed

Status: Accepted. Date: 2026-12-27. Supersedes 0062. Amends 0094 and 0097. Notes on 0109, 0154, 0157.

## Context

An Automation was a saved sequence of steps (agent, approval, result) with a manual, schedule or
webhook trigger, its own authority, runs, approvals, result delivery and a webhook listener
(ADR 0062, 0094, 0097). No page has offered it since v0.36.0. An agent makes and runs recurring
work with a schedule (ADR 0017, 0120) and Work (ADR 0097), and nothing else in the workspace
calls the Automation operations or the webhook listener. It was about 14,000 lines with
its tests, in `ark-orchestrate`, `ark-ui` and `ark-interact`, spread through admission, Work, attention, the
calendar and the schedule record, so every change near them had to be read twice.

## Decision

| Removed | Where |
|---|---|
| The Automation feature: definitions, revisions, activation, runs, steps, authority, approvals, result delivery, legacy conversion | `ark-orchestrate` `automation.rs`, `orchestrator/{automations, automation_children, automation_schedule, legacy_automation, automation_attention, automation_reports, runs, authority}.rs` |
| Webhooks: the `/webhooks/v1/` route, endpoints, deliveries, `ClientListener::webhook_origin` | `ark-orchestrate` `orchestrator/webhooks.rs`, `ark-ui` `webhook.rs`, `host/webhooks.rs`, `serve.rs` |
| `ExternalEvent`, `EventSink`, `EventSource`, `WebhookSource` | `ark-tools` `events.rs`. Nothing else used them |
| 21 resource operations (`automations`, `automation_*`, `webhook_*`) | `ark-ui` `resource.rs`, `host.rs`, `web/js/app.js`. The client protocol schema is unchanged: an operation is a plain string, and an unknown one is refused |
| Automation parts of Work, attention, the calendar and the phone's working list | `WorkItem.run`, `WorkEntry.run`, `WorkView.run`, `WorkRunRef::Automation`, `ApprovalRef::Automation`, `TaskRecord.execution_step`, `CalendarSnapshot.runs`, `ControlOutcome::AutomationSubmitted`, `ScheduleExecutionKind`, `ScheduleRunReceipt.kind` |
| Docs | `AUTOMATIONS.md`, `AUTOMATION_EXECUTION.md`, `AUTOMATION_WEBHOOKS.md` |

## Stored data

Nothing is migrated and nothing is deleted. The records stay in the store and are never read.

| Stored | Now |
|---|---|
| `automation_definition`, `automation_run` and the other `automation_*` records | Never read, never written. They stay in the store |
| A stored event with `"type":"automation"` | Reads as `EventKind::Retired` (`#[serde(other)]`), never written. `events` and `task_trace` still open an old trace |
| A stored Work reference `{"kind":"automation","run":...}`, in a submission's `parent` or a resolution's `run` | Reads as `WorkRunRef::Retired` (`#[serde(other)]`), never written. A submission with a parent stays out of Work lists as before, and a resolution that names it matches nothing |
| A schedule with `target` set (an Automation's schedule) | Not loaded, listed, run or shown in the calendar. A manual run of it is refused, also with an old key. `ScheduleRecord::retired` says so. Its record stays |
| A task with `run` set | Not loaded when a project opens and left out of Work failures. `TaskRecord.run` stays as that marker and is written by no code |
| `WorkItem.run`, `ScheduleRunReceipt.kind`, `TaskRecord.execution_step`, other removed fields | Ignored when read, not written again |

The test `a_store_with_automation_records_opens_and_runs_only_plain_schedules` builds such a
store, reopens it and runs a plain schedule and new Work on it.

## Kept

| Kept | Why |
|---|---|
| ADR 0154 bounds for a scheduled run: `UNATTENDED_TOKENS_PER_DAY`, the daily cap, `UNATTENDED_STEPS`, the loop detector, continuations | They apply to a plain schedule, which is the only unattended run now |
| ADR 0157 grant for the Computer in a scheduled run | Same |
| `State::Resolved` and `State::Interrupted` of Work | Plain Work and schedule runs reach them |
| `ark_runtime::guard::CallGuard` and `Harness::guard` | Only a test implements the guard now. A later change can remove it |

## Consumers

| Consumer | Change |
|---|---|
| ARK Desktop | `mobile.rs` no longer calls `ClientListener::webhook_origin` and its test goes; both in the commit that moves the ARK pin |
| ARK for iPhone | None. The protocol schema is the same; the working list no longer includes Automation runs |
| ARK Cloud | None |

## Rejected

| Option | Why not |
|---|---|
| Keep the code, hide the page | It was already hidden. The cost is the reading, not the page |
| Read old Automations and convert them to schedules | Nothing used them, and a conversion would run work the person did not ask for |
| Delete the stored records | They do no harm, and a rollback of the release still finds them |
