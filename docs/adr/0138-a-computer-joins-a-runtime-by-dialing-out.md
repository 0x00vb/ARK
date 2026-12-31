# 0138. A computer joins a runtime by dialing out to it

Status: Accepted. Date: 2026-11-28. Builds on 0016, 0052. Amended 2026-11-30 (the hub token).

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
SSH (0016: a token is the runtime's owner). Amended 2026-11-30: it gets a hub token, which opens
only what a hub does (below). The person grants it on that computer, after a
question naming the runtime. A computer gets no power on the runtime: its credential opens only
the dial, and the runtime only ever opens streams toward it.

## Check

`crates/ark-ui/tests/hub.rs`: `a_computer_dials_out_and_the_hub_calls_it` (join, dial, the
link's `hello` comes from the computer); `a_computer_credential_reaches_only_the_dial` (every
route refuses it); `a_code_works_once_and_wrong_codes_end_open_ones`;
`removing_a_computer_revokes_the_hubs_token_there` (online and offline). `dial.rs` unit tests:
frames, a slow stream does not stall another, a closed stream ends at both sides, silence ends
the connection.

## Amendment (2026-11-30): the hub token

A runtime that holds an owner token of every computer that joined it is one copy, backup or
bug away from owner power over all of them, and that runtime may run on someone else's
machine. So a computer gives the runtime it joins a token that opens only what a hub does.

| Part | Decision |
|---|---|
| Token | `ark_ui::dial::join` makes a hub token (`Tokens::create_hub`: `arkh_` and 64 hex), not an owner token, and sends it as `token` in `POST /hub/v1/join`. It is kept hashed in its own array (`hub_tokens`) that only `Tokens::check_hub` reads: `check`, `info` and the owner and external-client checks never see it. An older binary ignores the array and refuses the hub; it never reads the token as an owner's |
| Join | The runtime refuses a `token` without the hub token's shape: 400 `{"error":"Update ARK on this computer"}`, before the code is traded, so the code stays usable. The shape is the check: the computer makes its own token, and a computer that lied would only give the hub more power over itself |
| What it opens | On `/rpc`, the calls of `hub_scope::CALLS`: `hello` (its `tz` is dropped), `attention`, `approve`, `attention_open`, `attention_clear`, `links::HUB_CALLS`, the chat calls a runtime makes on a chat it holds (`held::CHAT_CALLS`) without `chat_new`, `chat_setup`, `chat_key`, `chat_worker_setup`, the project Terminal calls and `copy_*`. `chat_resource` takes chat authority, the project kind and the operations of `hub_scope::RESOURCE_OPS` (state, agents, conversations, a person's chat turn with a request id, task reads, cancel, graph, board, an agent's folder read). Also `GET /events` without Terminal bytes (`term`) and app events (`ext`), and the two `client/v1` reads of ADR 0139 (`links::client_read_allowed`). Nothing else: no page, session, upload, file, Terminal, settings, permission mode, tools, sign-ins, keys, tokens, schedules, automations, grants, skills, agent create or end |
| A window that joined | The hub reaches it with the same token and the same limits |
| Not open, so not done through a hub | Placing an agent on a joined computer, a project copy to it, a new chat there outside an agent (`chat_new`) |
| Approval rules | A turn the hub sends runs under this computer's own rules, as a turn typed here. `chat_send` with `execution_mode` is refused; `chat_execution_mode` and every setting are not open |
| Approvals across the hub | Yes, by id, once or no: `approve` and `chat_approve` answer questions this computer raised, in its own lists, with `allow_once` or `deny`. `allow_session` and `allow_always` are refused: they would widen this computer's rules. `attention_answer`, `attention_open` or `attention_clear` naming another runtime, an `approve` of a question a chat held elsewhere asks, and a dictation for another computer are refused: only what this computer raised crosses |
| Named codes | `Tokens::computer_code_for` makes a code for a name (and the ARK Account it is for, ADR 0149); the computer gets that name whatever it sends. `ark_ui::computers::invite(store, name)` is that code for an app's command on the runtime's store (it prints the `XXXX-XXXX` line). `ark_ui::computers::remove_joined(store, id)` ends a computer's credential from such a command; the serving runtime forgets that computer within about 3 s as if the person removed it (it signs itself out there when it answers, else at its next dial). Removing an unknown or removed id is not an error |
| Computers joined before | Keep the owner token they gave until they join again. A runtime of this version refuses only new joins with one |
| Downgrade | An older binary drops `hub_tokens` the first time it writes `access.json`. After the upgrade the hub hears 401 until the computer joins again |

Remaining risk: a compromised hub can start turns on a joined computer's agents, read its chats
and their events, and answer once the questions those turns raise. It is bounded by those agents' tools and
that computer's own rules, which it cannot change or widen. The join body carries the hub token
through whatever ends TLS in front of the hub (a tunnel); the token is hub scoped and a new one
replaces it at every join. A person who wants none of this leaves the hub (`dial::leave`), which
revokes the token.

Check: `crates/ark-ui/tests/hub.rs` `a_hub_refuses_a_join_that_offers_anything_but_a_hub_token`,
`a_hub_token_opens_the_hubs_calls_and_nothing_an_owner_has`,
`an_apps_command_invites_and_removes_a_computer_on_the_hubs_store`; `hub_scope.rs` unit tests;
`access.rs` `a_hub_token_is_read_only_by_check_hub`.

## Amendment (2026-12-03): open everywhere

The owner chose that the same account sees and edits an agent's Files, Terminal and Browser from
any device while its computer is joined. `hub_scope::resource_allowed` now takes, with chat
authority on a chat this computer anchors for the hub (`hub_anchor`, and the reference names that
chat), these operations: file (read, list, write, edit, restore, upload), terminal (open, read,
input, resize, close), process (list, output), browser (every operation of the agent's browser
view), and an agent's artifact and picture. Screen capture (`ComputerPicture`), `ProcessStop`,
extensions and invocations stay refused. Project operations keep the list above. The hub hears
Terminal, process and file events of its anchors only. A hub that opens the Terminal of an
anchored project gets the same project Terminal the person has, scrollback included (one Terminal
on every device); Terminals of projects the hub does not anchor, and every app event, never reach
it. Leave drops what the hub subscribed to. A member (0147) gets the same through the hub and hears only the
Terminals it opened. A mirror project's Terminal opens on its computer through the anchor, never
as a copy. A Terminal or browser the hub opened closes when this computer leaves (a shell the
person already had stays). The computer's `hello` lists `opens`; the page says "Update ARK on
`<name>` to open its files" for a computer without it.

Remaining risk, replacing the paragraph above: a compromised hub has a shell as the person on
every joined computer, reads and writes the files of its agents' projects, and drives the
agent's browser, while joined. A compromised member has the same on the other joined computers.
The computer's own rules still hold: paths stay in the project folder, settings, permissions and
sign-ins stay closed, a step is allowed once or not at all, and no runtime secret reaches the
shell (ADR 0148). Leave ends it.
