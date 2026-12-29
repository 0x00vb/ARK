# ADR 0175: An agent manages the person's other agents, on the person's turn

- Status: accepted (2026-12-28). Extends ADR 0123, 0130, 0140 and 0166.
- Plan: `board/evidence/agent-manages-agents-20261228/PLAN.md` in the workspace repo

## Context

A person asks an ordinary agent (Alfred, in one project) to put the bots of another project in
Auto, to make agents, to organize them into projects and to give them work. Today an agent
reaches only its own top project, and a chat's mode and an agent's acting alone are window calls
of the person. Work handed on from another computer ran as the person's turn (ADR 0140), so an
agent there could have used any action the person's turn has.

## Decision

| Decision | Detail |
|---|---|
| Only on the person's own chat turn | The actions are offered when `TaskRecord::own_chat_turn()` is true. Never on a scheduled, delegated, started, group, outside, handed, continuation or program turn |
| Handed work is not the person | A hand-off from another computer keeps `person = false` and carries the sending turn's mode in `TaskSpec::handed`. It runs in the stricter of that mode and its chat's, and reaches no further |
| One seam | `PersonsAgents` in `ark-orchestrate`: the app fills it over every top project's orchestrator. Each call checks again: the person's turn, a live agent, the person's own agent, not the asking agent. Errors are the kinds of `AgentsError`; a card reads the kind, never the text. The model is told a fixed line, never the raw error |
| Actions in the `agents` namespace | `agents.list` (Observe), `agents.permissions` (Mutate, `person_only`, one card, no Always), `agents.move` (Mutate, once a turn), `agents.create`, `agents.start` and `agents.message` widened to name `agent in project` |
| Loaded when needed | The capability index names them and the model loads the one it needs, as with `sections.*` (ADR 0173) |
| Every change is asked, and can be undone here | One card per call lists each agent and chat with before and after. Each item on this computer applies only if its value is still the one shown. This computer keeps one `agent_change` record for 30 days, and Undo puts back only values still equal to what the call set. Agents on another computer have no record and no Undo |
| Another computer: lower only | Over a link (SSH or address), a chat of an agent this runtime placed there (not one whose home joined through a hub) goes from Auto to Ask first through the resource operation `lower_agents`, sent through the agent's held chat. Anything else there (a raise, Plan, acts alone, a folder) is a dimmed row, "Ask from a chat on macbook": the change is asked by that computer's own gate. A computer joined through a hub is refused. The card shows the chats the computer last listed, each "→ Ask first", and the line says "Set redagro-ceo to Ask first on macbook" with no Undo, because undoing a lowering is a raise. This computer does not keep the far chats' modes, so the far side applies only a chat that is in Auto when the operation arrives |
| What an agent made starts small | `agents.create` gives no wider tools than its creator and no grant. A new agent starts in Ask first and never acts alone. Work started in another top project runs in Ask first |

## What is built when

| Slice | Built | Later |
|---|---|---|
| A (built) | `agents.list`, offered only on `own_chat_turn()` and loaded on demand; the seam `PersonsAgents::list` filled by the `ark-ui` host for every project; `POWER_WORDS`. `AgentsError` has the two kinds this slice produces: `NotPersonTurn` and `Unavailable` (a store or host failure, kept in the log, told to the model as "the list of agents is not available now") | |
| B (built) | `agents.permissions` for this computer: one card, no Always, `Itself` refused for every chat, each value applied only if unchanged since shown; the `agent_change` record kept 30 days and the window call `agent_change_undo` (with Redo); the card's `items`, `safe_default` and card-level Escape; `Adapter::prepare`, which refuses or completes a call before the card. `AgentsError` gained `NoSuchAgent`, `Itself`, `ChangedSince`, `Refused`, `Unchanged`, `Ended` and `MovedTo` | |
| B, amended 2026-12-28 (live check) | The Undo line draws in an app's agent chat; one card for a question a view shows (the tray keeps only what no view on screen shows); `PersonAgent::name`, the card rows (`ApprovalItem::title`; `agent` stays the name that seeds the face) and heading, and what `agents.permissions` gives back use the title the person gave (a name or a title is accepted in a call); `agents.list` gives chat modes as Plan, Ask first, Auto; `Itself` says an agent cannot change itself and that another agent can; the card's list shows four rows before it scrolls. `PersonsAgents::title_of` has a default | |
| C (built, this computer) | `agents.move` moves an agent's folder (Mutate, `person_only`, so it always asks on the shared card, once a turn, with Undo through `agent_change`). `agents.create` takes `project` and `folder`: the agent starts in Ask first, never acts alone, has no parent and no wider tools than its creator. `agents.start` and `agents.message` take `name in project`: a name in another project resolves only with `in`, a tie is refused, and work started there is handed on in Ask first. The stricter mode applies even to an agent that acts alone, for every hand-off, also from another computer (ADR 0140 amendment). Work started in another project keeps a task in the asking project that stands for it (`Orchestrator::open_stand_in`, the path `agents.start` to another computer uses): the host ends it with the work's answer, so the answer comes back to the asking chat once, as a colleague's does (ADR 0126). The host keeps a `project_handoff` record to follow the work again after a restart. A note is refused for an agent that acts alone. Each path is offered and re-checked only on `own_chat_turn()`. New seam methods `create_in`, `start_in`, `message_in`; `AgentsError` gained `Folder`, `OncePerTurn`, `Exists` and `ActsAlone`; `Want::Folder` and `Fixed::Folder` | |
| Later | | Moving an agent between top projects (no machinery for it exists, the window's `agent_move` moves it to another computer), the remote op `agent_change`, and raising or lowering on other computers. Each brings the `AgentsError` kinds it produces (`NotYours`, `Away`, `NeedsUpdate`) and the fields of the call that need them, with its own tests |

`agents.list` gives at most 50 agents, most recent first, and says how many more there are. Only
those are given their chats (10 each at most). A chat on another computer shows no mode, because
this computer keeps only its title. An agent placed on a computer that does not answer is marked
`away`. A placed agent whose chats cannot be read is listed with no chats, and a warning says why.

## What is cut

| Cut | Why |
|---|---|
| Raising a mode on another computer | It would be a new standing grant with no question on that computer. A card is on the board for a question that computer asks itself |
| Undo from the iPhone | It needs a new client protocol operation. The phone shows the result line without Undo until then, and a card is on the board |
| The Computer grant, tools, accounts, approvals, deleting an agent | Not more than the window gives the person |
| Changing the asking agent | Refused for every chat of the asking agent |
| "Always allow" on the card | A grant that lets one agent change another's power is never standing |
| `permissions` and `permisos` as words a lesson may not hold | Too broad for a style lesson |

## Security

| Rule | How |
|---|---|
| No escalation loop | Started, delegated and handed work is never `own_chat_turn()`. Each grant is its own approval |
| Text never counts as the person | Words from files, mail or other agents never make a person turn |
| No lesson that grants this | `ark_store::power` has `POWER_WORDS`: "auto mode", "in auto", "modo auto", "acts alone", "act alone", "actúa solo", "agents.permissions", "agents.move", matched as whole words in a row. A lesson holding one is dropped on both paths (`memory`, `reflect`). `GRANTS` is unchanged |
| Trust on a link | The link's credential (ADR 0052), as for every held-chat answer. The op is sent only after Allow, with a single-use random id (128 random bits) that the holding computer keeps for 30 days (`agent_change_seen`, never shown in Undo), and it refuses an operation whose time is more than 60 seconds from its own clock. It applies a chat only if it is in Auto now and the new value is Ask first. A broken asking computer can at worst make agents ask more |
| A hub token | Refused: `lower_agents` is not a resource operation that crosses for a hub (`hub_scope::crosses`) |

## Every client

| Client | How |
|---|---|
| Desktop and ARK on the web | The same page (`crates/ark-ui/web`): the shared approval card, and a result line with Undo |
| D, review (built) | The id of a `lower_agents` operation is 32 lowercase hex characters, anything else is malformed. A call that fails or an answer that does not read is `AgentsError::NotKnown` ("may not have changed"); `NotThere`, `ChangedSince` and `ClockOff` are for what the computer said. The computer answers every named chat by title (`lowered`, `unchanged`, `unreadable`) and a chat it cannot read does not stop the others. `agents.move` may name a new last folder: its parent exists and the parent resolved through links plus the new part passes the same rules as an existing folder. The card marks the row "New folder", the folder is made at Allow after the rules are read again, Not now makes nothing, and Undo moves the agent back and leaves the folder. The values for acting alone are `auto` and `manual`, as for a chat's mode (`alone` and `ask` still read) |
| iPhone | The card arrives as an approval (`ARKApproval`): each agent and chat with before and after, Allow and Not now, no Always. The result line shows as the agent's message. Undo from the phone needs a protocol operation |

## Consequences

- Each person turn of an agent with the seam filled carries one more line in the capability
  index. The schemas are loaded only when the model asks for them.
- A computer must run a version that answers `agent_change: true` in its `hello` before it is
  sent the op. An older one is named "needs an update".
- The seam is filled by the app. An orchestrator without it offers none of these actions.
- The creation limit of a request counts the agents it made in every project, read from the store. Each project's check runs under that project's lock, so two requests of one conversation that create in two projects at the same moment can pass the limit by one. A turn is one at a time, so one chat cannot do it alone.

## Tests

`crates/ark-store/src/power.rs`, `crates/ark-orchestrate/tests/agents_list.rs`, and the
hand-off tests of ADR 0140 for a handed turn.

## Amendment, 2026-12-29: an agent asks when its maker does

`agents.create` no longer starts every agent in Ask first. The new agent takes its maker's
`allow_mutate`; when that asks, its first chat asks too. Work started in another project is still
handed on in Ask first. An agent the person makes, in Desktop or on the phone, starts in Auto.
