# 0165. One plan over tasks, schedules and calendars

Status: Accepted. Date: 2026-12-27. Amends 0023 (board), 0043 (notifications), 0112 (sidebar), 0151 (Schedules view).

## Context

The person's work was in four places: a project's board beside its chat, the Schedules view, the connected calendar (not shown) and a Notifications menu. Each had its own form and showed one project or one kind.

## Decision

No new record. The views read what exists.

| The person sees | It is |
|---|---|
| Task | A board item (`WorkItem`) |
| Task that repeats | A schedule |
| Note | A board: its goal is the title, `Board.body` the page, its items the tasks |
| Calendar event | An occurrence of a schedule, an item's due date, or an event of the connected calendar |

| Topic | Rule |
|---|---|
| `due` | A day, or a day and time with its zone (`Due`). The text starts with the day, so an older reader still finds it in the first ten characters |
| Start on time | When the person gives an agent's item a time ahead, one schedule linked by `TaskSpec.item` starts it. Moving, giving or removing the item moves or removes that schedule. The views show the item, not the schedule |
| Agents | A `due` an agent writes with `board.add` or `board.update` is only a date. An agent starts later work with `agents.schedule`, which has its own limits and approval (ADR 0120) |
| A page two write | An agent adds a paragraph or changes exact words (`board.write`). The window sends the whole page with `BoardChange.was`, the page it read. If it changed, the write is refused; the window joins both when they touch different lines, else keeps both |
| Tasks with no note | Go on the project's board "Tasks", which Notes does not list |
| Window | `Now`, `Plan` and `Notes` are rows above the agents. The project picked in the sidebar filters all three |
| One store | `plan-store.js` reads every project through `folder_board`, paints what it read last, and shows a change before the runtime answers. A refused change goes back |
| Notifications | Now lists them. Questions keep their cards over the composer in every other view |

## Amendment, 2026-12-28: folders and links in Notes

| Topic | Rule |
|---|---|
| Folder | `Board.folder`, a name of at most 60 characters. One level. It exists while a note is in it, so there is no folder record and no empty folder |
| Across projects | Notes of several projects with the same folder name show in one folder |
| Link | `[[Name]]` in the page. It is read from the text, never stored apart. A note of the same project wins when two share a name |
| New name | The window rewrites the links in the other notes, each with `BoardChange.was` |
| Another computer | Its notes are read only here, their folder included |

Not taken: nested folders and a graph of links. Nothing yet shows a person needs them.

## Amendment, 2026-12-30: the screen is called Tasks

The row a person reads is `Tasks`, as on the phone. The view id and the link `ark:plan` stay,
so stored links keep working.

## Rejected

| Option | Why not |
|---|---|
| A task record of its own | Two records for the same work, to keep in step |
| A note record | A board already has a goal, items, an owner and its chat |
| Undo for an approval | The action may have run already |

## Consequences

A computer on an older version lists no boards or pages. The rest of the window works; its tasks appear after it updates.
