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

## Amendment (2026-12-28): a handed turn is not the person's turn

A hand-off arrived as the person's own turn on the other computer: it ran in the chat's mode,
Auto included, was offered person-only actions, and its text was learned as the person's words.

| Part | Decision |
|---|---|
| Not the person | The send says `handed` and `mode` (the sending turn's: "auto" or "manual"; a sender in Plan sends "manual", as a hand-off from Plan runs on one computer). The computer makes the turn with `person` false and `TaskSpec::handed` set to that mode. "auto" gives Auto; no `mode`, "plan" or any other word gives Manual. The page's own sends (`work_admit`, a chat message) set `person` and no `handed` themselves |
| Chat turn | `TaskRecord::is_chat_turn` counts `handed`, so the thread, steering, the answer going back and Continue work as before. `own_chat_turn` is false: no `role.set` or other person-only action, no reach to another computer, no learning from its text, and the request does not end through `ends_request` (the answer goes back through the hand-off's watch) |
| Mode | The strictest of `handed` and the receiving chat's mode, in the order Plan, Manual, Auto. A chat in Plan stays Plan whatever was sent; an Auto chat with a Manual hand-off runs Manual; Auto runs only when both are Auto. A continuation and a `work.later` answer of that turn follow the same rule. `ask_each_time` and `person_only` actions still ask, on the computer the person is at |
| One mark | The field replaces the `handed_turn` record, which is no longer written. Turns open across the update are marked at load from the old record and run as Manual: when a project opens, before any task restarts, every task with only that record, ended or not, gets `handed` Manual and `person` false, and is saved, so no later turn takes it for the person's. A task that has `handed` keeps it. If the store cannot read the old record, the task, ended or not, is treated as handed Manual for that run and not saved |
| Senders | `Handoff::mode` carries the mode of the sending turn, from the link send (`reach.rs`) and from a joined computer to the team's runtime (`dial.rs`, `hub.rs`) |

Checks: `crates/ark-ui/tests/places.rs` `a_handed_turn_is_not_the_persons_own_turn_and_follows_the_stricter_mode` and `a_hand_off_between_auto_chats_runs_without_asking`, `a_hand_off_from_a_chat_that_asks_asks_on_the_other_computer`, `crates/ark-orchestrate/tests/chat_mode.rs` `a_hand_off_open_across_the_update_is_marked_before_it_restarts_and_asks`, `an_ended_hand_off_with_only_the_old_record_is_marked_too` and `opening_a_project_again_keeps_the_mark_a_hand_off_already_has`, `the_work_a_handed_turn_hands_off_keeps_the_handed_mode`, `crates/ark-orchestrate/tests/threads.rs` `a_message_steers_a_turn_handed_on_from_another_computer`, `crates/ark-interact/tests/submit_control.rs` `a_submitted_task_cannot_keep_the_hand_on_mark`, `crates/ark-orchestrate/src/orchestrator/threads.rs` `work_handed_on_follows_its_chat_as_far_as_the_sender_did_and_a_continuation_with_it`, `crates/ark-ui/tests/hub.rs` `a_handoff_across_computers_ends_with_one_notice` (the desk's turn is handed, not the person's), `crates/ark-orchestrate/src/record.rs` `work_handed_on_from_another_computer_is_a_chat_turn_and_not_the_persons_own`.

## Amendment (2026-12-28): a handed turn asks even of an agent that acts alone

An agent with `allow_mutate` skipped the question for what asks only because the mode says so.
A handed turn in Ask first or Plan now asks of such an agent too (ADR 0175, slice C): the sending
turn's mode is the person's word for that work, and an agent that acts alone must not widen it.

| Part | Decision |
|---|---|
| Rule | An agent runs without asking only when it has `allow_mutate` and the turn is not handed in Ask first or Plan. A handed turn in Auto keeps what it did |
| Reach | The same rule covers a hand-off from another computer, a hand-off between agents on this computer, and work started with `name in project` (ADR 0175). A hand-off from an Auto chat to an agent that acts alone is unchanged |
| Cost | A hand-off from a chat in Ask first to an agent that acts alone, which ran unattended, now waits for the person's answer on the computer that runs it |
| Stop | Stop on the stand-in of work on another computer ends the stand-in here as cancelled (`Orchestrator::cancel` in `orchestrator.rs` ends only the local task). The work there keeps running, in Ask first, until it ends or the person stops it there. Work started in another project of this computer is stopped with its stand-in (ADR 0175), by the host's watcher |
| Work started in another project, record write | The host keeps a `project_handoff` record before it submits the work, and writes it again with the task id after. If that second write fails, the work is still watched. A restart resumes from the first record and sends the same request again. `submit_once` keys the task by agent and request, so it finds the same task, not a second one. The failed write is not tested (the store cannot be made to fail); the resume is |

Checks: `crates/ark-orchestrate/tests/chat_mode.rs` `work_handed_on_in_ask_first_asks_of_an_agent_that_acts_alone_and_in_auto_it_does_not`.
