# Let another agent run your team

Claude Code, Codex or any MCP client can set up agents in ARK, give them work and read the
results. It cannot approve anything or change permissions. Design: ADR 0163.

## Connect

ARK Desktop on a Mac:

```sh
/Applications/ARK.app/Contents/MacOS/ark-desktop mcp install claude-code
/Applications/ARK.app/Contents/MacOS/ark-desktop mcp install codex
```

The command makes a token for that program and runs the program's own `mcp add`. For another
MCP client, `mcp install NAME` (lower case letters, digits, `-`) prints the server command to
add by hand.

| Command | Does |
|---|---|
| `mcp list` | the programs connected |
| `mcp remove NAME` | ends its token and removes the server from it |
| `--store DIR` on any of them | a runtime kept somewhere else |

Then ask, for example: "Set up ARK to run my startup with four agents." If ARK is closed, the
first call opens it.

## Tools

| Tool | Does |
|---|---|
| `team_setup` | make or change a team and give its first work. Only a goal is needed |
| `team_status` | agents, who waits for you, the board, the program's schedules, and its unfinished and last 10 finished tasks |
| `send_task` | one agent, one task, now; `title` names it on the board |
| `plan_work` | board items with owners, due times and what blocks them |
| `get_result` | a task's result, waiting up to 50 seconds |
| `schedule_task` | a task at set times; pause one |

## What stays yours

| | |
|---|---|
| Questions and approvals | answered in ARK. Work a program started asks before every change, also where you said "always". An agent you set to Auto does not ask |
| Permissions, modes, keys, accounts | the program has no call for them |
| Deleting agents, projects, boards, chats; resuming a paused schedule | the program has no call for it |
| Your chats and ARK's memory | its work reads neither. It runs in a chat of its own, marked "From claude-code:" |

A connected program can ask an agent to read anything that agent can read, connected accounts
included, and gets the answer. Connect only programs you would let read it.

An agent that runs on an agent program (Claude Code or Codex inside ARK) takes no work from a
connected program, and it cannot use these tools. Neither can a
program started in ARK's own Terminal.

## Example

From a real run of `ark-desktop mcp` against `ark-desktop --serve` with the mock model (so the
answers are placeholders). Ids differ each time.

```text
-> team_setup {"project": "Startup", "goal": "Ship the first version", "agents": [
     {"name": "A", "role": "product"}, {"name": "B", "role": "engineering"},
     {"name": "C", "role": "research"}, {"name": "D", "role": "sales", "works_with": "nobody"}],
   "tasks": [{"title": "research the market", "agent": "C"},
             {"title": "write the plan", "agent": "A", "after": ["research the market"]}]}
<- {"made":["project Startup","agent A","agent B","agent C","agent D","team Startup",
            "task research the market","task write the plan"],
    "changed":[],"left_alone":[],
    "started":[{"task":"t-fb4df5ff","agent":"C","title":"research the market"},
               {"task":"t-e43f9ee7","agent":"A","title":"write the plan"}],
    "project":{"id":"8d6f701c-0145-48de-a7ee-39f0e5bf678c","name":"Startup"}}

-> get_result {"task": "t-e43f9ee7"}
<- {"task":"t-e43f9ee7","agent":"A","state":"done","result":"(the mock script is finished)", ...}

-> team_setup {"project": "Bakery", "goal": "Open a bakery"}
<- {"made":["project Bakery","agent lead","task Open a bakery"], ...}

-> team_setup {"project": "Startup", "agents": [{"name": "A", "allow_mutate": true}]}
<- error: unknown field `allow_mutate`, expected one of `name`, `role`, `goal`,
   `instructions`, `model`, `folder`, `works_with`
```

## For an app built on ARK

`ArkUi::operator()` serves the operator socket. `ark_ui::mcp::connect`, `serve`, `connected` and
`disconnect` are the whole server side; the app adds the command and how to open itself.
