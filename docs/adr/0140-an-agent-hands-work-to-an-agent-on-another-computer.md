# 0140. An agent hands work to an agent on another computer

Status: Accepted. Date: 2026-11-28. Builds on 0130, 0134, 0135, 0138, 0139. Amended 2026-11-30 (0147: a joined computer shows the team), 2026-12-21 (computers linked over SSH or by address).

## Context

The owner wants agents on different computers to work together: an agent on the MacBook hands
work to an agent on this Mac, which finishes, and the person hears once. Names reach only the
agents of one orchestrator (0130), and a notice from a linked computer never reached a phone.

## Decision

| Part | Decision |
|---|---|
| Seam | `ark_orchestrate::others::OtherAgents` (`listed`, `start`, `message`), set on every orchestrator through `OrchestratorSet::set_others`. Neutral: no computer, link or product named. Unset: as before |
| Who may | Only the person's own chat turn (0130). A name is read among the other computers' agents only when it matches no live agent here (a tie here stays here). Other work keeps 0117's contacts, which never cross computers |
| Stand-in | `agents.start` makes a task here that stands for the work there: owner `name on place`, `elsewhere: place`, running, never run here, kept across a restart. It owns a board card (0134) and keeps the turn from ending. `Orchestrator::finish_elsewhere` ends it with the answer or the error; then the chat continues (0126) and the request ends once (0135) |
| Through the runtime | A joined computer asks `POST /hub/v1/reach` with its credential (0138). The runtime answers only for a turn it started on that computer for the person (a phone or page message to a mirrored agent, kept as `hub_turn`), and only while that turn runs there. Work the runtime submits itself (a hand-off) is never kept as such a turn, so it cannot reach further. `list` gives the mirrored agents of the other computers; `start` submits the work on the target's anchor as the person's turn there, once per stand-in (a request id from it), and keeps a `hub_handoff` record. Typed in the computer's own window, a turn does not reach other computers |
| Back | The runtime reads the work's task there every 3 s; when it ends it calls `hub_reached_done {project, task, ok, answer}` on the computer that handed it on (in `HUB_CALLS`), again until it answers or that computer is removed. Open hand-offs are followed again after a restart |
| Again | A hand-off that ended (it could not start, its computer was away) is started again when the agent asks again; one still open is not |
| Approvals | The work runs where its agent lives, as the person's turn there: it asks where that chat asks (0123, 0128); its questions reach the person through the runtime (held questions and the joined computer's list). A stand-in never answers a question; it has no run |
| Notices | A phone paired with the runtime is told of what waits on the computers that joined it (their attention items, in `Host::notices`). Computers linked over SSH or by address keep their own devices. A phone paired with both a computer and the runtime may hear twice |
| `agents.message` across computers | Not offered: it answers that the agent is on another computer and to use `agents.start` |

## Rejected

| Option | Why not |
|---|---|
| Let any task of a joined computer reach others | A scheduled or started run nobody watches could steer agents on every computer (the reason 0130 limited reach) |
| Trust the computer's word that the turn is the person's | A computer would gain power beyond its own agents; the runtime checks a turn it started itself |
| Run the target as started work (asks every change) | The person asked for it in their own words on their own turn (0130); work started from that turn on one computer asks as it would on that one |

## Check

`crates/ark-orchestrate/tests/elsewhere_agents.rs`: a stand-in with its card, ended once by
`finish_elsewhere`, then one end of the request; a turn the person did not type and a name that
matches a local agent never reach another computer. `crates/ark-ui/tests/hub.rs`
`a_handoff_across_computers_ends_with_one_notice` (three runtimes: a phone message on the hub
to the laptop's lead, handed to the desk's builder, the lead's chat continues, one finished
item on the hub) and `reach_needs_a_running_turn_the_hub_started_there`.

## Amendment (2026-12-21): computers linked over SSH or by address

A live check across two Macs linked by address found that an agent here could not reach an agent
on the other computer ("there are no other agents you can reach"): only a team's runtime gave
`OtherAgents`.

| Part | Decision |
|---|---|
| Seam | Every host sets one `Others` (`crates/ark-ui/src/host/reach.rs`) on its orchestrators: the agents of its linked computers, plus the team's through the runtime it joined when it joined one. Names on both lists count once |
| Which agents | Agents placed on or made on a linked computer (`placed_all`), alive, with a chat held here. Not the team's place, not a computer that dialed into this runtime (those reach through the runtime, as above) |
| Who may | Unchanged: the person's own chat turn, a name that matches no agent here (`Orchestrator::other_named`) |
| Start | The work is submitted on that computer through the agent's held chat as the person's turn there (Approvals above), as the hub does for its computers. The `link_handoff` record is kept first, with a request id from the hand-off's own key, so a send cut short (or a restart before the answer) sends the same request again and the work runs there once. No new authority: this computer already holds a token for that one and sends the person's chat messages there |
| No further | The send says `handed`; the computer keeps the request as `handed_turn` before the turn exists, and its agent reaches no other computer from that turn. The hub's hand-offs say it too: a joined computer with its own links does not pass work on. A sender older than this amendment does not say it; the mark can only take reach away, never give it |
| A send that fails | It may have reached the computer, so the record stays and the watch sends the same request again (the computer runs a request once) until it is taken; after a minute of refusals from a computer that answers, the hand-off ends with the error |
| Back | This computer reads the task there every 3 s and ends the stand-in with its answer or error (`finish_elsewhere`). An away computer is waited for; one that answers but refuses 20 reads in a row (a minute) ends it with its error; a stand-in already ended here stops the watch. Open hand-offs are followed again after a restart |

Checks: `crates/ark-ui/tests/places.rs` `an_agent_here_hands_work_to_an_agent_on_the_linked_computer` (fails without the seam with the live error), `work_handed_on_from_another_computer_reaches_no_further` (three hosts; without the rule B's agent starts work on C).
