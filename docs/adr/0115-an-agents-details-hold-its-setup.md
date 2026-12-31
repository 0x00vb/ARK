# 0115. An agent's details hold its setup; an app may list only its agents

Status: Accepted. Date: 2026-11-09. Amends 0110 (the sidebar lists ARK first), 0112.

## Context

The owner (2026-11-09): change an agent's folder and its name ("don't call it title, it's
name"); where it runs and its model belong in the agent's details, "so we can have a clean
composer"; "there shouldn't be a default agent ARK, it's the ones users create".

## Decision

| Part | Decision |
|---|---|
| Details pane | Rows: Name, Model, Computer, Folder. The face picks the pet when the app gives `identity.pet`. `identity.computer: { name, open(anchor) }` is a new row. The Title row is gone: Name renames what `identity.rename` names (the agent, or the chat when there is no agent) |
| Folder per agent | `Engine::workspace_dir` takes the nearest folder up the project chain, so an agent's own scope project may hold its own folder. Window call `agent_folder {project, agent, path or null}`; `agents {all}` rows carry `folder` and `own_folder`. Other agents of the project keep its folder; the agent's chats stay where they are |
| Composer | An app's conversation without `model` has no model chip; Desktop's agent chats pass none |
| No built-in assistant | `ark.newAgent({ open, assistant: false })`: the sidebar lists only the app's agents and groups. At start the latest one opens; with none, the window shows one New agent button (`open({ location, anchor })`). New chat with no agent in view makes an agent. The assistant's old chats stay reachable from Search |
| Groups in the sidebar | When an app registers a view with `groupConversation: true`, the sidebar lists `groups` (ADR 0113) as tiles with two members' faces; a tile opens that view with `{ id }`. Turns of `ark.chatView` take `author: { name, avatar(size) }` |
| Phone | `agent.create` takes optional `title` (120) and `look` (64). A deleted agent and its chats are absent from `/client/v1/agents`, `/chats` and `/home` (test) |

## Alternatives

| Option | Result |
|---|---|
| Move an agent into another project to change its folder | Its chats, tasks and outputs are project records; moving them is a store migration. A folder of its own needs one line in `workspace_dir` |
| Remove the assistant from Core | Other apps (writing-agent, the terminal) are built on it. An app option keeps them unchanged |

## Consequences

- An app that opts out of the assistant gets no assistant tile, `/new` with no agent makes an agent.
- An agent with its own folder works there for every chat; its earlier chats keep their files where they were written.

## Amendment (2026-11-09): a one-row composer

The owner chose a one-row composer: + on the left, the text, then the microphone and Send. Long
text grows the row and the buttons stay on its last line. The text area moved inside
`.composer-bar`; the chips keep their order after the microphone. `ark.hiddenFolders()` lets an
app leave the agents of folders removed from the sidebar out of its own lists.

## Amendment (2026-11-16): the agent's chats read and write files in its folder

"The agent's chats stay where they are" meant its past files. The window's file calls (open, list, upload, thumbnails) now resolve a chat of the agent in the agent's own folder, not the project's. [0124](0124-an-agent-chats-files-are-in-the-agents-folder.md).

## Amendment (2026-12-31): no chat without an agent

The owner: "there should be no plain chats; a thread always belongs to an agent". With
`assistant: false`, until now, the window still stood on a chat of the assistant and drew it at
start, when its project changed under an agent's chat, while an agent on another computer opened,
when a view closed, and for words another screen wrote. Every start also stored an empty one.

| Part | Decision |
|---|---|
| What the window shows | A view, an agent's chat, an old chat being read, or the first screen. When there is none yet, the empty canvas; when it could not open, one line and Try again. The chat the runtime stands on is never drawn |
| Nothing asked for | One function (`goBack`): the agents' chat under the view that closed, else the agent shown last (what `beside.js` keeps per runtime), else the latest one, else the first screen |
| A chat by its id | `ark.openSession(id)` asks `session_agent { session }` which agent it belongs to and opens it as that agent's. A finished task that was reported to a chat with no agent opens the chat of the agent that did it |
| Words for the person | `ark.compose` writes in the box of the agent in view, else of the agent shown last |
| New chat in a folder | A new agent there |
| The chat to stand on | `Session::unsaid`: kept in memory until its first turn, with an id made from its project, so a place means the same after a restart. Every window uses it (`App::unsaid`); the terminal does not. "New chat" still stores one. A project's files with no chat of its own, and the anchor of a joined computer (`Session::unsaid_anchor`, apart from any window's), stand on such a chat too |
| Old chats with no agent | Kept. Search lists those with messages under their own title, and they are read without a box to write in. Empty ones are listed nowhere |

An app with the built-in assistant shows the same screens as before.
