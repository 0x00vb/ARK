# 0150. One chat per window: no tabs, no split, no rename on the title bar

Status: Accepted. Date: 2026-12-08. Supersedes 0068 (tabs form a spatial window layout) and the
tabs and panes of 0063 in the window. Builds on 0110 (the sidebar lists agents). Amended by 0162
(agents' chats side by side, no tabs).

## Context

Since 0110 the sidebar lists agents, the title bar holds one capsule (face and name, opens the
details) and a round Chats button (that agent's recent chats, New chat). Agents' chats never had
tabs. ARK's own chats still drew a strip of open chats in the title bar once two were open
(0063, 0068). The owner reported both on Desktop 0.29.0 (Core 0.62.1), reproduced on a copy of
their store:

| Problem | Seen |
|---|---|
| Two ways to switch chats, depending on who the chat is with | ARK's chats: tabs. An agent's chats: the Chats button |
| The strip took the capsule's place | The capsule lost its name and moved to the right, beside the split, Chats and side pane buttons |
| The strip sat beside the sidebar's Search and + | Two rows of different things read as one row |
| A double-click on the title bar renamed the chat | It replaced the capsule with a text field; Escape left the plain text "ARK" with no capsule and no Chats button. On the Mac a double-click on a title bar zooms the window |

Grok's apps (BRAND.md section 13) show one conversation, name it in the bar and keep its history
in a list.

## Decision

| Part | Rule |
|---|---|
| A window | Shows one chat. No strip of open chats, no split button, no tab menu, no drag of a chat into a split or out to a new window |
| Switching | The sidebar (who), the Chats button (that agent's chats and New chat), Search and ⌘K. The same for ARK and every agent |
| The title bar | The capsule always shows the face and the name at the left. A double-click on the bar does nothing in the page; the Mac app zooms the window as every Mac app does |
| Renaming | The details pane's Name row: the agent's name, or the chat's title when the chat is with ARK |
| Saved state | `ark-open-chats` and `ark-chat-layout` are no longer read. A window that had a split opens with one chat |

Kept: the page's detached window mode (`?detached=<session>`) and its session-addressed calls.
Nothing opens it now: the native `ark_detach_chat` command is removed with the drag that called it.
Removing the page mode and the secondary chat surfaces it uses is a later change.

Rejected: tabs for every agent with a face on each tab. They repeat the capsule and the Chats
button, give two places to switch chats, and crowd the bar beside the sidebar's buttons.

## Amendment 2026-12-15

The sidebar (who) may list an agent's chats at work under it (ADR 0112 amendment of the same
day). It is still the one place to switch to them; no tab or strip comes back.

## Amendment 2026-12-30

The later change is done. The page no longer reads `?detached=`, the second chat it drew (its own
send, steer, stop, approvals, model and mode) is removed, and so is `window_new_session`, which only
that mode called. Before removing it, no caller of the mode was found in the window, the web and
phone page, Desktop or the iPhone app. The session-addressed calls stay (`chat_read`, `chat_send`,
`chat_steer`, `chat_cancel`, `chat_approve`, `chat_model`, `chat_execution_mode`): a chat on another
computer and other clients use them.
