# Flows

Five paths an agent changes most. Each has a diagram and a table to jump into the code.
Paths are under `crates/`. Names are checked with `rg`; a rename breaks the row, so fix the row.
The layers and the crate graph are in [`ARCHITECTURE.md`](ARCHITECTURE.md). The steps of one
turn inside the harness are drawn there too ("One turn"); this file adds where each step lives.

## A. A chat turn

```mermaid
flowchart TB
    P["page: submit"] -->|"call send"| S["Host: send_message"]
    S --> R["Host: run_turn"]
    R --> I["Interaction: run_turn"]
    I --> K["Ark: ask_session"]
    K --> B["Session: begin_turn_with"]
    K --> A["Harness: ask"]
    A --> M["call_model"]
    M --> T{"tool calls?"}
    T -->|no| F["self_check, answer"]
    T -->|yes| Q["request_approval if Mutate"]
    Q --> E["flush: run_approved_action"]
    E --> D["distill: EvidenceCard"]
    D --> M
    F --> Z["Session: record_turn"]
```

| Step | file:function |
|---|---|
| Person sends text | `ark-ui/web/js/app.js:submit` (`transport.call("send")`) |
| Host takes the call | `ark-ui/src/host.rs:own_call` (arm `"send"`), `ark-ui/src/host/send.rs:send_message` |
| Turn starts on a task | `ark-ui/src/host.rs:start_turn_with`, `ark-ui/src/host.rs:run_turn` |
| Events go to the page | `ark-ui/src/host.rs:run_turn` (`feed.send`), see flow E |
| Interaction wraps the turn | `ark-interact/src/interaction.rs:run_turn` |
| Context and options, session turn stored first | `ark-sdk/src/lib.rs:ask_session`, `ark-runtime/src/session.rs:begin_turn_with` |
| Loop: state, request under budget | `ark-runtime/src/harness.rs:ask_inner`, `ark-runtime/src/budget.rs:push_round` |
| Model call | `ark-runtime/src/harness.rs:call_model`, `ark-model/src/lib.rs:complete` |
| Runtime tools (`load_action`, `get_evidence`) | `ark-runtime/src/harness.rs:handle_meta` |
| Approval for a Mutate call | `ark-runtime/src/harness.rs:request_approval`, flow B |
| Run the calls (reads in parallel) | `ark-runtime/src/harness.rs:flush`, `ark-runtime/src/engine.rs:run_approved_action` |
| Output to a short card | `ark-runtime/src/distill.rs:distill` |
| Answer check, critic, forced answer | `ark-runtime/src/harness.rs:self_check`, `run_critic`, `force_answer` |
| Turn recorded | `ark-runtime/src/session.rs:record_turn` |
| Event to words | `ark-interact/src/activity.rs:describe` |

## B. An approval

```mermaid
sequenceDiagram
    participant H as Harness
    participant G as ApprovalGate
    participant C as ChannelApprover
    participant F as Host: forward_approvals
    participant P as Page
    H->>G: check(request)
    G->>C: decide(request)
    C->>F: PendingApproval over a channel
    F->>P: event approval (line, title, choices)
    P->>F: call approve (id, decision)
    F->>C: reply.send(decision)
    C-->>G: decision
    G-->>H: decision
    H->>H: Allow: run. Deny: deny_pending
```

| Step | file:function |
|---|---|
| Ask: invocation kept as pending, request built | `ark-runtime/src/harness.rs:request_approval`, `ark-runtime/src/engine.rs:pending_approval` |
| Granted classes pass without asking | `ark-runtime/src/approval.rs:check`, `is_granted` |
| Gate asks the front-end | `ark-runtime/src/approval.rs:Approver`, `ark-interact/src/approval.rs:ChannelApprover` |
| Show: words and buttons | `ark-interact/src/approval.rs:approval_title`, `approval_choices`; `ark-interact/src/labels.rs:approval_line` |
| Show: event to every window | `ark-ui/src/host.rs:forward_approvals` |
| Show: card in the chat | `ark-ui/web/js/app.js:onEvent` (case `approval`), `ark-ui/web/js/conversation.js:approval` |
| Decide: page answers | `ark-ui/web/js/chat-view.js:decide`, `ark-ui/web/js/app.js:decide` |
| Decide: host passes it on | `ark-ui/src/host.rs:own_call` (arm `"approve"`) |
| Resume: grant kept, event, call runs | `ark-runtime/src/approval.rs:remember`, `ark-runtime/src/harness.rs:flush` |
| Deny | `ark-runtime/src/engine.rs:deny_pending` |
| A dropped question is a "no" | `ark-interact/src/approval.rs:PendingApproval` (drop), `ChannelApprover` |
| An agent's task keeps its question (survives a restart; string id in `approve`) | `ark-orchestrate/src/orchestrator.rs:OnBehalf`, `ask`, `answer_question`; `ark-interact/src/interaction.rs:answer_with_engine` |

## C. Hand-off to another agent

```mermaid
flowchart TB
    C["chat Harness"] -->|"agents.delegate"| D["ChatTools: run"]
    D --> U["Orchestrator: submit"]
    U --> T["create_task, start"]
    T --> V["drive: after, capacity"]
    V --> W["attempt"]
    W --> H["agent Harness: ask"]
    H -->|"Mutate"| Y["OnBehalf: decide"]
    Y -->|"question kept on task"| P["page: approval"]
    H --> X["finish"]
    X --> R["report_back"]
    R --> Z["post_once into chat"]
```

The agent runs one harness turn in its own project with a brief, never the chat transcript.

| Step | file:function |
|---|---|
| Model calls the tool | `ark-orchestrate/src/tools.rs:ChatTools` (arm `DELEGATE`, name `agents.delegate`) |
| Task made and scheduled | `ark-orchestrate/src/orchestrator.rs:submit`, `create_task`, `start` |
| Wait for `after` tasks, take a slot on the account | `ark-orchestrate/src/orchestrator.rs:drive`, `acquire` |
| One harness turn for the task | `ark-orchestrate/src/orchestrator.rs:attempt` (`harness.ask`) |
| Agent events counted | `ark-orchestrate/src/orchestrator.rs:on_agent_event` |
| Agent needs a yes | `ark-orchestrate/src/orchestrator.rs:OnBehalf`, flow B |
| Task ends | `ark-orchestrate/src/orchestrator.rs:finish` |
| Result back to the chat (once; a waiting turn takes it as the call's answer) | `ark-orchestrate/src/orchestrator.rs:report_back`, `wait_in` |
| Post shown live | `ark-ui/src/host.rs:forward_orchestration` (`Posted`), `ark-ui/web/js/app.js:onEvent` (case `post`) |

## D. A schedule run

```mermaid
flowchart TB
    T["SCHEDULE_TICK, 20 s"] --> K["tick_schedules"]
    K --> Q{"ScheduleRecord: due"}
    Q -->|"no"| T
    Q -->|"too many open, paused, missed"| S["skip, note, or pause_failing"]
    Q -->|"yes"| R["start_run"]
    R --> A["admit_work_context"]
    A --> E["execute_work"]
    E --> D["start, drive, attempt"]
    D --> F["finish, report_back"]
    R --> V["ScheduleRecord: advance"]
    V --> W["keep_schedule"]
```

The timer runs whether or not a window is open. A run is a task like flow C, owned by the
schedule's agent.

| Step | file:function |
|---|---|
| Timer started when the orchestrator is built | `ark-orchestrate/src/orchestrator.rs:spawn_schedule_timer`, `SCHEDULE_TICK` |
| Reload records, pick the due ones | `ark-orchestrate/src/orchestrator.rs:tick_schedules`, `ark-orchestrate/src/schedule.rs:due` |
| Run now, by hand | `ark-orchestrate/src/orchestrator.rs:run_schedule_now` |
| Make the run (key `schedule/slot` stops a double run after a crash) | `ark-orchestrate/src/orchestrator.rs:start_run` |
| Admit and execute | `ark-orchestrate/src/orchestrator/admission.rs:admit_work_context`, `execute_work` |
| Run the task | flow C: `start`, `drive`, `attempt`, `finish` |
| Next slot, save | `ark-orchestrate/src/schedule.rs:advance`, `ark-orchestrate/src/orchestrator.rs:keep_schedule` |
| Too many failures in a row | `ark-orchestrate/src/orchestrator.rs:pause_failing` |
| Old automation targets (planned for removal) | `ark-orchestrate/src/orchestrator/automation_schedule.rs:dispatch_due_automation` |
| Words for a schedule row | `ark-interact/src/orchestration.rs:schedule_view`, `ark-interact/src/state_view.rs:schedule` |

## E. The page and the runtime

```mermaid
flowchart LR
    subgraph page["page: ark-ui/web/js"]
        T["transport.js: call, EventSource"]
        A["app.js: onEvent"]
        V["state.js: viewOf"]
    end
    subgraph host["ark-ui host"]
        R["serve.rs: POST /rpc"]
        C["Host::call"]
        F["Feed::send"]
        E["serve.rs: GET /events"]
    end
    subgraph rt["runtime"]
        O["orchestrator events"]
        W["state_view: StateWords"]
    end
    T -->|"method, params"| R --> C
    W -->|"view on each row"| C
    C -->|"result"| T
    O --> F --> E -->|"SSE kind"| T --> A
    T --> V
```

Two directions. The page asks with `call(method, params)` and gets one result. The runtime pushes
events (`{kind: ...}`), and the page reads again when a push says a list changed. In the desktop
window the same two go through Tauri: `ark_call` and `ark_subscribe` (`ark-ui/src/desktop.rs`).

| Step | file:function |
|---|---|
| Page call | `ark-ui/web/js/transport.js:call` |
| HTTP route | `ark-ui/src/serve.rs:handle` (arm `("POST", "/rpc")`) |
| Method table | `ark-ui/src/host.rs:call`, `own_call` |
| Row built with its `view` | `ark-ui/src/host.rs:board_json`; schedules `ark-interact/src/orchestration.rs:schedule_view`; work items `ark-interact/src/work.rs` (field `view`) |
| Runtime push | `ark-ui/src/host.rs:forward_orchestration`, `Feed::send` |
| Event stream | `ark-ui/src/serve.rs:handle` (arm `("GET", "/events")`), `ark-ui/web/js/transport.js:connect` |
| Page reacts by kind | `ark-ui/web/js/app.js:onEvent`; an `orch` event calls `refreshAgentsSoon` |
| Row means what | `ark-ui/web/js/state.js:viewOf` |

### The `view` state words

`ark-interact/src/state_view.rs` is the only place that maps a state to words. A front-end reads
`view` and keeps no table of its own. The rule and how to add a state are in
[`EXTENDING.md`](EXTENDING.md).

| Field of `StateWords` | Meaning |
|---|---|
| `word` | what the person reads |
| `tone` | how it is drawn (`Tone`: normal, accent, success, warning, error, muted) |
| `needs_you` | the person has to act |
| `ended` | nothing more will happen to it |
| `working` | being worked on now |
| `live` | runtime's own checks; not sent |

| Function | From | Words |
|---|---|---|
| `task` | `TaskState` | Waiting to start, Working, Waiting, Paused, Done, Could not finish, Stopped |
| `agent` | `AgentState` | idle, running, waiting, suspended, terminated |
| `schedule` | `ScheduleState` | scheduled, running now, waits for you, trying again, ran, did not finish, paused |
| `general` | `GeneralWorkState` | Waiting to start, Starting, Working, Completed, Could not finish, Cancelled, Interrupted, Deleted |
| `work` | `work::State` | Needs your attention, In progress, Waiting, Completed, Resolved, Could not finish, Cancelled, Interrupted |
| `run`, `run_state` | `RunPhase` | through `work` |
| `board_item` | `WorkState`, needs person | Done, Needs your attention, In progress, To do |
| `calendar`, `task_calendar` | a `StateWords` or `TaskState` | `needs_you`, `completed`, `failed`, `cancelled`, `running`, `planned` |
