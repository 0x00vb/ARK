# 0138. A computer joins a runtime by dialing out to it

Status: Accepted. Date: 2026-11-28. Builds on 0016, 0052.

## Context

The owner wants the chats and agents of every computer they own (a MacBook, a personal server,
this Mac) on every device, through one always-on runtime. That runtime may sit where it cannot
reach the computers: behind a tunnel, with no route to private addresses, while the computers
sit behind routers. Links today are dialed by the runtime that holds them: over SSH (0052) or to
a public address. Neither reaches a laptop behind NAT.

## Decision

| Part | Decision |
|---|---|
| Direction | The computer opens one WebSocket to the runtime it joined (`GET /hub/v1/dial`, header `ark-dial: 1`). The runtime's calls to it travel inside |
| Byte tunnel | Each connection the runtime makes to `unix:<private dir>/dial/<id>.sock` (0600, folder 0700) is one stream; on the computer each stream is a connection into its own server, checked with its own saved tokens. Links, held chats, placed agents, resources and copies are unchanged (they already run over `unix:` links) |
| Frames | `[kind u8][stream u32 BE][payload]`: OPEN, DATA (at most 64 KiB), CLOSE, CREDIT. Only the runtime opens streams. 256 KiB of credit per stream each way, so one slow stream never stalls the others. Ping every 15 s, 40 s of silence ends the connection. An unknown frame ends it |
| Code | Settings › Computers, "Add with a command": a one-time code, ten minutes, in a line the app supplies (`ArkUi::join_command`, with `{url}` and `{code}`). Wrong codes count with every other typed code: five in ten minutes end every open code |
| Join | `ark_ui::dial::join` posts `/hub/v1/join {code, name, token}`. `token` is a new owner token the computer made for this runtime in its own `access.json`. The runtime keeps it in the app's `Secrets`, as SSH links keep theirs, and answers `{computer, credential, name}`. The computer keeps the answer in `<store>/hub.json` (0600, the protection `FileSecrets` has there). The app's command asks the person first, naming the runtime (ARK Desktop: `ark-desktop join URL CODE`, "Join `<host>`? `<host>` will run agents on this computer. [y/N]", Desktop ADR 0028) |
| Credential | Kept hashed in its own array (`computer_tokens`) that only `Tokens::check_computer` reads. It opens `/hub/v1/dial` and `/hub/v1/reach` (ADR 0140) and nothing else, by construction |
| Connections | A carried dial gives its place among the listener's connections back (a dial lasts hours; the limit is for requests) |
| Half-close | A stream closes both ways at once: HTTP over the link never half-closes |
| Remove | The runtime asks the computer to sign it out (`hub_leave` in `links::HUB_CALLS`), then revokes the credential (kept as revoked) and forgets the token, the link and its chats. A computer removed while offline hears `401 {"error":"removed"}` at its next dial and revokes the token itself. An unknown credential (`"unknown"`, a runtime restored from an old copy) changes nothing on the computer; it keeps trying |
| Leave | `ark_ui::dial::leave` (Desktop: `ark-desktop join --leave`) revokes the token and deletes `hub.json`. The runtime shows the computer as not answering until the person removes it there |
| Flow | Each side may have at most 256 KiB queued per stream; a peer that sends past its credit breaks the protocol and the connection ends |
| Where | `ark-ui` `dial.rs` (frames, tunnel, join, the computer's loop), `access.rs`, `computers.rs`, `serve.rs`. No product, address or vendor named |
| A window that joined | It dials too: at start it runs the same accept loop as a server, on a loopback port that takes only its saved tokens, so the dial's streams reach its runtime |
| Not offered | A runtime on Windows taking dials (no Unix sockets there); a Windows computer can join one |

## Rejected

| Option | Why not |
|---|---|
| A message relay (each call and event as JSON over the socket) | A second transport inside `Client` and `Links`; every call path and copy touched |
| `ssh -R` from the computer | Needs an account on the runtime's host |
| A VPN inside the runtime's container | Breaks the egress rule of the person's runtime (ark-cloud ADR 0025) |

## Security

A joined runtime has owner power on the computer: the same as a runtime that linked it over
SSH (0016: a token is the runtime's owner). The person grants it on that computer, after a
question naming the runtime. A computer gets no power on the runtime: its credential opens only
the dial, and the runtime only ever opens streams toward it.

## Check

`crates/ark-ui/tests/hub.rs`: `a_computer_dials_out_and_the_hub_calls_it` (join, dial, the
link's `hello` comes from the computer); `a_computer_credential_reaches_only_the_dial` (every
route refuses it); `a_code_works_once_and_wrong_codes_end_open_ones`;
`removing_a_computer_revokes_the_hubs_token_there` (online and offline). `dial.rs` unit tests:
frames, a slow stream does not stall another, a closed stream ends at both sides, silence ends
the connection.
