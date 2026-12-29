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
| A chat set apart | A chat can still differ (`mode.set` when the person asks for it in the chat, Plan, a chat from before). The row then says it, "Auto in this chat", and a pick puts the agent and its chats in one |
| New chats | A new chat of an agent starts in the agent's setting (`Inner::new_chat`) |
| Apps | In work nobody watches, an agent in Auto uses the Computer without a question; in Ask first it asks. The setting is read at each call. `UnattendedComputerGrant`, its limits, records and window calls are gone |
| What still stops | A sign-in, code, QR or captcha on the screen pauses the run and asks. A shortcut that quits or deletes, and a control or menu item that deletes, removes or logs out, are refused. A password field is refused. A payment and what only the person may allow ask (`person_only`, `ask_each_time`) |
| Who asks anyway | Work of a program outside ARK, work handed on by a turn in Ask first, group work of a turn that asks |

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
until the store is deleted. An agent that had a grant and Ask first asks again.

## Alternatives

| Option | Result |
|---|---|
| Keep the grant under Settings, Advanced | Two settings that disagree, the defect found |
| The page sets each chat, one call each | An agent on another computer or a lost call leaves chats behind, and the page would hold the rule |

## Tests

- `crates/ark-orchestrate/tests/computer_unattended.rs`: Auto runs, Ask first asks, a change to
  Ask first during a run holds, a QR pauses, a quit shortcut and a delete item are refused.
- `crates/ark-orchestrate/tests/chat_mode.rs`:
  `the_screen_runs_unasked_in_auto_work_and_in_a_scheduled_run_of_an_agent_in_auto`.
- `crates/ark-ui/tests/orchestration.rs`:
  `an_agents_chats_follow_its_permission_when_the_person_sets_it`.
