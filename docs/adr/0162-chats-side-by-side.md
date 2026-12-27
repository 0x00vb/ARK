# 0162. Agents' chats side by side, without tabs

Status: Accepted. Date: 2026-12-27. Amends 0150 (one chat per window).

## Context

0150 removed tabs and splits. People who work with several agents still need to read two chats at
once, for example to hand one agent's answer to another. The owner approved columns without the
tab strip that 0150 removed.

## Decision

| Part | Rule |
|---|---|
| Columns | Up to three agent chats, equal width, 320 px at least. ARK's own chat and groups stay one per window |
| Opening | A split button in the title bar lists the other agents. Dragging an agent from the sidebar onto the chat does the same. Not offered when another column would not fit |
| Closing | Each column has its agent's face, name and a close button, only when there are two or more. The others stay |
| Focus | Click or keyboard focus in a column. It names the title capsule, drives the side pane and takes keys. The window moves to its project |
| Sidebar | Choosing an agent focuses its column, or replaces the focused one |
| Narrow window | Only the focused column shows. The others keep their state |
| Memory | The set is kept per runtime in the page's local storage and restored. An agent that is gone is dropped |
| State | Each column is its own instance of the app's view with its own scoped api. Drafts, approvals, uploads and Stop belong to its chat |
| Where | `web/js/beside.js`. Any view marked `agentConversation` gets it, with no new API to register |

An app's view must allow more than one instance. State it keeps at module level has to be keyed
by chat.

Related: `ark.setChip` attaches context (a chip over the message field) to one chat, and
`ark.currentChat()` says which chat is focused. Desktop uses them for comments on a diff.

## Consequences

| Cost | Detail |
|---|---|
| Live text | The host streams text for the window's project and for every project a window follows. A column on another computer than the window's reads its saved state: at each event, or 15 s after the last one |
| Focus | Focusing a column of another project moves the window there |

## Rejected

| Option | Why |
|---|---|
| Tabs | 0150's reasons stand: two places to switch, a crowded bar |
| Resizable or nested splits | Three equal columns cover the need with nothing to manage |
