# ADR 0176: Documents are looked for, not kept

- Status: accepted (2026-12-28). Extends ADR 0124, 0170 and 0173.
- Design: `board/evidence/sections-20261228/DESIGN-DOCUMENTS.md` in the workspace repo

## Context

A document an agent wrote was found only through the chat that wrote it, or by walking folders.
Sections, notes and documents a person uses every day also had no place at hand.

## Decision

| Point | Rule |
|---|---|
| No index | `folder_documents` walks the project's folder and the own folder of each of its agents when it is asked. Nothing is stored, so nothing can be stale |
| Limits | 20,000 entries, 12 levels, one second for all folders together, the nearest first. `whole` says when a limit was met. Of the person's home folder only its own files |
| What counts | Documents, sheets and PDFs. Markdown only outside a repository, where it is not a program's source |
| Links | Not followed: a link inside a folder shows nothing from outside it |
| Opening | Each document names the chat that opens it, so opening passes the same checks as from that chat (ADR 0124). A project where only agents have chats gets one with no turn, which no list shows |
| Other computers | The same call with `place`, answered by that computer (ADR 0170). A computer of the team could already list and open these files one by one, so it gets no new reach |
| No answer | Nothing found and a computer silent reads "Not everything answered" with Look again, never "No documents yet" |
| The sidebar's own rows | What the person keeps there, and its order, is a preference of that browser for one runtime (`kept.js`), like an agent's pin. A section is shown until it is hidden. One that waits for an answer always shows |
| Search | `ark_os::text::plain` compares words without case or accents, for documents and for rows of sections |

## Consequences

- A very large folder may hide old or deep documents until the person searches; a search has the
  same limits, so it can miss them too.
- The rows of the sidebar do not travel between a person's devices.
