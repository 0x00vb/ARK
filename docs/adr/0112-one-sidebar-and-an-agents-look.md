# 0112. One sidebar; + makes an agent; an agent has a look

Status: Accepted. Date: 2026-11-09. Amends 0110 (sidebar), 0103 (rail).

## Context

After 0.42.0 the owner asked for the window's left side to follow a reference screenshot: no
fixed rail, agent tiles centered, search and + at the top with + making an agent (not a chat),
the sidebar resized by dragging instead of a hide button, the app's buttons beside the profile at
the bottom, and an agent whose name and pet the person can change.

## Decision

| Part | Decision |
|---|---|
| Rail | Removed (`#destinations`, `destinations.js`). The window is sidebar, main, pane |
| Top | Round Search and + buttons, right-aligned. No hide button, no New chat row. New chat stays on ⌘N, `/new` and a tile's menu |
| + | Calls the app's `ark.newAgent({ open({ location }) })`. With no handler (ARK alone) it starts a chat |
| Tiles | Wrap and center: one tile is centered, two sit side by side in the middle, a row of three is full, a fourth starts a centered row |
| Foot | The profile (`ark.profile`: initial and name, else Settings) opens Settings; the app's `nav` views are round icon buttons beside it, on one line |
| Width | A grip on the trailing edge: drag 200 to 400 px, remembered; drag below 150 px hides the sidebar and keeps the width; double click resets; arrow keys move 16 px. ⌘B and the title bar's button show and hide it |
| Look | `AgentSpec.look`: a display string the app chooses (Desktop: a pet, `"arch-green"`). Opaque to ARK. It is in the graph's agent nodes and `agents {all}` rows, and goes to `ark.agentIdentity((name, look) => key)` |
| Name | The person's name for an agent is `AgentSpec.title`, as before. The internal `name` never changes, so delegation, mail and chats keep working |

## Alternatives

| Option | Result |
|---|---|
| Keep the pet in the app's browser storage | Lost on another window, device or restart; the phone could not show it |
| Native CSS `resize` on the sidebar | No hide gesture, no keyboard, a corner handle in WebKit |
| Rename the agent's internal `name` | Breaks delegation lists, mail and chat lookups that key on it |

## Consequences

- A Chat button no longer returns to the conversation from a view: an agent's tile does.
- Apps that drew into the rail with `nav` views now draw into the sidebar foot; the call is the same.
- An app that does not register `ark.newAgent` keeps + as New chat.

## Amendment (2026-11-09): delete from the sidebar

The owner asked to delete agents. A tile's menu lists the app's `where: "agent"` actions. Ending
an agent in another folder goes through two window calls, `agent_end` and `agent_restore`
(`{project, agent}`), on the host's runtime-wide entry like `agents {all}`. A first version let
chat-scoped resource calls name another `project`; review rejected it, because a chat reference
must act only on its own chat's folder (`resource.rs`, ADR 0052). Delete ends the agent (its
chats and records stay); Undo restores the same spec. Hard delete is cut.

## Amendment (2026-11-28): two columns, big faces, the last message

The owner on 2026-11-27, with a reference screenshot: the sidebar should read like it (two big
faces on top, then rows of face, name and the last message), and step lines clutter the chat.

| Part | Now |
|---|---|
| Tiles | Two columns, 64 px faces. ARK and the pins, in pin order; at least two (the most recent fill), at most eight. A third tile starts a centered row. Arrow keys move by a row of two |
| Rows | 40 px face, the name, one line of the agent's last message. No date; "Needs you" stays |
| Preview | `agents {all}` `preview` is the first line with words of the newest answer in the agent's latest chat (Markdown marks at the line start, code fences, `**` and backticks dropped), else the chat's title. One turn is read, four when the newest has no answer; a chat that does not read shows its title |
| Width | 272 px by default with a fine pointer (was 236), 288 px otherwise (was 252) |

Rejected: a date on every row (the order already says it, and it took the preview's space);
three columns of 64 px faces (names cut to a few letters at the default width).

## Amendment 2026-12-15: an agent's chats at work

The owner asked for an agent's parallel work in sight after seeing another product list a
bot's threads under it (`board/evidence/orca-threads-20261215/`, in the workspace).

| Part | Rule |
|---|---|
| Data | Local `agents {all}` rows carry `live: [{id, title, asking, default}]`: the agent's listed chats with a turn at work or a question for the person, waiting first. Read only for an agent with work, with the project's tasks read once (`agent_threads_with`). Placed rows have none |
| Rows | With two or more live chats, each is a row of its own right under its agent: the spinner dot (the attention dot when it waits) and the chat's title, indented to the agent's name. A click opens that chat. With one, the agent opens it (waiting or working first), so no row repeats it |
| Tiles | A tile's live chats come right after the last tile, each with the agent's 18 px face; the grid keeps its pairs and the arrows reach them after the tiles |
| State line | A row's grey line says "Needs you", "Working" or "n working" while there is a state, else the last answer |
| Leaving | A chat that ends leaves at the next refresh of the list (`refreshAgentsSoon`, 250 ms after the task's events), with the list's leave fade |

Rejected: a row per started helper under the agent that started it (the helper is an agent with
its own row that already shows it working); a model mark per chat (noise; not in the listing).

## Amendment 2026-12-15: a project is the folder its agents work in

The owner on Desktop 0.31.0: agents in their own folders showed no project line. All five of
their agents sat in one top project ("Personal"), each with its own folder, and the line
grouped by top project, so it hid with one group.

| Part | Rule |
|---|---|
| Project | An agent's project is the folder it works in: the row's `folder` (its own folder, else its top folder's), named by the folder's last part. An agent with no folder stays with its top folder |
| Line | The project line shows whenever the window lists agents, so New project is always one click away |
| Pick | A pick is kept as `{id, name, project, folder}`: the folder, and where + makes the agent. A New project pick is marked `fresh` and stays with no agent yet; any other pick of a folder with no agent left reads as All |
| Shared folder | When the folder is a top folder's own workspace and also another agent's own folder, + goes into that top folder, with no folder change |
| + | In a picked project that is an agent's own folder, `newAgent.open` gets `location.folder`; the app gives the new agent that folder |
| Schedules | A picked project lists only its agents' schedules; another folder's agents in the same top project stay out |

Hiding a folder from the sidebar still hides a top project with all its agents.
