# 0139. A runtime shows the agents of the computers that joined it

Status: Accepted. Date: 2026-11-28. Builds on 0138. Amends 0114 (one home) and 0111 (the phone). Amended 2026-11-30 (0147: a joined computer shows the team).

## Context

With 0138 a computer behind NAT joins the person's always-on runtime. The owner wants an agent
that runs on that computer on every device: the page the runtime serves, Desktop on it, and the
phone, while the agent keeps running on its computer. Placed agents (0114) are records of the
runtime that moved them, and the phone never listed them.

## Decision

| Part | Decision |
|---|---|
| Ask | A runtime asks each joined computer that answers `hub_agents {origin}` (in `links::HUB_CALLS`) when it lists agents, at most every 2 s; a listing meanwhile shows what is remembered. The computer answers its live agents per top project, each project's last answers, and one chat of its own per project (`hub_anchor`, made once) that anchors operations. Projects that are copies of the asking runtime's own (it placed those agents itself) are left out |
| Mirror | The runtime keeps a project per (computer store id, project there) (`held::mirror_project`; two computers with the same project name are two projects), a held chat on the anchor marked `mirror`, and a placed-agent record marked `mirror` per agent. Agents gone there are forgotten here; Remove forgets every mirror of that computer |
| One home (amends 0114) | A mirror's home is its computer. Nothing is spawned or ended here; `agent_move` of a mirror is refused unless it names its own computer. Ending it ends it there (as for any placed agent) |
| No copies | A mirror's files are opened in place on its computer, never copied: `place_changes` reports none, `place_bring` and `copy_send` refuse a mirror project, and its Files, Terminal and Browser go through the anchor (0138, amended 2026-12-03) |
| Page | `agents {all}` rows of placed agents carry `online` (the link answers) and `mirror`. The sidebar dims an agent whose computer does not answer (face 0.5, name in `--text-3`, 200 ms), with "`<computer>` is not answering" in its label. A question from such a computer keeps its mark; answering fails in words, as for any link that went down |
| Phone (amends 0111) | `GET /client/v1/agents` lists placed and mirrored agents with `place` and `online` (extra fields). For a mirror, its conversations and one chat are the computer's own `client/v1` answers, read with the link's token through `Links::client_read`, which lets through only `/client/v1/agents/{p}/{n}/conversations` and `/client/v1/chats/{id}`. `agent:<project>:<name>` names its own chat by either project. A computer that does not answer: 503 `computer_unavailable` |
| Phone writes | `chat.send` and `agent.conversation.start` for a mirror run as resource operations on the anchor (`SubmitTask` with a request id made from the mutation's id, `AgentConversationStart`), so the receipt stays here and a retried send runs nothing twice. A conversation start has no request id there: a runtime that stops between the start and its receipt may leave one empty conversation. A computer that does not answer: `no_longer_applicable`, "Its computer is not answering" |
| Phone events | Done 2026-11-28: `Links` passes on each joined computer's `sessions` events; the runtime emits them numbered, with an agent's own chat named by its mirror's project, so `client/v1/events` names the phone's chat id. Questions and results already reached the phone through the linked attention list |
| Not done | A mirror's non-default conversations in `/client/v1/chats`; iOS dimming |

## Rejected

| Option | Why not |
|---|---|
| Forward the phone's mutations to the computer's `client/v1` | Each phone's counters would collide on the one link credential; the receipt would live on the computer |
| Copy each computer's agents into the runtime | Two homes; work would run in two places |
| Make every placed agent a mirror | Agents the runtime moved keep their replica projects and copies (0114, 0052) |

## Check

`crates/ark-ui/tests/hub.rs` `the_hub_lists_a_computers_agents_and_sends_through_client_v1`: the
computer's agent in the page's list and the phone's with `place` and `online`; a phone message
runs on the computer once (a retry gets the same receipt) and its answer reads through the
runtime; the agent's home stays the computer. `ark-interact` `links::hub_reads` (the read list).

## Amendment (2026-12-18): computers this one reaches

The owner added a MacBook over SSH and saw none of the agents made there: only agents moved
there from this Mac (ADR 0114) were listed.

| Part | Now |
|---|---|
| Places asked | `adopt_computers` asks `hub_agents` of the joined computers, the team, and every link this runtime follows (SSH or address) that answers |
| Kept | The same mirrors: a held chat on the computer's anchor and a `placed_agent` record marked `mirror`. Nothing is spawned, ended or copied |
| Copies | The owner's MacBook kept its agents in its copy of a project of this Mac (made when an agent moved there). `hub_agents {origin, copies: true}` lists such copies too, with `copy_of` (the project on `origin`). The asking runtime leaves out the agents it placed there itself (a `placed_agent` record for `copy_of` and that computer), so an agent moved there from here is listed once, as a placed agent. Without `copies` the answer is as before, so an older runtime asking sees what it saw |
| Both sides | The computer must run this version to list its copies; an older one leaves them out |
| One place per computer | Places are asked once per runtime id, joined ones first, so one computer under two names is kept under the first. A link that reaches this runtime itself is never asked |
| What a computer gives | A project or chat id is used only when it is letters, digits, `-` and `_` (at most 64); an agent name only when it is one clean line of at most 64; look and model pass through `clean`. A chat of this runtime's own under the same id is never replaced by a mirror |
| Cost | `agents {all}` waits for the computers it asks, at most 3 s each at once, not again within 2 s, as for joined computers |
| Removed | Removing the computer forgets its mirrors (`forget_mirrors`), as for a joined computer |

Test: `crates/ark-ui/tests/places.rs`
`an_agent_made_on_the_server_is_listed_here_and_answers_from_there`: an agent made on the server, one made in its copy of this runtime's project, and one moved there, listed once each (failed before: no row; with `copies: false` no row for the copy's agent; without the skip the moved agent twice).
