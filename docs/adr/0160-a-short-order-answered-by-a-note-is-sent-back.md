# 0160. A short order answered by a note is sent back

Status: Accepted. Date: 2026-12-27. Amends 0127 (the note rule).

## Context

On 2026-12-25 the owner told a CEO agent on `claude:opus` "mergea y manda a prod" (4 words). The
turn made one model call, answered "Reviso el estado de git y las reglas de deploy antes de
mergear.", called no tool and ended. The owner had to type "y?".

The note rule of ADR 0127 sends back a one-line first reply only when the task is not trivial,
and `classify_trivial` calls any message of 14 words or fewer trivial. `announces_work` matches
English phrases only. So a short order in any language, answered with a note, ended the turn.

## Decision

| Part | Decision |
|---|---|
| Exempt | A short question (the person's words end in `?` or `？`) keeps a one-line answer, as before |
| Sent back | A short order whose first reply, with no call, reads as a sentence: starts with a letter, ends in `.`, `:` or `…`, at least 39 characters (the shortest note in the ADR 0051 run) |
| Kept | Below 39 characters ("pong", "Gumroad.", "Opened split view."), JSON, a call written as text: the answer |

`classify_trivial` still decides planning. It no longer stands in for "a quick question".

## Cost

One more model call when a short order gets a note-length sentence and no call. A one-word or
short answer costs nothing more. A first attempt with no length and shape floor sent back the
one-word answers of 4 orchestration and runtime test models and hung one that waits on a second
call.

## Not done

| Case | Why |
|---|---|
| A one-line claim with no call under 39 characters ("Opened split view.") is kept | A planned scan of the stored turns reports it (workspace `board/evidence/self-check-20261227/PLAN.md`) |
| An order written as a question ("¿me lo mandás a prod?") keeps the old exemption | Telling a polite order from a question needs words of each language; the punctuation rule stays language-neutral |
