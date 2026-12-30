# 0147. A joined computer shows the team through its dial

Status: Accepted. Date: 2026-11-30. Amends 0138, 0139, 0140.

## Context

A computer that joined a runtime (0138) shows only its own agents. The runtime's page and the
phone show every computer's agents (0139), and a joined computer reaches other computers only
through a hand-off during a turn the runtime started (0140). The owner wants the team in the
window of each joined Mac: the cloud agents and the other computers' agents, next to its own.

The runtime may sit behind a proxy that serves no page and refuses a WebView's `Origin`, so the
window cannot just open the runtime's page. The computer already holds a WebSocket to the
runtime.

## Decision

| Part | Decision |
|---|---|
| Dial version 2 | A computer asks with `ark-dial: 1` as before. A runtime that lets the computer open streams answers `ark-dial: 2` in its 101. Only then does the computer open streams. The runtime's stream ids are even, the computer's odd. A version 1 side on either end keeps 0138 exactly: the computer never opens, the runtime never expects it. The proxy passes `ark-dial` and the frames through unchanged |
| Cap | At most 32 streams the computer opened are open at once (`dial::MEMBER_STREAMS`). The 33rd is closed. An id of the wrong parity or one used twice ends the dial |
| Member scope | A stream the computer opens is served as a member of that dial's computer id, never by a token the stream sends. `serve::member_request` answers only `POST /rpc` and `GET /events` (at most 4 event streams per computer, apart from the places of the page and the phones); every other route is 404 for it. `member_scope::CALLS`: `hello`, `attention`, `hub_agents`, `chat_resource`, `approve`. `chat_resource` takes the operations a hub may run on a computer (`hub_scope`), and `SubmitTask` only as a person's bounded turn. `approve` is once or no, by a kept question's id. Events: `attention`, `sessions`, `orch`, `resync` only |
| No new secret | The runtime makes no member token. The dial's computer id is the identity, and removing the computer (or its credential ending) ends the dial and refuses every later stream |
| The team as a place | The computer links the runtime as a place at a Unix socket of its own (`<short dir>/hub/<id>.sock`); each connection to it is a stream. It then reads the team with the same `hub_agents`, `adopt` and `mirror_op` as the runtime does for its computers (0139). The place is named "ARK Cloud" for an `aiark.dev` address, else by host |
| The listing | The runtime lists for a member: its own agents, and the mirrors of the other computers. Never the asking computer's own mirrors (by the dial's computer id, never a parameter), and `hub_agents` skips projects that are mirrors (`held::is_mirror`) on every runtime, so a mirror never comes back |
| Sends | A send from a computer to another computer's agent goes computer, runtime, other computer. The request id the first computer made stays. The runtime remembers its answer per request, and the other computer drops a repeat (once per request id, as in 0139), so a retry runs once |
| Answers | A joined computer may answer a question waiting for the person, once or no, here or on another joined computer (the runtime forwards under its hub scope, 0138). Never a question raised by work that same computer started: the runtime records the task of each send a member makes and the work handed on from it, follows a local task's parent and continuation up to such a record, and, for a question on another computer, refuses when that computer's member sent a turn to the same agent within a day (the subtask cannot be followed there). The refusal says to use another device |
| Credential | The dial credential leaves `hub.json` for the app's `Secrets` (Keychain on Desktop, `FileSecrets` on a server). A `hub.json` of an older version moves its credential there on the first read. `dial::join`, `leave` and `membership` take the secrets, which is a breaking change |
| Starts without a restart | The window runs the dial loop once a membership exists, also one made after it opened (a sign-in), and reads it every 2 s. Redial waits 1, 2, 4, 8, then 15 s at most (it was 60 s). Links back off to 15 s too |
| Fallback | The window never switches page. When the runtime does not answer the team's agents are dimmed ("ARK Cloud is not answering") and the computer's own agents work. The next listing after the dial returns restores them |
| One list | `computers` answers `account_hub` while a listener with an account pairing serves the host. The page then does not list the computers a second time (Settings › Account does). A signed-in Mac without a team shows its own list |
| Untrusted words | Project names, titles, descriptions, previews and attention text a computer or the team sends are one line (control and direction characters become spaces) and capped when kept (80, 80, 300, 200, and 200 to 300 for attention items; 200 projects and agents per listing) and again in the sidebar (60 and 120), always as text. An agent's name is its id and is not changed |

## Rejected

| Option | Why not |
|---|---|
| The window opens the runtime's page (a remote window) | The proxy refuses a WebView's `Origin`, serves no page, and a visit needs an owner token the proxy would carry |
| A page on the account's web app inside the window | A second sign-in in the WebView, no Settings › Account on a foreign page |
| A member token made at join | A new secret on disk with nothing to bind it to the dial. The dial's own identity does the job and ends with it |
| Version 2 in the request header | A version 1 runtime answers 426 to anything but `1`. The answer's header costs nothing to old runtimes |

## Remaining risk

A computer that is compromised can do what the phone can, bounded by each place's rules: start
turns on the cloud agents and on other computers' agents, read their tasks and conversations
through the allowed operations, and answer the questions of work it did not start, once. It
cannot change a runtime's settings, tools, sign-ins or tokens, open a Terminal, read files, or
make or end agents.

| Not covered | Why |
|---|---|
| A question on another computer from a subtask of a turn the member started, for an agent the member never sent to | It cannot be linked to the turn. The member could make the other computer's agent delegate only by sending to that agent, which blocks it for a day |
| A local agent on the computer that reads the unix socket of its own dial | The socket is 0600 in a folder 0700, so only that user. A local agent with a shell is that user, and can send as the person's computer, as it can already start any local turn. It cannot read the credential (Secrets) |
| A member that waits a day after its last send to an agent | The block ends; its questions are then answerable again. The turn is long over by then |
| `ark-dial: 2` through a proxy that rewrites headers | The hub's proxy is documented to pass it. If it did not, every computer stays on version 1 and shows no team; nothing else changes |

## Check

`dial.rs`: `a_computer_opens_streams_the_runtime_serves_and_the_33rd_is_refused`,
`a_computer_that_opens_the_runtimes_ids_or_one_twice_is_cut_off`,
`a_computer_opens_streams_only_when_the_runtime_answers_two`,
`the_runtime_answers_two_and_the_computer_reads_it`,
`the_wait_before_a_redial_stops_growing_at_fifteen_seconds`,
`a_join_after_start_starts_the_dial_without_a_restart`. `member_scope.rs`: a refusal for each
class. `tests/hub.rs`: `a_joined_computer_lists_the_team_without_a_restart_and_its_own_agents_once`,
`a_send_through_the_hub_runs_once_on_the_other_computer_and_in_the_cloud`,
`a_stream_a_computer_opens_is_a_member_of_the_hub_and_nothing_more`,
`a_computer_answers_the_teams_questions_but_not_those_of_its_own_turns`,
`after_leave_or_remove_the_team_is_gone_and_streams_are_refused`,
`the_dial_credential_is_kept_in_secrets_and_leaves_hub_json`,
`the_page_hides_its_computers_only_when_the_account_lists_them`. Page: `text.test.mjs`,
`computers-account-hub.test.mjs`, and a team row in `agent-sidebar.test.mjs`.
Not proven here: the WebSocket through the proxy, two real Macs, a hub restart.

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

## Amendment (2026-12-29): a message while the agent works

The message box sends `message_agent` while an agent works. It does not cross (ADR 0170: no
request id, so a repeat could run twice), so on an agent of the team it answered "That operation
is not open to a computer that joined".

| Part | Decision |
|---|---|
| The window | For a chat held on another computer it sends the words as `submit_task` with the same `thread` and `context`, and answers `delivered: false` ("Saved for `<name>`'s next task"). The agent takes it after the work in progress. A send that fails answers its error |
| A repeat | `message_agent` takes an optional `request_id`, as `submit_task` does. The window reuses it when the person sends the same words again, so a lost reply does not run them twice. Without one (an older window) each send gets a new id. A local message ignores it |
| Whose turn | A crossed message is the person's turn, as any `submit_task` of theirs (`remember_turn`, ADR 0140) |
| Scope | Unchanged. `message_agent` stays refused to a member and to a hub, so another computer's words still never join a turn that may use the Vault (ADR 0179) |

The rest of a chat (graph, schedules, a task and its calls, Recent chats, resume) crosses under
ADR 0170.

Check: `tests/hub.rs` `the_chat_of_a_team_agent_works_from_the_window_as_a_local_one`, through a
real dial, on a cloud agent and on another computer's. It fails without this amendment at
`message_agent`. Not proven here: a real Desktop against aiark.dev.
