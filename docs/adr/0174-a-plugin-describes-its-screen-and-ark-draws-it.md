# ADR 0174: A plugin describes its screen, and ARK draws it

- Status: proposed (2026-12-28), third version. Amends ADR 0069 and 0084, which allow no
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
struct Plugin { id, name, icon, version, source, tables: Vec<Table>, code: String }
struct Table { role, title, access: Access, fields: Vec<Need> }
struct Need { name, label, kind: NeedKind }   // the kinds of ADR 0173, a link names a role
enum Access { Read, Write }
type Links = BTreeMap<Role, Bound>;
struct Bound { section: SectionId, fields: BTreeMap<Name, FieldId>, options: BTreeMap<Name, BTreeMap<Name, OptionId>> }
```

### The wall

| Point | Rule |
|---|---|
| Where it runs | A `srcdoc` frame with `sandbox allow-scripts` and its own policy in it (`default-src 'none'`, its start script, `worker-src blob:`) starts the worker from the code as text. It needs no route, and it holds in an app that sends no policy, as Desktop does |
| Both layers | The policy, and the host's first lines, which delete every name the browser gives a worker but a short list. Measured alone, the policy lets nothing out. The names alone let `import()` out. Functions the code declares exist before those lines run, so they take nothing by name, and the code runs in a function of its own |
| What it says | The frame wraps each message, so the code cannot speak for the frame. More than 200 messages or 1 MB in a second ends it. The page checks each against a closed schema |
| Stopping | From the frame, by ending the worker. The page never waits for the code |

### The screen

| Point | Rule |
|---|---|
| Components | `column`, `row`, `text`, `button`, `field`, `choice`, `list`, `total`, and since the charts of sections `chart` (columns, bars or a line, at most 4 series; the drawing is the one of a section and a workbook). Each has a key. An unknown one draws nothing. Text is text: no HTML, no address. No password field and no autofill |
| Open a list | A property of a `button`: the role of one of its tables. The person's press shows that list, never another, and the code does not hear it |
| Typing | A `field` tells the code each value that can be read while it is typed (`on: "typing"`), and `change` when it is left. It was opt-in (`live`): in live runs a model left it out, and the main button stayed off until the person left the last field |
| Values without a kind | `"Ana"` is read as `{ text: "Ana" }` where the part says its kind. What is not of that kind is still refused, and the refusal names the part |
| A value put in a value | `{ text: { text: "Ana" } }` is written as `{ text: "Ana" }`, where the code runs (`plugin-live.js`), before it is sent. The store takes only whole values. In live runs a model wrapped what a field had said, and every write was refused. A plain word or date takes the kind of its field, so `"Ana"` is `{ text: "Ana" }`; an amount or a number does not, as 45 may be cents or not |
| A list it reads that is not there | The offer stands, and its answer tells the agent the lists the person has. In a live run a model asked for `Cosas` beside `Things`, and the screen opened empty |
| A row without its name | A new row whose code leaves out the first field is called as the `add` is named, else as its table, when the plugin may write that field. A name another op of the write links to is a word of the code, and is not used. So a missing name is no longer refused there, "Ask to fix it" does not show for it, and rows may share a name: keeping what the person did comes first. The guide does not say so: code should give the name. The first text field of a table and of the section it is linked to are the same one, whatever each calls it. What a person did was lost for the lack of a name |
| Print | A property of a `button`: what goes on the paper, described with `column`, `row`, `text`, `list` and `total`. The person's press opens the system's print window, so code never opens it by itself, and it does not hear the press |
| Events | `press`, `change`, `enter`, each with the component's key and its typed value. A scanner types and ends with Enter, so it is a `field` that keeps the focus |
| Focus | Drawn again by key, so typing and focus stay. Focus does not leave the plugin by a redraw |
| Money and dates | Typed values, written and read by the same code as sections |
| Frame around it | ARK draws the plugin's name and its menu. Never an approval inside |
| Look | ARK's components and theme |

### Its data

| Point | Rule |
|---|---|
| Linking | Two tables of a plugin are never the same section. Installing links each role to a section of the person and each needed field to a field of the same kind. What is missing (a section, a field, an option) is made with the plugin, all or nothing, and the sheet says so before. A section is suggested only when it has the table's name or every field. The code sees its own names only |
| Calls | `rows` (by role: exact value of a field, search, sort, page), `write`, `keep` |
| Write | Add, set and increase, on the fields it named of roles with `Write`. No removal. The section of each row is read in the same transaction. A row added in a write has a name in it, so a line can link to its sale. A number field can ask for `next`: the highest plus one, given in the transaction, so two windows never give one sale number |
| Read | Only linked sections and named fields. Every row of a linked section is there; a field or an option it did not name is left out of it. An error carries only the field and the reason |
| Who decides | The host, on every call. `plugin_open` answers with a handle bound to project, plugin, version, and real or trial. It ends after an hour without a call, an update, a removal or another link. The links are checked again at every call, so a field that goes stops it there. The page then opens it again |
| Undo | What a plugin's write replaced is kept at least 30 days, apart from the person's last 200. At most 5,000 writes a day and 64 MB kept: past either it stops writing, it loses nothing. A row someone changed later is never undone over that change: the later one goes back first, whoever made it. "Changes" in its menu lists them, each with Undo, and one for all since a moment |
| Limits | 256 KB of code, 2,000 components, 100 operations a write, 20 writes and 60 reads in 10 s |
| Author | The row says which plugin wrote it (`Wrote::plugin`), a type apart from the name. Row ids and keys are made by the host. An agent reads its text as data from outside. A write to a `file` field is refused (amendment of 2026-12-29) |
| `keep` | Up to 64 KB for this window, given back when it starts again: a sale half done survives a reload. It is not storage |
| `print` | Only right after the person pressed something, one at a time. ARK prints that description alone, on the paper the person picks |

### The person

| Point | Rule |
|---|---|
| Install | Only the person, never an agent, in any mode. The sheet says what it reads and what it changes, by the names of the person's sections |
| Another version | Same id and same `source` (made here, or the package's publisher), else it is another plugin. Every version is accepted by the person. One that asks for more shows what is new. Going back also takes back what the later one was allowed |
| Trial | It works on a copy, in a temporary folder that goes when the person leaves the trial: the sections, and the newest 2,000 rows of each linked one. The sheet says when that is not all of them. Nothing it writes or keeps comes back |
| Made by an agent | On the person's own turn an agent may offer a plugin (`plugins.offer`, on demand, after `plugins.guide`), also in Plan mode, as a section: an offer changes nothing. ARK writes who made it as its `source`, so no agent offers a version of another's. The id comes from that and the name: the same name again is the next version |
| An offer | One for each plugin, the newest five of each maker in a project. The chat has a link to it. The person tries it, adds it, or leaves it; there is nothing to clean |
| It stops while tried | One line and Ask to fix it: the request is written in the chat it came from, unsent, with what the code said, at most 500 characters, quoted as data. ARK sends nothing by itself |
| A write only its code can mend is refused while tried (a name left out, a value of another kind) | It goes on, with one line and the same Ask to fix it: what was refused, and the names of what was sent, never the values. Another refusal (a row that changed, an amount too low) is the plugin's to say |
| A section or field that is gone | It does not start and says which, with one button to link again |

### Not in the first version

| What | When |
|---|---|
| Canvas | With the first engine, Charts, which is a component of ARK. A surface for free drawing needs limits of its own (size, and nothing that looks like ARK's own questions) |
| Pictures, so also a logo on the invoice | With `Files` |
| A project on another computer | The plugin says it opens there. The calls are the same, the handle across computers is not designed |
| iPhone | After Apple's rules are read. The description is drawn with native components |

## Consequences

- One wall for the web and Desktop: the code never holds a window. Desktop's window on a Mac ran the
  hostile test on 2026-12-31 (`plugin-wall-window.mjs`); its window on Windows has not.
- Memory without end can still close the tab in a browser.
- Less freedom than a page. A plugin that needs a component ARK lacks waits for it.
- A plugin can still show something false inside its screen, so ARK draws its name around it and
  never an approval inside.
- Hidden channels between things on one machine (timing, load) are not covered.
- The hostile test runs in the page tests in WebKit, with a control that shows that its detectors
  work (`plugin-wall.test.mjs`). It ran by hand in Chromium.

## Rejected

| Option | Why |
|---|---|
| The plugin's own page, in frames | Measured above. The open ways are the browser's, not ours to close |
| A web view of its own on Desktop | A second wall to keep, and none for the web |
| A code sandbox compiled to WebAssembly | A dependency and slower code for a wall the worker already gives. It stays possible: the plugin sees only the port |

## Amendment: tabs and changed versions (2026-12-29)

People could not come back from a list, and asked that any agent change a plugin for them.

| Part | Decision |
|---|---|
| Tabs | The page has the plugin's screen and a tab for each table that is not `hidden`, drawn by the section view inside the same frame. `home` names the first tab. A table's `tab` is said on its tab while its list is still called `title`, so an updated plugin reads in the person's language and their lists keep their names. Opening a list from the screen goes to its tab. The code keeps running meanwhile |
| Screen | `as: "tiles"` (list, choice), `step` (number column), `new` (button that opens a list), `side` also on a column alone. Same closed set, same checks, same wall |
| A changed one | `Plugin::from { source, version }` names the original. It has its own `source`, so no one still offers a version of another's: it is another author's plugin that keeps the id |
| What may replace what | Same id and same origin (`from.source`, else `source`). Only the person installs, and the sheet says it changes theirs |
| Going back | The version kept to go back to is the original, also after several changes. The original's next version may replace a changed one |
| Reading | `plugins.guide` gives an agent the code and tables of any plugin of the project, marked as data. It is read only on the person's own turn |
| Who writes `from` | ARK, from what is installed. An agent names the plugin, never the origin |
| Reading it all | Code comes in pages of 32 KB, never cut. A changed one of another's is refused until every page was read; one's own is refused if it was read in part |
| Waiting offers | One for each plugin: the newest of the same origin takes the place of the one that waits |
| Made from an older one | When `from.version` is not the version the person has, the sheet says so and they pick: replace theirs or keep it |

Not taken: a new id for each changed one (links, kept work, the sidebar row and links in chats would
all need to move and move back). Publishing changed versions is a proposal only
(`board/evidence/unattended-20261228/MARKETPLACE.md`).

## Amendment: files (2026-12-29)

| Part | Decision |
|---|---|
| What the code gets | A count for each file field of a row. Never a name, a path or bytes. `Opened::show` takes the values out before any search, sort or filter, and those are refused on a file field |
| Writing | The code cannot write a file field, not even empty it |
| Size | What a plugin is held to (a row, a write, its bytes a day) is measured without file values: running into a limit would tell it how long the paths are. The person's and the agents' writes count them |
| Who shows and changes them | ARK draws them (`files` part, list column of kind `file`) from calls the page makes with the handle. The person's change is their own batch, in their undo. In a trial they are only shown |
| Old versions | As in ADR 0173: an older ARK cannot read a list with a row with several files |

## Amendment: a calendar (2026-12-29)

| Part | Decision |
|---|---|
| What | A `calendar` part: a month of items the code gives (at most 500), drawn with the calendar of Plan. No week and no hours |
| Events | `range` once for each month shown, with its first and last day. `move` with the row and the new day, only when the part asks. The code writes the day, so a refused write leaves the item where it was |
| The person | Drag with a mouse; "Move to a day" in the item's menu by keyboard or long press. After a move to another month that month is shown. Undo shows the item's month, so the code has read its row, and sends the same event with the old day. It does nothing to an item that moved again |
| Month shown | Kept while the code draws something else |
| Menus in a list | A popover marked `data-holds-menus` (the day's list) stays open under the menu of one of its rows |

## Amendment: the side of a screen (2026-12-29)

| Part | Decision |
|---|---|
| `foot` | A column in the side column stays at its bottom, always in sight: the total and the main button |
| `brief` | What the side column holds, in a few words. On a narrow window it is a bar at the bottom that opens the column. Without it there is no bar |
| `amount` | A button may carry money, `{money, currency}`, drawn apart from its words. ARK writes it as it writes all money |
| `as` | A button may be `back` (an arrow with its words for a screen reader) or `quiet` |

With room, both sides scroll by themselves. An older ARK refuses a screen with these parts.
