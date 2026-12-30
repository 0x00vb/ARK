# 0170. The person's work crosses between their computers

Status: Accepted. Date: 2026-12-28. Amends 0138, 0147, 0151 and 0161.

## Context

Deleting an agent that runs on ARK Cloud said "That operation is not open to a computer that
joined". Two lists of allowed operations (what a hub may ask a computer, what a computer may ask
the runtime it joined) named the reads and the messages, and refused the rest: deleting an agent,
a new agent, a task, a note, a schedule. The page repeated the split with its own read-only
branches. A person had to know which computer an agent runs on.

The refusal protected nothing. The same caller already opened a Terminal and wrote files there.

## Decision

| Topic | Rule |
|---|---|
| Work crosses | Agents, tasks, notes, schedules, folders, files, terminals, processes and browsers are read and changed from any of the person's computers, in both directions |
| What stays | What a computer trusts and shows: saved permissions, skills, tools, extensions, sign-ins, keys, settings, the screen. Approvals from another computer stay once or no. An agent's own permission is not one of these: see the amendment below |
| One list | `hub_scope::crosses` is a `match` over `ResourceOperationKind` with no wildcard. A new operation does not compile until someone decides |
| Where | A change needs a chat this computer anchors for the hub, as Files and the Terminal do. Reads and messages stay open on any chat the hub holds |
| Same call, same words | `folder_board` and `folder_schedule` take `place` for every operation. `BoardNew` and `ScheduleSet` are new; `BoardRename` takes a whole `change`. `read_only` is gone from both answers |
| A task follows its agent | Given to an agent on another computer, a task moves to that agent's board: made there first, then removed here |
| Away | A computer that does not answer keeps what it last said, dimmed, and nothing is changed until it answers |
| Older version | The answer names the one thing that helps: "Update ARK on `<name>` to do this from here" |

`MessageAgent` and `RetryTask` do not cross: they carry no request id, so a repeat after a lost
answer would run twice. A message to an agent goes as `SubmitTask`, which has one.

## Consequences

- Both ends need this version. ARK Cloud and every joined computer refuse until they are updated.
- A compromised hub or computer of the team can also end agents, make agents with any spec and
  schedule work on the others. It already had a shell as the person there (0138, 0147), so it
  gains no authority it lacked. Leaving the team ends it.
- A change that got no answer in 15 s says so. It is not sent again by itself.

## Rejected

| Option | Why not |
|---|---|
| Add `terminate_agent` to the lists | The next operation would fail the same way |
| Let every operation cross | Saved permissions and the screen are what a computer decides for itself (an agent's own permission: see the amendment below) |

A schedule from another computer sets who, what and when. Its limits and the files it must leave
(ADR 0154, 0159) are set where it runs: a call that carries them is refused.

## Amendment 2026-12-30: an agent's permission

The "What stays" row and the rejected option above are about what a computer saves as trusted.
They do not cover an agent's own permission: ADR 0181, "Another computer of the person", says the
runtime this computer joined may set it.

The other way, as tested on 2026-12-30 (commit 86bdd2a2, not merged): a joined computer could also
save a new agent in Auto on the hub and on a third computer, and turn an Ask-first agent to Auto.
