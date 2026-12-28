# ADR 0173: Sections are data, and only the person changes their shape

- Status: accepted (owner, 2026-12-28)
- Plan: `board/evidence/sections-20261228/PLAN.md` in the workspace repo

## Context

People want to keep their own things in ARK (a list with its own fields) and have ARK shape it for
them. Generated code would give each list its own look, its own bugs and its own storage.

## Decision

| Decision | Detail |
|---|---|
| A section is data | `ark_core::section`: a title, fields of six kinds, a list or board view. No code, no colour, no markup |
| One set of rules | `section::apply` changes a shape and `Section::write` changes a row, for the person, an agent and an app |
| An agent offers, the person saves | `sections.offer` stores an offer that changes nothing. Save, discard and undo exist only in the window's `folder_sections` call |
| Values are typed | Amounts are integers in minor units, numbers have four exact decimals, dates and options are checked. A model writes plain words and `Field::read` turns them into values |
| Nothing is lost by a change | A removed field or option stays, marked. Undo marks what was added since, instead of dropping it |
| Rows change in batches | All or none, once per key. A batch keeps the rows as they were, and undo puts those values back under a new revision. It is refused when a later batch that still stands changed one of the same rows |
| A row's id is never used again | It is the key of the batch that added it, `-` and a number, and a key runs once. An old screen or an old undo cannot reach another row |
| Existing records | Six kinds in the scoped record store, their ids under the project's. No new table; one index, over rows |
| No business names in ARK | Templates belong to the app |
| Loaded when needed | `TurnTools::on_demand`: the capability index names the four actions, and the model loads the one it needs |

## Consequences

- A theme or component change reaches every section, because a section has no look to update.
- A section cannot draw a new kind of screen. That is a plugin's job, over the same rows.
- `sections.write` is not `auto_eligible`: a run with nobody to ask does not write.
- Row text comes from outside. It reaches a model only as a tool result.
- The last 200 batches of a project can be undone. Every batch leaves its key and a digest for
  ever: sent again it changes nothing, and it is refused if it was undone, however late.
- A row has at most 64 KiB, and a batch at most 1 MiB with the rows it keeps for its undo.
- With 40 sections of 10,000 rows (debug build, one Mac): a write 2 ms, a page 3 ms, a search of
  a whole section 88 ms. Removing rows reads each section that links to theirs, once a batch.
- A row or a section that others link to cannot be removed. Nothing points at what is gone.
- Each request that can use sections carries one more line in the capability index (about 23
  tokens in the simulated benchmark). The schemas are loaded on demand: offered directly they
  cost about 800 tokens a request in the person's chat.

## Tests

`ark-core` `section::tests`, `crates/ark-store/tests/sections.rs`, `crates/ark-ui/tests/sections.rs`.
