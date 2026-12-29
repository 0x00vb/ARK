# 0181. One permission per agent

Status: Accepted. Date: 2026-12-29. Replaces 0157 (the grant for apps). Amends 0107, 0123, 0128 and 0163.

## Context

An agent had three settings that say when it asks: the mode of each chat, `allow_mutate` for work
nobody watches, and a grant for apps with a list of apps, days and send limits. The details pane
showed three rows, and the sidebar a menu for all agents of a project. The owner set agents to
Auto and they went on asking, because another of the three still said no. The owner decided on
2026-12-29: use the permission that exists, one per agent, and remove the rest.

## Decision

| Topic | Rule |
|---|---|
| The setting | `AgentSpec::allow_mutate`: Auto or Ask first. It holds for the agent's chats, its scheduled work, work from other agents and its use of apps. The details pane has one row, Permissions |
| Its chats | The person's save sends `chats: true` with `spawn_agent`. The runtime puts the agent's chats in the setting (`Host::chats_follow`). A chat in Plan stays in Plan. A chat that holds work of a program outside ARK goes on asking (0163) |
| An agent asked to change it | `agents.permissions` shows one card with the agent's Permissions and each chat that goes with it, and Undo puts each back |
| A chat set apart | A chat can still differ (`mode.set` when the person asks for it in the chat, Plan, a chat from before). The row then says it, "Auto in this chat", and a pick puts the agent and its chats in one |
| New chats | A new chat of an agent starts in the agent's setting (`Inner::new_chat`) |
| Work from other agents | It asks or not as the agent that does it is set, whatever the chat it came from. Two limits stay: work that reaches it only through a group from a turn that asks, and work handed on from another project or computer in Ask first, ask (0175) |
| Set while a run goes | Read before each change (`Harness::still_auto`): a run that began in Auto asks from its next change once its chat, or the agent when no chat decides, is in Ask first. A call that already runs goes on |
| Apps | In work nobody watches, group turns included, an agent in Auto uses the Computer without a question, as it changes files and runs commands; in Ask first it asks. The setting is read at each call. `UnattendedComputerGrant`, its limits, records and window calls are gone |
| What still stops | A sign-in, code, QR or captcha on the screen pauses the run and asks. A shortcut that quits or deletes, and a control or menu item that deletes, removes or logs out, are refused. A click on a place of a picture (`computer.point`) asks: it has no name to check. A password field is refused. What only the person may allow asks (`person_only`, `ask_each_time`). A button that pays, pressed in an app by its name, is not known as a payment |
| A program outside ARK | Its work gets no apps unasked. Files and commands follow the agent's setting (0163) |
| Another computer of the person | The runtime this computer joined may send `chats: true`: it may already set the agent's permission and give it work, so the chats add no reach. A teammate's computer may not change agents |

## What is lost

| Before | Now |
|---|---|
| 8 sends a run and 12 a day through apps, unless the person changed it | No limit of sends. The budget and the daily cap of scheduled work (0154) still end a run |
| Only the listed apps, for at most 90 days | Any app, until the person sets Ask first |
| A chat's mode set apart in the details | `mode.set`, when the person asks in the chat, and Plan |

An agent in Auto that reads hostile text on a screen can act on it. The person accepts that with
Auto, as they do for commands and files. Ask first is the way to have a question.

## Old stores

Records `computer_unattended`, `computer_sends` and `computer_run_sends` are not read. They stay
until the store is deleted. An agent that had a grant and Ask first asks again. The chats of an
agent already in Ask first keep the mode they had, and the row says so, until the person picks.

## Alternatives

| Option | Result |
|---|---|
| Keep the grant under Settings, Advanced | Two settings that disagree, the defect found |
| The page sets each chat, one call each | An agent on another computer or a lost call leaves chats behind, and the page would hold the rule |

## Tests

- `crates/ark-orchestrate/tests/computer_unattended.rs`: Auto runs, Ask first asks, a change to
  Ask first during a run holds, also in work from a chat in Auto; a QR pauses; a quit shortcut and a delete item are refused,
  however the path is written; a click on a place asks.
- `crates/ark-orchestrate/tests/chat_mode.rs`:
  `the_screen_runs_unasked_in_auto_work_and_in_a_scheduled_run_of_an_agent_in_auto`, and
  `a_run_in_auto_set_to_ask_first_asks_from_its_next_change`,
  `the_persons_turn_and_what_it_hands_on_follow_the_chat_a_group_turn_asks` (Ask first receives).
- `crates/ark-ui/tests/orchestration.rs`:
  `an_agents_chats_follow_its_permission_when_the_person_sets_it`.
