# 0163. Another agent runs a team

Status: Accepted. Date: 2026-12-27.

Amended by [0181](0181-one-permission-per-agent.md): an agent has one permission, and its chats and the work it gets follow it.

## Context

A person wants to tell Claude Code, Codex or another MCP client "set up ARK to run my startup
with four agents" and have it done. ARK had no door for that: the window call surface answers
questions, changes modes and holds accounts, so it cannot be given to a program.

## Decision

| Part | Decision |
|---|---|
| Door | A second listener, the operator socket: `<store>/operator/ark.sock` (folder 0700, socket 0600), served by the window and by `--serve` when the app asks (`ArkUi::operator`). `endpoint.json` beside it says where and which process. Without Unix sockets it is a loopback port |
| Credential | Scope `Operator` (`arko_`), one per program, kept in its own array of `access.json`, revocable by name. No other listener accepts it and the operator socket accepts no other |
| Calls | `team` and `projects` (names and ids). The list is checked before anything runs. Every other path is 404 |
| Off | No token exists until the person connects a program (`ark-desktop mcp install`) |
| Protocol | MCP over stdio, written on `serde_json`. Six tools. The server holds no runtime: it opens the app when none answers |
| Setup | `team::check` validates the whole request, then `team::apply` makes it from `spawn`, groups, rules, the board, tasks and schedules. Agents, board items and schedules are matched by name, title and task, so a repeat changes and never duplicates |
| Mark | `TaskSpec::outside` holds the program's name. It passes to everything the task delegates |
| Authority | Work marked outside asks before it changes anything: `allow_mutate` does not count, a lasting "allow" does not answer, the unattended Computer grant is not used. It reads neither memory nor earlier chats, runs in a chat of its own that is set to ask (also for what the person types there later), and sends no `agents.message`. It has an unattended run's budget |
| Agents that act alone | An agent with `allow_mutate` or a Computer grant is not reconfigured by a program, gets no new contact and keeps its group's rules. It may be given a task, which asks |
| Loops | Programs ARK starts carry `ARK_CHILD`. The MCP server refuses under it, and when the serving process is one of its ancestors (some programs clean the environment). The socket also refuses a process that runs under the runtime, so reading the token file and calling it is not enough |
| Folders | A program cannot give an agent ARK's store, the home folder or above, or a hidden folder or `Library` under home |
| The person's agents | A program changes only agents it made (`AgentSpec::made_by`). It can give the others work, which asks. Their role, instructions, folder, model and group stay the person's, and a program adds nobody to a group that holds one of them. Who made an agent is kept by the runtime, never taken from a caller. What the person changes while a program's setup is being made stands: the setup is refused and the program reads the team again |
| Agent programs | A program cannot put an agent on one, and an agent on one takes no work from outside: it has one conversation, the person's |
| Schedules | A program pauses its own. Resuming is the person's |
| Where the text goes | A goal and instructions go to the agent's `standing`, which adds to ARK's own instructions and does not replace them |

## Consequences and limits

| Limit | Why it is accepted |
|---|---|
| A connected program can have an agent read what that agent can read, including connected accounts, and return it | Reading is what the person connects it for. Changing asks |
| Instructions a program writes stay with the agent, also in the person's own chats, which start in Auto | The person asked for the team. The text is visible in the agent's details |
| A process of the same user can read the token file. A shell an agent runs can detach itself from ARK and then use it | That shell can already write the store. The checks stop an agent using ARK by the ordinary road, they are not a sandbox |
| Claude Code or Codex started in ARK's own Terminal is refused | The ancestor check cannot tell it from an agent |
| On Windows only the marker guards loops, and the loopback port is not tested | No Windows machine here |
| A setup is checked as a whole but not made in one transaction. A failure half way leaves what was made | The same call again completes it |
| A lead given only a goal cannot make a group (`groups.set` needs the person's own turn). It makes agents with `agents.create` and starts them | Group contact is authority the person gives |
| Those colleagues' results do not come back into the lead's chat | The program reads them with `team_status` and `get_result` |
| A program cannot delete, and cannot list the models | Deleting is the person's. An omitted model is theirs |
| The window has no list of connected programs | `ark-desktop mcp list` and `mcp remove` |

## Not chosen

| Option | Why not |
|---|---|
| Give a program an owner token | It can approve and change modes |
| Call `groups.set` from outside | It acts for an agent's own task. Its writing part is now `Orchestrator::set_group`, used by both |
| A second runtime for the MCP server | Two runtimes on one store run its schedules twice |

## Amendment, 2026-12-29: an item keeps the program it comes from

`WorkItem::outside` names the program, also on an item an agent adds or rewrites while it works
for one. A chat with no agent refuses such an item. Any task or schedule made for that item is work from outside, whoever starts it: at its time, after
the person changes it, given to an agent, delegated, or asked for in its ticket. The orchestrator
puts the mark in one place (`outside_as_its_item`). It is stored because it cannot be worked out:
a program and an agent may share a name.

Before this, a change by the person made the item's schedule again without the mark. A program
can no longer be called by a name that stands for the person (`user`, `you`, `person`, `chat`).

## Amendment, 2026-12-29: the person's Auto holds for a program's work

The owner: "my bots are always on auto unless I state otherwise". Work from a program ran against
that: it asked even for an agent the person had set to act without asking.

| Part | Decision |
|---|---|
| Rule | `AgentSpec::allow_mutate` decides, whoever sent the work. The person sets it. A program cannot: it is refused in a setup, an agent a program makes asks, and an agent that acts without asking is not reconfigured by one |
| Kept | The mark, the separate chat, no memory, no earlier chats, no messages into other work, no unattended Computer grant. For an agent that asks, a lasting "allow" still does not answer. An action that asks at every call, or only the person may allow, still asks |
| Limit accepted | A connected program, or a process of the same user that reads its token, can have an agent in Auto change files and run commands with no question. That process could already do so itself |
| When | At once. Work keeps the agent as it was when sent (`WorkSubmission::agent`), but not this setting: work that waited reads it when it starts. A run under way that asks stops asking when the agent is set to Auto, and a question on screen is answered (`OnBehalf::set_to_auto`), with the limits of a run that starts then: a chat in Ask first, a group turn that asks and work handed on in Ask first still ask. An agent program's run keeps what it started with |
| Set to Ask first meanwhile | A run under way in Auto asks from its next change (`Harness::still_auto`, ADR 0181): its chat decides when it follows one, else the agent. A call that already runs goes on. Stop ends it |
