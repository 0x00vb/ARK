# 0161. Projects of other computers keep their folder and computer

Status: Accepted. Date: 2026-12-27. Amends 0085, 0139, 0150.

## Context

Agents of a joined computer are kept here in mirror projects. The mirror had no folder, so the picker mixed them with local projects, two projects with one name read as one, and an agent could be made in a mirror by accident.

## Decision

| Topic | Rule |
|---|---|
| Identity | The computer and the project id there. Never a name or a path |
| Folder | Sent by `hub_agents` with each project and kept in the mirror's own state. `projects.workspace` stays for local work |
| Picker | This computer's projects, then each other computer's, with folder and computer. Two of one name stay apart |
| A computer that is off | What it last said stays, dimmed |
| New agent in a mirror | Off. There is no safe way yet to make one there |
| Older computers | Send no folder: the project shows its name and computer |
| Privacy | The paths go only between the person's own joined computers, over the channel that already carries their chats |

## What to update

Every joined computer, and ARK Cloud, needs this version before its folders, schedules and boards show here. Order does not matter: a missing field reads as unknown.
