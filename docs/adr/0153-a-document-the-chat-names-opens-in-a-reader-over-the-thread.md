# 0153. A document the chat names opens in a reader over the thread

Status: Accepted. Date: 2026-12-17. Amends 0124 (`mountFile` follows `fileLocation`).

## Context

The owner (2026-12-17), with two screenshots of Grok Bot: a document the bot wrote, linked in its
answer, opens in a clean full reader over the chat. In ARK a link to a project file
(`[words](path)`, `md.js`) and the turn's file card opened a tab of the side pane, beside the chat.

## Decision

| Topic | Rule |
|---|---|
| Which files | Kinds `markdown`, `document` and `pdf` open in the reader. Every other kind (sheets, images, code, text) opens in the side pane, as before |
| From where | A link in the chat and the turn's file card. The palette, Files and an artifact keep the pane |
| Place | A layer of the chat's own `.chat-surface` over its thread, down to the composer (`--dock-h`). The composer stays usable. One reader per chat: another document replaces the open one |
| Look | A title pill at the top (the link's words, else the file's shown name), a round close button, the document in the thread's column. The link carries ARK's document mark |
| Close | The close button; Esc (a first Esc leaves a field inside the document); a message the composer takes, whether it runs, queues, steers or is put back because the chat cannot take it (`ark:sent` event). Focus goes back to the link or card, else to the composer. The thread keeps its place. A chat that closes closes its reader and ends its file view |
| Behind it | The thread and its arrow are `inert` while the reader is open. The reader takes focus on a click anywhere in it, and Esc in it never reaches the window, where it would deny a question or stop the turn. Esc in the composer keeps its meaning |
| API | `ark.mountFile(el, path, params)`: the file view a tab would draw, mounted in `el`, at the same location as `openFile` (window, `ark.at(location)`, a `chatView` with `fileLocation`). It returns the view; `dispose()` ends it. Pages without it (an app's own `Thread` api) keep the pane |
| Motion | In: opacity and 6 px up, 200 ms `--ease`. Reduced motion: opacity only. Out: at once |

## Alternatives

| Option | Result |
|---|---|
| The pane grows over the chat | One pane per window: an agent's chat would need the pane to know its folder, and the composer is covered |
| Every file kind in the reader | Sheets and code need the pane's width and tools; images are a separate change |

## Consequences

- The agent is not told which document the person reads in the reader (the pane's focus report is not wired to it).
- A reload while reading shows the thread; the reader does not come back.
