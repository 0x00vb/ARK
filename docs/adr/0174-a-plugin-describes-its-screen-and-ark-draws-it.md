# ADR 0174: A plugin describes its screen, and ARK draws it

- Status: proposed (2026-12-28), second version. Amends ADR 0069 and 0084, which allow no
  executable package. Builds on ADR 0173.
- Measurements: `board/evidence/sections-20261228/wall/` in the workspace repo

## Context

Some work does not fit a list or a board: a till, a chart, a floor plan. A person asks ARK for it,
or installs one. Its code is written by a model or a stranger, so it is treated as hostile.

The first version put the plugin's own page in two frames. Measured, a page always has a way out:
in WebKit a `preconnect` or `dns-prefetch` link sends data past every policy, in WebKit and Chromium
it can hand data to any other frame of the window, and in WebKit a loop without end freezes ARK.

## Decision

A plugin has no page. Its code runs in a worker, receives rows and events, and answers with a
description of its screen. ARK draws that with its own components.

```rust
struct Plugin { id, name, icon, version, tables: Vec<Table>, code: String }
struct Table { role, title, fields: Vec<Field>, access: Access }   // Field as in ADR 0173
enum Access { Read, Write }
struct Installed { plugin, bound: BTreeMap<Role, SectionId>, before: Option<Version> }
```

| Point | Rule |
|---|---|
| Where it runs | A frame of the host (`sandbox allow-scripts`, `connect-src 'none'`, only its own start script and `blob:`) starts the worker from the code as text. No route serves plugin code |
| What it has | The language, timers, `OffscreenCanvas` and one port. The host's first lines delete every other name the browser gives a worker, by a list of what stays. No `eval`, no `import`, no worker of its own |
| Screen | A tree of a closed set of components: column, row, text, button, field, choice, list, total, canvas. Text is text: no HTML, no address, no image from outside. An unknown component draws nothing |
| Look | ARK's components and theme, so a change of theme or component reaches every plugin, and the keyboard and screen reader work as in ARK |
| Canvas | One component whose surface goes to the worker, with the theme's colours and pointer events. For what components cannot draw |
| Tables, not ids | The plugin names a role and the fields it needs. Installing links each role to a section of the person, or offers a new one with those fields. The code sees roles and its own field names |
| Calls | `rows`, `write`, `print`, `close`. The code learns its tables, their decimals and its theme when it starts |
| Who decides | `plugin_open` answers with a handle that the host keeps for one window: project, plugin, version, real or trial. `plugin_call` takes only the handle. It ends with the window, an update or a removal |
| Reading | Only rows of a linked section and only the fields named. A linked row gives its id and title if its role is named too. An error never carries a row or a name that was not asked for |
| Writing | Add, set and increase, on named fields of roles with `Write`. The section of each row is read in the same transaction as the write. No removal in this version. Keys and row ids belong to the plugin's own space. Values pass the checks of ADR 0173. A `file` field is refused |
| Undo | The last 200 changes of each author are kept, so a plugin cannot push out the person's. A plugin's changes are undone from the section, like an agent's |
| Limits | 256 KB of code, 2,000 components a screen, 100 operations a write, 20 writes and 60 reads in 10 s, one screen a frame. Over a limit it is stopped, with Reopen |
| Author | `Author::Plugin(id)`, a type, not a name, so none passes as the person. An agent reads its text as data from outside |
| Install | Only the person, never an agent, in any mode. The sheet says what it reads and what it changes, by the names of the person's sections |
| Another version | Same id and the same source, else it is another plugin. If it asks for more, it asks again and the one before stays until then. Going back also takes back what the later one was allowed |
| Trial | A draft works on a copy of the rows in memory. Nothing it writes is kept |
| A section that is gone or lost a field | The plugin does not start and says which, with one button: choose another, or add the field |
| Printing | It describes a page with the same components. ARK prints it. ARK's own print window has the person's last word |
| Another computer | A plugin belongs to a project and lives on that project's computer, which checks every call. The window sends it there like `folder_sections`. While that computer is away it shows the last rows, dimmed, and takes no change. A joined computer or a hub that is not the person's own is refused |
| iPhone | The same description, drawn with native components. The code runs only after Apple's rules are read |

## Consequences

- One wall for the web and Desktop. No web view of its own, no navigation rule and no message
  between frames: the code never holds a window.
- Less freedom than a page. A plugin that needs a component ARK lacks waits for it, or uses the
  canvas, which a screen reader cannot read.
- A plugin can still show something false inside its screen, so ARK draws its name around it and
  never an approval inside.
- Hidden channels between things on one machine (timing, load) are not covered.
- The hostile test runs in the page tests, in WebKit and Chromium, with a control that shows that
  its detectors work.

## Rejected

| Option | Why |
|---|---|
| The plugin's own page, in frames | Measured above. The open ways are the browser's, not ours to close |
| A web view of its own on Desktop | A second wall to keep, and none for the web |
| A code sandbox compiled to WebAssembly | A dependency and slower code for a wall the worker already gives. It stays possible: the plugin sees only the port |
