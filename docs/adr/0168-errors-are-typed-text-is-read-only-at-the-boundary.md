# 0168. Errors are typed; text is read only at the boundary

Status: Accepted. Date: 2026-12-27.

## Context

A caller that wanted to know why a call to another runtime failed matched the error's words
("answered HTTP", "refused the access token"). A runtime that relayed those words in its own
error was taken for a runtime that did not answer, and a change in the words broke the caller
without a compile error.

## Decision

| Topic | Rule |
|---|---|
| `ark_client::Failure` | What `Client` returns when a call or stream gets no answer or an answer the caller must tell apart: `Unreachable`, `TokenRefused`, `Status`, `StreamClosed`, `UnknownMethod`, `FromInside`. `#[non_exhaustive]`. Its `Display` is the words people read |
| `ProtocolError::is_transport` | True only for an answer that was not the protocol's error envelope. A private flag set by ark-client, never the far runtime's `code` |
| Callers | `downcast_ref::<Failure>()` finds the kind through any `.context()`. Anything else is an answer: the runtime is there and said no |
| Links | `links::classify` maps a kind to a `Trouble`; a read that ran too long is the local `TimedOut`. A kind added later counts as not answering until `classify` says otherwise |

Words are read at two boundaries, nowhere else:

| Boundary | Reads |
|---|---|
| `Failure::said` in `ark-client/src/lib.rs` | The far runtime's own error text: its "unknown method" and "cannot drive ARK" words, and the words of another client it relayed, read back into the kind they were made from |
| `Job::reason` in `ark-reach/src/tunnel.rs` | `ssh` stderr |

## Hygiene

`scripts/hygiene.sh` rule 7 finds ark-client words and `"timed out"` matched anywhere else.
Rule 6 finds a link or tunnel state written outside its transition.

## Rejected

| Option | Why not |
|---|---|
| Keep matching text in each caller | The words are an interface nobody owns |
| Trust the `code` string of a far error | The far runtime picks it |
