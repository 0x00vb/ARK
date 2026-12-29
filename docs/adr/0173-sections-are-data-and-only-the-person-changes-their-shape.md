# ADR 0173: Sections are data, and only the person changes their shape

- Status: accepted (owner, 2026-12-28)
- Plan: `board/evidence/sections-20261228/PLAN.md` in the workspace repo

## Context

People want to keep their own things in ARK (a list with its own fields) and have ARK shape it for
them. Generated code would give each list its own look, its own bugs and its own storage.

## Decision

| Decision | Detail |
|---|---|
| A section is data | `ark_core::section`: a title, fields of seven kinds, a list or board view. No code, no colour, no markup |
| One set of rules | `section::apply` changes a shape and `Section::write` changes a row, for the person, an agent and an app |
| An agent offers, the person saves | `sections.offer` stores an offer that changes nothing. Save, discard and undo exist only in the window's `folder_sections` call |
| A new section comes with its rows | `Proposal::New` holds the rows the person already gave. The offer shows them, one Save keeps the shape and the rows, and Undo right after takes both back. It is refused once a row was written; after another change of the shape it takes back that change. An agent that offers the same name again replaces its offer and keeps its link |
| A field adds up when it is told to | `total` on a number or an amount, off by default: a sum of sales means something, a sum of prices does not. The person changes it in the section's menu, an agent offers it |
| An answer opens the section | `sections.offer` and `sections.write` answer with `[title](ark:section/<id>)`, for the agent to put in its reply |
| Values are typed | Amounts are integers in minor units, numbers have four exact decimals, dates and options are checked. A model writes plain words and `Field::read` turns them into values |
| Nothing is lost by a change | A removed field or option stays, marked. Undo marks what was added since, instead of dropping it |
| Rows change in batches | All or none, once per key. A batch keeps the rows as they were, and undo puts those values back under a new revision. It is refused when a later batch that still stands changed one of the same rows |
| A row's id is never used again | It is the key of the batch that added it, `-` and a number, and a key runs once. An old screen or an old undo cannot reach another row |
| Existing records | Six kinds in the scoped record store, their ids under the project's. No new table; one index, over rows |
| No business names in ARK | Templates belong to the app |
| Read whole | A list, a search, a sort and their totals read every row of the section: one path, right for the most rows a section has (about 80 ms in a debug build) |
| A file is a path | A file field names a file of the project. It is added, opened and edited as any other, by the person or an agent; a section keeps no copy. The section checks the path's words; the project's file calls resolve it and refuse one that leaves the folder |
| Brought in after a look | The window call `preview` tells how it read each column, which ones it is not sure of, and the lines that do not fit. `import` takes the preview's digest and is refused when the table reads otherwise now. It then runs as one batch, with one undo |
| A cell keeps its type | `Cell` is written text, a number or a day. Only text is read by how its column writes it. A number from a workbook is rounded half up to what the field holds, because a computed price has more digits than there are cents, and the preview shows the result. A percentage and a code with zeros before it come in as they are seen. `ark-core` names no file format: `ark-files` turns a file into cells |
| The names of the columns | The first line, of the first 20 with something in them, that names most fields, from two up. Else the first with two cells, since a title has one. Lines are told by the number they have in the file |
| Several sheets | The first with something in it, and the person can pick another. Hidden sheets count. One sheet at a time |
| The same list again | A line changes the row that holds the same in one text field, and the preview shows both values. ARK picks the field only where no two rows and no two lines share a value; for the name, at least half of the lines must be there already. The person can pick another, or add every line. An empty cell takes nothing out. A value that is there twice, in the rows or in the lines, changes no row, and a line without one is left out: both are told by line. Accents and leading zeros count, case and spaces do not |
| How numbers are written and read | As in the country the computer that runs ARK is set to (`ark_os::region`, macOS and Windows), in Latin digits; elsewhere the browser's own. WebKit drops the country of the person's language, so "4.500" in Argentina was kept as four and a half. A server does not say its country. A phone or browser elsewhere reads numbers as the computer that serves the page |
| Names of columns | ARK knows words any list has (name, code, date, amount), in six languages. Words of one trade come with the field (`Field::also`, at most 20), from the app that brings it |
| Removed, not deleted | A removed section keeps its rows out of sight. Undo brings all of it back, without links to rows that went meanwhile. It is refused while a section it links to is out of sight |
| From any computer | Sections cross between the person's computers as tasks and notes do (ADR 0170), for a chat that computer anchors. One operation, `Sections`, carries the same `op` and `input` |
| List or board | How a person looks at a section is kept in their window. It is not a change of its shape |
| Loaded when needed | `TurnTools::on_demand`: the capability index names the four actions and says when a list is a section and when it is a file. The model loads the one it needs |

## Consequences

- A theme or component change reaches every section, because a section has no look to update.
- A section cannot draw a new kind of screen. That is a plugin's job, over the same rows.
- `sections.write` is not `auto_eligible`: a run with nobody to ask does not write.
- Row text comes from outside. It reaches a model only as a tool result.
- The last 200 batches of a project can be undone. Every batch leaves its key and a digest for
  ever: sent again it changes nothing, and it is refused if it was undone, however late.
- A row has at most 64 KiB, and a batch at most 1 MiB with the rows it keeps for its undo.
- With 40 sections of 10,000 rows (debug build, one Mac): a write 2 ms, a page or a search
  80 to 90 ms. Removing rows reads each section that links to theirs, once a batch.
- A row or a section that others link to cannot be removed. Nothing points at what is gone.
- Each request that can use sections carries one more line in the capability index (about 23
  tokens in the simulated benchmark). The schemas are loaded on demand: offered directly they
  cost about 800 tokens a request in the person's chat.

## Amendment: a chart of a section (2026-12-28)

| Part | Decision |
|---|---|
| Where it is worked out | In the store, over every row the search finds. The page has 200 rows, so it never adds up |
| A group | `Part`: days from and to, one option or linked row, all but some, or nothing there. The same value finds its rows (`Search::part`), so a mark and its list cannot disagree. The total comes with the groups, from one reading |
| Sums | Only of a field whose total is on. The groups add up to the total of the same search |
| Limits | 60 dates, then the step grows; past 60 years the oldest are one. 12 options or rows, the rest are one |
| Drawing | `chart.js`, for a workbook, a section and a plugin. A section draws one series, in the accent, so it reads in every theme |
| Kept | Nothing in the store. What the person last picked stays in that window |

## Tests

`ark-core` `section::tests`, `crates/ark-store/tests/sections.rs` and `section_groups.rs`, `crates/ark-ui/tests/sections.rs`,
`crates/ark-ui/tests/hub.rs` `the_persons_work_on_the_team_is_done_from_any_window`, and the page
scenario `a_section_is_kept_and_changed_by_the_person`.

## Amendment: up to 10 files in a field (2026-12-29)

| Part | Decision |
|---|---|
| How many | A file field holds up to 10 files, in order (`MAX_FILES`). There is no setting for it |
| Stored | One file is stored as before, a text. Several are a list of texts |
| As text | Export, import and an agent's read and write carry one path a line. A path with a line break is refused |
| Old versions | An older ARK reads a row with one file as before. It cannot read a list with a row with several files: it has to be updated, and a window that asks such a computer is told to update ARK on it |
| Two windows | The two changes are merged: what either added stays, what either took out goes, and the other window's order wins. Over 10 together, the last ones are left out and the person is told how many |
| A save that got no answer | What the person did stays on the screen and is sent again. A draft kept by an older window holds one path as text and is read as one file |
