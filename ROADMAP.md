# Roadmap

Where ARK is today and what is worth doing next. Keep it short: update it when a release
ships, a limit is found or fixed, or a priority changes. Numbers live in
[`bench/RESULTS.md`](bench/RESULTS.md); per-version detail in [`CHANGELOG.md`](CHANGELOG.md).

## Now

| | |
|---|---|
| Stable release | **v0.71.0**: Now, Plan and Notes, one search field (ADR 0165); projects of other computers with their folder (ADR 0161); up to three chats side by side (ADR 0162); another agent sets up and runs a team (ADR 0163); a server on a linked computer opens here as localhost (ADR 0164); linked computers never hold up this one, and SSH linking from Windows (ADR 0052 amendments); Auto takes the request as the permission (ADR 0107 amendment); short orders keep working (ADR 0160); client protocol 1.12. Before: v0.70.2: the title chip shows at once on an agent switch (ADR 0150 chip, drawn from the sidebar row until the chat has read the agent), a Board item's status and owner sit under its title with the agent's face and name, `ark:linked` page event. Before: v0.70.1: a file opened from a chat of an agent on a linked computer opens from that agent's folder there (ADR 0124 amendment). Before: v0.70.0: a job is a task with declared outputs and an honest end (`ark job start|get|cancel`, `expect`, `end`, `used_model`, `written`; ADR 0159); a schedule takes a time and token limit and expected files, and its list says why a run stopped (ADR 0154, 0151 amendments); an agent on a computer linked over SSH works like a local one: its chats, new chat, Undo, schedules, live chats, Needs you and its own Terminal folder; setting up a program for it reports its end and finds programs where installers put them (ADR 0052 amendment); empty states with the pets; 11 more palettes (Grok, Solarized, Nord, Tokyo Night, Catppuccin, Gruvbox, One Dark). Before: v0.69.0: an agent hands work to one of the person's agents on a computer linked over SSH or by address, by name on the person's own turn; the work runs there once and the answer comes back to the chat; work handed on reaches no further computer (ADR 0140 amendment). Before: v0.68.2: fixes from a live check across two computers: a held chat's model picker reads that computer's accounts, the window's own calls (groups, exchanges, contacts, schedules, Search) answer here while another computer's chat is shown, and DeepSeek's calls markup with a space after its tags runs. Before: v0.68.1: a window that opens before its computers answer lists their agents once a link comes up, without a reload. Before: v0.68.0: a window lists the agents made on a computer it reaches over SSH or by address, with their chats, also those in that computer's copy of one of its projects; an agent moved there is listed once (ADR 0139 amendment). Before: v0.67.0: fixes from the first lead-agent tests: scheduled and automation runs are bounded by time, tokens, model calls and progress instead of 16 steps, with a loop detector, a daily token cap per agent and up to 3 continuations (ADR 0154); the browser drives an account in its own profile, one agent at a time, paced and capped, and stops at a sign-in, checkpoint, captcha or block (ADR 0155); `browser.upload` puts project files into a page with no dialog (ADR 0156); the Computer runs an agent's scheduled work under a bounded grant the person gives (ADR 0157); a model chain falls back to the next model (ADR 0158); DuckDuckGo search by POST; OpenCode 1.x and DeepSeek v4 Pro; the browser and the Computer never type into a password field. Before: v0.66.0: a document an agent names in the chat (Markdown, document, PDF) opens in a reader over the thread, the composer still below (ADR 0153); and, from the live check of `agents.open_chat`: when the person names an AI that two models share and the agent asks which, their answer opens the chat; DeepSeek on OpenCode can call ARK's tools in its own markup, and an unreadable OpenCode reply is asked again (ADR 0152 and 0050 amendments). Before: v0.65.0: an agent opens another chat of itself on another model when the person asks (`agents.open_chat`, ADR 0152): the person names the model, the chat is listed under the agent with that model in its title, runs in the asking chat's mode, and its result comes back to the asking chat. Before: v0.64.1: the sidebar's projects are the folders agents work in, so agents of one project in their own folders list one project per folder, and New project is always one click away. Before: v0.64.0: an agent's chats at work show under it in the sidebar (two or more, waiting first) and its line says Needs you, Working or n working; a finished turn with steps says "Worked for 1m 12s" and opens them; the Terminal of an agent of this computer opens here in its folder, also in a project mirrored from ARK Cloud. Before: v0.63.9: one Schedules view of every schedule (view, change, pause, run, delete, make; ADR 0151); a project line in the sidebar picks All or one project; an agent's chats list those waiting, then working, first. Before: v0.63.8: an agent on a computer that does not answer opens at once and says so; from its chat, an agent of this computer opens in its folder; the latest click wins. Before: v0.63.7: a new chat with an agent is listed while its first turn runs, so it can be opened again; Search lists the agents' chats and nothing from deleted agents' folders. Before: v0.63.5: a failed turn reads in plain words, with Choose model where picking another helps; the approval card sits above the composer by its measured height; a runtime behind a proxy offers no notifications row. Before: v0.63.4: with the sidebar hidden its button shows a dot while something waits; the Notifications list stays inside a narrow window. Before: v0.63.3: a Send that cannot send now reads as off. Before: v0.63.2: failures and results that wait for the person sit behind a Notifications button left of Search, never over the chat (ADR 0043 amendment). Before: v0.63.1: the window logs a failure to clear old saved tabs instead of hiding it. Before: v0.63.0: a window shows one chat: no tabs of open chats, no split, and the title bar names who the chat is with and never turns into a text field (ADR 0150). Before: v0.62.1: a debug build no longer overflows the stack when a chat call opens an agent. Before: v0.62.0: one place for the person's agents: a team's runtime opens the Files, Terminal and Browser of an agent on a joined computer, and a joined computer's window opens the team's (never a screen capture, ADR 0138 and 0147 amendments); a runtime whose chat has no model uses a Claude Code, Codex or OpenCode sign-in a joined computer lends, one tool-less call at a time, capped and refusable (ADR 0149); OpenCode CLI is a sign-in provider; `Host::busy` lets an app keep the computer awake; a phone opens a result of a joined computer's agent; a joined computer offers no place for a new chat and its approvals offer once or no. Before: v0.61.0: a runtime reached from a browser keeps every project folder under one work root (each project gets one, none points outside it, the Terminal opens there), and child processes never inherit the runtime's own credentials (ADR 0148). Before: v0.60.1: the computer menu lines each name up after its icon. Before: v0.60.0: agents share the project's board: an agent reads it, notes progress on items it owns, takes items nobody owns and adds follow-ups for itself or the person, and never changes another agent's or the person's item (ADR 0023 amendment); the side pane menu lists Tasks, not Processes. Before: v0.59.0: one team when signed in: a computer that joined the account's runtime lists the whole team (cloud agents and other computers) in its own window and sends, hands work and answers questions through it, over dial protocol 2 with a member scope bound to the dial; the hub gets a `hub` scope token, never an owner token; the dial credential lives in the app's secrets (ADR 0147, ADR 0139 and 0140 amendments). Before: v0.58.1: fixes from the live product audit: an approval offers Allow and Not now with a small "Always allow this" and never covers the agent's last lines; a stored turn holds the request, never the brief; a tool call written as text is an unusable reply, never the answer (ADR 0050 amendment); numbered lists, one greeting with no email as a name, an agent's message on the agents' side, true Permissions words. Before: v0.58.0: phone notifications post to the relay's generic path, the embedding app sets the relay with `Host::set_native_push_relay` (no `ARK_NATIVE_PUSH_*` variables), and the 31-day pilot limit is gone (ADR 0059 amendment). Before: v0.57.2: the window follows Grok's patterns: a name capsule and a chats button in the title bar, file cards by kind, images as themselves, send in the agent's colour, a destructive action last in red (ark-site ADR 0011). Before: v0.57.1: a page served through a proxy loads on the first try: a request waits briefly for a place instead of a 503, and event streams have their own places (ADR 0146). Before: v0.57.0: agents work together on the board and tell the person once (ADR 0134, 0135), keep what the person said (ADR 0136); computers dial out to the person's runtime and their agents show and take work everywhere (ADR 0138 to 0140); the runtime owns the model it starts on (ADR 0142); a message sent while a turn runs waits and runs next, never dropped (ADR 0143); one model picker rule (ADR 0144); pets' eyes move (ADR 0145); one header row and the browser shell (ADR 0133). Before: v0.56.1: a step an app shows for review stays in sight after the turn. Before: v0.56.0: a finished turn shows its answer without step lines, the sidebar shows big faces for pinned agents and each agent's last message (ADR 0131, ADR 0112 amendment); the Computer uses a Mac app behind the person's window and brings it forward only for a step with no other way, after they pause, then gives their window back (ADR 0132); a Mac set up over SSH serves in its login session so the Computer works there (ADR 0052 amendment). Before: v0.55.0: an agent reaches the person's agents by the name they write: on the person's own turn it may start, message or hand work to any of their agents, names match without case, spaces, punctuation, word order or a typo, and a wrong name is answered with the agents it may reach (ADR 0130). Before: v0.54.0: an agent does what it is asked: Codex's own tools are off and it is told its read-only sandbox does not limit ARK's tools, the system rule says to call the actions and let the host ask, a browser click or a command counts as a look for the check nudge, and the nudge asks for the whole answer (ADR 0129). Live on `codex:gpt-6-luna@medium`, four requests x 3: 8 of 12 to 12 of 12. Before: v0.53.1: ARK Desktop builds for Windows again (`ark-reach` built only on Unix). Before: v0.53.0: the Computer asks once a turn, not at every action, and an Auto chat uses it without asking: the person's message asked for the work; an agent allowed to act alone still asks once when someone can answer (ADR 0128). Before: v0.52.0: an agent works until the task is done: a one-line first reply on the person's own turn is sent back, a note is sent back again after each step (at most 8 a turn), each unchecked change is asked about, the prompt asks for all the work with no optional offers and one more try of a failed call, and a rotated Claude Code session reads its system prompt from the cache (ADR 0127). Live `claude:sonnet`: 89% to 98% success, cost per success -18%. Before: v0.51.0: an agent keeps going: a turn that ends on a one-line note is asked once to continue, a chat turn has 40 steps (scheduled runs 16), and when the helpers a chat started finish, the agent continues that chat with their results; a helper an agent creates works in its folder (ADR 0125, ADR 0126). Before: v0.50.0: a named agent's chat in Auto no longer asks before every change, and its files open, upload and attach in the agent's own folder (ADR 0123, ADR 0124). Before: v0.49.0: a picture goes with a message in an agent's chat and the agent sees it (ADR 0121); a delegated task that ends on a note about its steps is asked once for its result, recent answers are carried whole, and an agent knows its changes ask for approval (ADR 0122). Before: v0.48.1: a chat opens at its newest message, and away from it a round arrow over the composer goes back; a split no longer sends a chat to the top; a sent message no longer comes back as a draft. Before: v0.48.0: a named agent schedules work from its own chat and each run answers there as its next message; the chat's mode decides whether creating it asks (ADR 0120). Before: v0.47.0: an agent can say it will look into something and answer later in the same chat (`work.later`, ADR 0118); when agents talked among themselves, the person sees one quiet line and opens what they said (ADR 0119). Before: v0.46.0: a person asks their agent in chat for a group of agents with shared rules (`groups.set`, ADR 0117); members message and start each other, and work that reaches an agent only through the group asks before it changes anything; links in replies open (web in the browser, project files in the file view); selected text shows in every palette and no palette uses cyan. Before: v0.45.0: Stop on an agent on another computer answers within 3 s, it lists that computer's models (or says it did not answer) and works in a folder there; the composer is one row; a new group offers only the sidebar's agents (ADR 0114 and 0115 amendments). Before: v0.44.0: an agent's details hold its name, pet, model, computer and folder (an agent can have a folder of its own); an app can list only its agents; group chats route each message by @Name or one router call; an agent runs on a computer the person picks (ADR 0113 to 0115). Before: v0.43.1: an app can add items to an agent tile's menu, a toast can offer Undo, and window calls end and bring back an agent in any top folder. Before: v0.43.0: one sidebar (no rail), centered agent tiles, + makes an agent through the app, the edge resizes or hides the sidebar, and an agent has a look the app draws (ADR 0112). Before: v0.42.1: the phone lists agents and their chats, starts one, and sends into the right chat (client protocol 1.11, ADR 0111). Before: v0.42.0: an agent has many chats that run at once, the window lists agents (ARK first) with Recent chats and `/history`, and an agent looks back at its other chats on request (`conversations.search`, `conversations.read`) (ADR 0109, ADR 0110). Before: v0.41.0, an agent sees pictures and checks what it changed. |
| Consumers | ARK Desktop 0.12.x release train; Desktop 0.14.1 pins v0.43.1; public qualification is recorded in CURRENT_STATE.md. Examples use workspace versions. |
| Benchmark | live qwen3:4b, 14 workloads x 3: ARK 42/42 at $0.0181 per success, the naive loop 36/42 at $0.0268 (v0.7.0, `bench/RESULTS.md`) |
| Phase | **Measured runtime** closed at v0.7.0 (P0 to P2, measured live on qwen3:4b). What it left open is deferred: see "Deferred: measured runtime". Next: prove ARK as a product (see Next). |

## State

| Area | Status |
|---|---|
| Runtime (`ark-core` to `ark-sdk`) | stable seams, bounded context, retries, crash recovery, flat memory over 2,000 turns |
| Orchestration (`ark-orchestrate`) | new: agents, tasks, delegation, capacity-aware scheduling, a graph and event stream; tested with scripted models, run live on Claude and ChatGPT subscriptions |
| Models (`ark-model`) | Ollama, Anthropic and OpenAI APIs, Claude and ChatGPT subscriptions through their CLIs, mock |
| Interaction (`ark-interact`) | commands, reports, activity, traces, context and usage views shared by both front-ends |
| Terminal (`ark-cli`) | interactive shell, approvals, steering, resume, headless `-p` |
| Calendar snapshots | Local candidate: `.calendar.json` files/artifacts have month/week/day, details and explicit snapshot times; no scheduler or publication authority. Real schedule/provider projections remain separate. |
| Workspace (`ark-ui`) | Tauri window and loopback browser page; page tested in WebKit; orchestration control in the protocol, app views in the main column |
| Measurement (`ark-bench`) | 16 generic workloads (one orchestrated team), simulated and live, a naive baseline loop, faults, record and replay; regression gate in `scripts/ci.sh` |
| Release | `scripts/ci.sh`, `scripts/verify-release.sh`, immutable tags, two remotes |

## Project memory in development

`codex/project-memory` adds reviewed project corrections, bounded recall and atomic stale
replacement using the existing store. ADR 0079 and `docs/MEMORY.md` define the proposed
boundary. Focused tests pass. Real paired tasks show fewer calls on two document tasks,
but a failed coding task prevents an overall improvement claim. Full CI, exact simulated
baseline parity and actual shared-command dogfood pass. Empty ordinary projects add no
memory capability-index cost. Functional memory is committed on local main as `f0d10f1`. The current combined source
still needs final release checks and a published tag. Agent child projects do not inherit memory
in this slice.

## Known limitations

| Limitation | Where it shows |
|---|---|
| Tauri IPC path of the native window has no automated test (the page is tested in WebKit; an app's bundle can be checked through the browser transport) | `ark-ui` |
| Anthropic and OpenAI prompt-cache reads are not measured against a live provider, only by unit tests and the simulated cache model | `ark-model`, `ark-bench` |
| Every live benchmark uses one 4B local model (qwen3:4b-instruct through Ollama) | `bench/RESULTS.md` |
| With qwen3:4b, `tool-lookup` and `approval` fail 3 of 3: the model picks a plausible neighbor tool, or files the note in its own working state | `bench/RESULTS.md` |
| Time to first token rose 137 to 259 ms (median) with the working state last in the request; cause not proven | `bench/RESULTS.md` |
| A subscription session's first call still pays the CLI's start-up and native context. The unreleased host path disables unused native tools and configured MCP servers through scoped overrides, with isolated exec fallback. Catalog discovery now skips optional usage telemetry while keeping its six-second deadline and strict advertised-effort checks. The bounded efficiency evaluation remains model-specific and configuration-confounded | `ark-model`, ADR 0012 |
| Multiple model accounts have a local Core/Desktop candidate. Live second-account authentication and native management are not qualified. Design and status: [`docs/PROVIDER_ACCOUNTS.md`](docs/PROVIDER_ACCOUNTS.md) | `ark-connect`, `ark-model`, shared selection, Desktop and native clients |
| `codex app-server` is experimental in Codex; a protocol change falls back to `codex exec` (a process per call, no streaming) | `ark-model` |
| `claude:haiku` sometimes tries host tools natively; it recovered in 6 of 6 tasks in the last runs, and a check asks again when it gives up, but that check has only a scripted test | `bench/RESULTS.md` |
| Orchestration is measured on one program, three runs per setting; managed sessions cut uncached input but not wall time | `bench/RESULTS.md` |
| The window has no graph view of its own; ARK Desktop draws one from `graph` and `orch` events through `ark.view` | `ark-ui` |
| Agents created from a window use the app's base profile; a custom `AgentProfile` needs code | `ark-orchestrate`, `ark-ui` |
| Windows on one `Host` show the same chat; other chats work in the background (ADR 0017) but one window cannot show two chats side by side | `ark-ui` |
| The Computer is macOS only. Apps that expose little to accessibility (Spotify, canvases, games) need a model that reads images (`computer.see`). A message app needs enough accessibility evidence to prove its recipient, composer and outgoing direction; otherwise a send stays unconfirmed. Every action asks each time, so nothing on the screen runs unattended | `ark-computer`, ADR 0018, 0042, 0056 |
| `/context` token numbers are estimates; provider numbers are in `/trace` | `ark-interact` |
| On `workbooks`, `claude:haiku` (0/2) and qwen3.5:27b (0/2) keep orders exported twice even when told each order counts once, and Haiku does not read the `data-analysis` skill there; Sonnet and Codex pass | `bench/RESULTS.md` |
| A program's memory and CPU are not limited: a large file can use most of the machine's memory. Code runs limit how many run at once and how much capture reads (ADR 0072), not program RAM or CPU | `ark-exec`, ADR 0032, 0033, 0072 |
| Run code on Linux and Windows is checked by lint and unit tests here, not yet run on a machine of each | `ark-exec`, ADR 0032 |
| ARK has never run on Windows. `ark-os` (ADR 0022) is on `ci/windows` only; on `main`, other processes look dead to the runtime, links open through `cmd`, and stops other than Ctrl+C get no grace | `ark-desktop/docs/WINDOWS.md` |
| Not on crates.io; consumers pin a git tag | release |

## Next

The runtime works and is measured. The next phase proves ARK as a product. Steps run in
this order; each ends when its "Done means" holds.

The product test: **a non-expert installs ARK, picks the model or provider they already
have, creates or uses an agent or team, gives it the capabilities it needs, and gets real
work done without knowing what MCP, skills, harnesses, providers or context management
are.** Advanced controls stay, behind simple primitives (progressive disclosure).

| # | Step | Done means |
|---|---|---|
| 1 | **v0.8.0** (done 2026-10-03): the API trim that was planned for 0.7 and never shipped (below), cleanup and stabilization, stale docs fixed. Since v0.7.0 on `main`: MCP servers added while ARK runs, skills read on demand (ADR 0009) | v0.8.0 tagged; SecRes upgraded from v0.5.0 and running a real task on it. Done: SecRes live on qwen3:4b 12/15 against 10/15 on v0.4.1, cost per success -49% (`workbench/bench/README.md`); ark-desktop on v0.8.0 with the web on |
| 2 | **Claude Code and Codex first-class** (done in v0.9.0, 2026-10-04): a running CLI per vendor session, streamed answers, cancel that drops the vendor session, usage limits that say when they reset (ADR 0012); subscription usage as `ark_model::subscription_usage` and the window method `subscription_usage`; agents follow the session's model (ADR 0014). A longer live task passed on `claude:sonnet`, `claude:haiku` and `codex:default` (`bench/RESULTS.md`). Later, not in this step: start the CLI before the first call, deeper provider telemetry | no process per call; output streams; cancel stops the work; failures say what to do; a long task feels as good as the vendor CLI |
| 3 | **ARK Desktop public**: signed and notarized release, aiark.dev live, a real download flow, onboarding that asks almost nothing | a non-expert passes the product test above on a clean machine |
| 4 | **Prove the advantage** on hosted models and real workflows: the hosted-model runs and P3 (ARK against the naive loop). Metrics: task success, tokens, cost, latency, retries, context growth. Time-boxed: enough evidence to state the thesis, not an open milestone | headline numbers in `bench/RESULTS.md`, reproducible, usable on aiark.dev |
| 5 | **Persistent, headless ARK**: runs without a window. Several sessions, persistence, real auth, saved approval and policy rules, background execution, scheduled tasks. A runtime primitive, not Desktop infrastructure. On `main`, unreleased: a runtime clients connect to with saved access tokens (ADR 0016, [`docs/REMOTE.md`](docs/REMOTE.md)); several live chats, orchestrators that outlive chats, and schedules (ADR 0017; a scheduled run ran live with no window). Saved approval rules are C3's grants per project. The terminal is a client too: `app --connect URL` (ADR 0024). A schedule's runs post their results into the chat that asked (ADR 0025). W1 to W3 below are on `main` (ADR 0037): questions kept on tasks, a restart continues work, each agent's step in the graph. Left: sign-in and the signed-in browser on a remote runtime, notifications when a background question waits (the client's; to a phone in ADR 0043 step 3) | Desktop and the CLI connect to a running ARK as clients; a scheduled task runs with no window open |
| 6 | **ARK Cloud**: managed ARK on the same runtime, not a second one. Cloud adds hosted execution, auth, persistence, remote capabilities (MCP, connectors), scheduling, observability, billing. Plan and phases: `../ark-cloud/docs/CLOUD.md`. A cloud project is the app's binary in one machine per workspace; ARK models are an OpenAI-compatible gateway in ark-cloud; money stays out of the runtime. Started: ARK Accounts (ADR 0026), the optional `ark-account` client and the account service in `ark-cloud`; ARK Desktop signs in from Settings › Account. What ARK itself needs: named OpenAI-compatible endpoints (A1, done, ADR 0027), an out-of-credit error front-ends act on (A2, done, ADR 0027), a file-backed `Secrets` for servers (A3, done, ADR 0028), the window opening a runtime elsewhere and coming back (A6, done, ADR 0029), Run code on Linux (A4, done with bubblewrap, ADR 0032; needs a run on a Linux machine) | Cloud runs the step 5 runtime unchanged; ARK still self-hosts with no cloud dependency |

Throughout: ARK is where agents work together: the control plane and runtime for agent work, with ARK's own agent first and other agents as workers (ADR 0043); coding is one workload (ADR 0036). One runtime, many clients. Desktop, CLI, Cloud and domain products use the same
ARK capabilities; prefer a reusable primitive in the right layer over a feature-specific
implementation.

API trim for v0.8.0 (breaking), done: removed `Interaction::ark_mut`, `Harness::budget_tokens`,
`budget::WorkingSet::round_count`, `Registry::from_adapters`, `PendingApproval::is_closed`,
`Ark::ask_simple`. Kept, each the missing half of a pair: `App::ark_builder` (a full
`ArkBuilder` built at open time), `Store::get_artifact` and `Store::get_session` (read by id
after `put_*`), `ActionDescriptor::with_output_schema` and `SurfaceRef::with_title` (builder
twins of `with_input_schema` and `new`).

### Multiple accounts per model provider

Requested 2026-10-30. Core/Desktop implementation is in qualification. A person can keep several Claude, Codex or
other provider accounts connected and see each account's actual limits and reset times.
Settings keeps one provider group with account rows and Add account. The picker makes the
selected account visible without adding a step for a single account. Copy stays minimal.

[`docs/PROVIDER_ACCOUNTS.md`](docs/PROVIDER_ACCOUNTS.md) records data shapes, states, migration,
isolation requirements and checkable acceptance criteria. Account identity must scope
credentials, running processes, session reuse/recovery, catalogs, capacity and usage. Old
sign-ins keep working. No silent account switch or invented allowance after a reset.
Core comes first, then Desktop and native clients through the shared protocol.

### Capabilities

What "gives it the capabilities it needs" means in the product test: agents and teams use the
web, a browser, mail, calendars and services, and later the desktop, with no setup that
names MCP, connectors or scopes. One rule for all of it: **a capability is a source of
actions behind the existing seams** (`Adapter`, `Registry`, `RiskTier` and the
`ApprovalGate`, `AgentSpec::tools`, the acquisition seam). There is no second tool or
permission system. Service details stay in data at the edge.

| # | Step | Builds on | Done means |
|---|---|---|---|
| C1 | **Web**: `web.search`, `web.fetch` (ADR 0010) | `Adapter`, `Provider` | done on `main`: every model searches; an agent reads pages; the `web` workload |
| C2 | **Connections** (ADR 0011): ARK owns the account. `ark-connect`: a catalog (data) of providers and capabilities, OAuth with PKCE, tokens in the OS keychain, revoke on disconnect, neutral tool names. One capability list in `ark-interact` (`/connect`, Settings › Capabilities; Tool servers stays the advanced view). Done on `main`: the foundation, Mail (send) and Calendar on Google, tested against a fake provider in WebKit. Left: ARK's Google client and Google's review (`docs/GOOGLE.md`), a live run with a real account. Later, on the same accounts: remote MCP servers (`url`) and third-party sign-in | `ToolSource`, `Adapter`, `ApprovalGate` | Mail and Calendar connect from the list in both front-ends with a real Google account; reading runs on its own, sending asks |
| C3 | **Task-first access** (ADR 0013): an agent that lacks a capability asks for it through the acquisition seam, backed by the connections; the person sees "ARK needs this to finish: Connect Google…" with Connect or Not now, signs in, and the turn continues with the new tools. Done on `main`, tested in a terminal and in WebKit against a fake provider. Grants kept per project: done ("Always in this project", `/grants`, Settings › Permissions) | `AcquisitionProvider`, `ApprovalGate` | "research these companies and email me the report" works from an empty setup with one Connect click and one send approval |
| C4 | **Browser and shared resources** (ADR 0015): native, over the DevTools protocol of the installed Chrome, Edge or Brave (the owner's choice over Playwright MCP). Each agent its own fresh context; the signed-in browser one agent at a time, the others wait. Per-agent tools (web, browser) share one seam, `PerAgent`. Done on `main`, tested against the real Chrome and dogfooded on qwen3:4b; `agents.create` names the capabilities a new agent gets | `Adapter`, `PerAgent`, `ApprovalGate` | two agents browse at once without collisions; a third waits for the signed-in one |
| C5 | **Desktop / computer use** (ADR 0018): `ark-computer`. An app's window as text and numbered controls through macOS accessibility, so any model can use it; one agent holds the screen, the others wait; every action but listing apps asks; actions wait for the person to pause; "‹who› is using your computer · Stop". Released in v0.10.0. ADR 0042 (2026-10-06): rows and items, only what is in sight, menus, scrolling, the pointer, typing as keys, pictures of one window to models that read images (Claude, OpenAI, Codex); tried by hand on WhatsApp, Finder, Spotify. ADR 0056 (2026-10-09): draft, send and confirmation are separate; a durable safety record blocks ambiguous retries; activity and targets are visible outside ARK. Left: grants per app, a native controlled self-chat run, other platforms | C4 | one agent operates an app while others work; nothing else touches the screen |
| C6 | **Files** (ADR 0019): `ark-files`. Spreadsheets (`.xlsx`, `.csv`) and documents (`.docx`) as shapes the agent reads by cell and block and edits in place, keeping the rest of the file; the window opens the same file as a grid or a page the person edits; one `Edit` list for both; a version guard. On `main`, unreleased, tested in WebKit and with files from openpyxl and TextEdit; dogfooded in the writing agent on qwen3:4b (reads, adds a sheet) and qwen3.5:27b (the whole loop). Left: ARK Desktop on it, a live workload. PDFs (read as text) and images open as themselves (C7) | `Adapter`, `present`, `Focus` | a person asks for a change to a spreadsheet, edits the result in ARK, and the agent continues from their version |
| C7 | **Outputs and running code** (ADR 0020, ADR 0021): `ark-exec`'s `code.run` runs a program (Python first, through `uv`) in the project folder inside a sandbox: no network, writes only there. Every file it writes is an artifact with a path; `ark-files` decides its kind once (Markdown, PDF and image added); the window opens each kind in its view; the tool's description says what ARK shows, from the formats. On `main`, tested against the real sandbox and in WebKit. Contained on macOS, Linux (bubblewrap) and Windows (AppContainer), ADR 0032. Left: ARK Desktop ships `uv`, a run on a Windows and a Linux machine, network as its own permission, packages per project | C6, `ApprovalGate`, `Sniffer` | "analyze this spreadsheet, make a chart and a short report": the spreadsheet, the chart, the table and the report open in ARK without leaving the conversation |
| C8 | **Data work** (ADR 0033): the analyst's work (several workbooks and CSV files, joins, cleaning, totals, charts, a new workbook) with the generic tools, no mode. Python has DuckDB, calamine (`.xls`), xlsxwriter and pyarrow; Files reads every sheet's start and at most 100,000 cells per sheet; the `data-analysis` skill comes with Run code; `code.run` says its `purpose`. Databases are read-only MCP plugins ([`docs/DATA.md`](docs/DATA.md)). The `workbooks` workload: Sonnet and Codex pass every data workload live; Haiku and qwen3.5:27b keep orders exported twice (`bench/RESULTS.md`). Files dropped on the chat go into the project (ADR 0035), and a file a call changed or removed keeps its version before, with Restore and Undo on its card (ADR 0034). Left: memory limits per run, Windows saying Excel holds a workbook open. Not planned: Power BI or other BI connectors until a real user needs one | C6, C7, skills (ADR 0009) | "combine these files, chart the months, give me a clean workbook": right numbers in a new workbook, sources unchanged, an answer a non-programmer reads |
| C9 | **Advanced artifact surfaces** (ADR 0071, in development): `fileViewer`, immutable snapshots, offline GeoJSON and static GLB/STL surfaces have focused proofs. A0 QA is GO. Full release checks and observed first use remain. ARK Desktop runs CAD as its own capability (A4). IFC opens as a read-only model with a consumer viewer (A5; architect observation deferred by the owner, no professional validation) | C6, C7, `fileViewer`, resource locations | a person asks for a map or dimensioned part, inspects it beside the chat and requests a correction by referring to the visible feature or part, without choosing a mode. Plan and evidence: [`docs/ADVANCED_ARTIFACTS.md`](docs/ADVANCED_ARTIFACTS.md) |

Order: C1 to C3 make a single agent useful; C4 makes teams safe with resources that cannot be
shared; C5 last, as the riskiest and least proven. Overlap with the steps above: step 5's saved
approval rules are C3's grants per project; step 6's remote capabilities are C2's
connections, run where ARK runs.

Placement (the owner, 2026-10-03): the capability foundation is built after v0.8.0, beside
step 2, and before step 3. The first public ARK Desktop ships a few capabilities done well
(Web, Files, Mail, Calendar), not a large set of integrations. It proves one loop: tell ARK
what you want, ARK finds what it needs, you connect or approve it simply, the agent or team
does the work. Google's review of ARK's sign-in may gate step 3 (`docs/GOOGLE.md`).

Transact (proposed, 2026-10-07, not approved): an action that costs money is approved with its
amount (ask each time, never covered by "for this session" or "always"), counted against a
limit the person made (`Budget.max_spend`, standing limits), and recorded with the merchant's
order and a receipt. Shopping is a capability crate on top (`ark-commerce`: UCP and ACP
clients, checkouts the person pays at the merchant, or a wallet seam with a one-time
credential); ARK never holds funds or card data and names no merchant, protocol or PSP in the
runtime. Plan, risks and order (T0 to T5): `../ark-cloud/docs/COMMERCE.md`. Trigger: the
owner's go, after ARK Desktop is public.

Event automations (planned, ADR 0062): schedules keep their shipped record and join event starts
in one person-visible automation view and the existing task path. Provider events are saved before
acknowledgement, matched deterministically and start one run per stable event id. Every event run
has a mandatory narrow authority that broader grants and `--yes` cannot widen. The first proofs
are Mail from an exact address on an outbound NAS poller and WhatsApp Business through a verified
webhook. Design, states, NAS and scale path, delivery gates:
[`docs/AUTOMATIONS.md`](docs/AUTOMATIONS.md).

| Kept out on purpose | Until |
|---|---|
| Remote MCP servers (HTTP/SSE `url` entries) | a consumer needs one; stdio servers only today |
| Installing skills from ARK | Reviewed data-only packages can be registered by an app and explicitly installed by a person (ADR0084). Local candidate implemented; public package sources and publishing remain separate. Manual skill folders still work. |
| Preloading a skill's instructions when a task matches it | a benchmark shows it pays (the `skill` workload is the start) |

### Work runtime (ADR 0036)

ARK is a runtime people give work and outcomes to; several agents are an implementation detail
the chat decides on. Reviewed 2026-10-05 against coding-agent orchestrators (Orca: parallel
agents in git worktrees, compare and merge, SSH, a phone app; Herdr: a terminal multiplexer
that knows each agent's state, sessions that survive detach, a socket agents drive each other
through). Extended the same day to Tern and OMP (below). ARK does not copy them; this is the
floor it must not be under.

| Area | ARK today | Verdict |
|---|---|---|
| Work that persists | the runtime runs without a window (ADR 0016, 0017), schedules, keep running; a restart continues open work, keeps questions, never repeats a change (ADR 0037); a stop (SIGTERM, quit) leaves work to continue and handed-off results reach their chat once (ADR 0038); a chat's own turn keeps its progress through a crash, shows where it stopped, and continues on the person's next word without repeating a change or a hand-off (ADR 0048) | at par since W1, W2, W5, W6 (v0.11.0); the chat's turn since ADR 0048 |
| Agent state at a glance | `AgentState`, `TaskState`, `waiting_on`, a task's `question`, each agent's `step` worded once for every client (ADR 0037) | at par since W1, W3 (v0.11.0) |
| Parallel work | many agents, capacity-aware scheduling, dependencies, up to 4 delegations per reply; one task at a time per agent | at par. No "same task N ways, compare": can wait |
| Isolation on shared files | one folder per project; version guard, versions before (ADR 0034) | enough for now. A copy per task when a workload shows conflicts |
| Delegation | by brief, typed, traced, budgets (ADR 0005, 0007); the chat creates agents. Chat-created agents cannot delegate; the chat's `agents.delegate` takes no inputs or `after` | ahead in structure; gaps can wait for the hosted-model board workload |
| Local, remote, cloud | one binary and protocol everywhere (ADR 0016, 0024, 0029, 0030), Cloud machines on it | ahead |
| Observability | stored `OrchEvent`s, `graph()`, `task_trace`, usage and cost per task | ahead |
| Extension | `Adapter`, stdio MCP, skills, connections; the protocol is JSON over HTTP + SSE | gap: remote MCP servers (most business apps ship one). Vendor agents as workers: see "Agent harnesses as workers" below (ADR 0039) |
| Low friction | chat first, no forms, Connect in one click, approvals | ahead for non-programmers; the gap is shipping Desktop (step 3) |
| Non-code work | Files (sheets, documents), Run code, data work, browser, Computer, mail, calendar, board, artifacts by kind | ahead; nothing in the runtime assumes code |

Fix before Cloud depends on it. Each is small and in an existing seam; none adds a work type.
W1 to W3, W5 and W6 shipped in v0.11.0 (ADR 0037, 0038); W4 is done on ARK
Desktop's `main`, which pins v0.11.0. With these, the
runtime has no known blocker for Cloud running work nobody watches; what is left is checking it
on a Cloud machine (ark-cloud, Phase 2) and Cloud's own notifications.

| # | Step | Done means |
|---|---|---|
| W1 | **A question for the person is a stored record.** The pending request (what, which task or chat, choices) is saved by the runtime, not held as a `oneshot` in `ark_ui::Host`; the task's `waiting_on` says it waits for the person; `graph()` and the board read it; any client answers it; it survives a restart (W2 resumes the task when it is answered) | a scheduled run asks, the process restarts, the terminal (`--connect`) answers, the task finishes |
| W2 | **A restart resumes work.** Pending and queued tasks stay queued; suspended ones stay suspended; running and waiting ones resume from the agent's working state, as `resume` does, and a state-changing call that was in flight is not repeated without asking. A task that cannot resume posts to its chat (ADR 0025) | kill the process during a team task; on start the work continues, with no duplicate state-changing call |
| W3 | **What each agent is doing is in the graph.** Its current step as `ark-interact` words it, and what it waits for (a task, capacity, the person), so `/agents` and every client show the same | the terminal's `/agents` and the window show the same line for each agent |
| W4 | **ARK Desktop reads, not derives** (ark-desktop): the team tree from `graph.edges`, "doing now" from W3, one path for `@agent`, `setup::keychain` replaced by `ark_connect`'s | nothing in `ui/` computes runtime state (ark-desktop `docs/ARCHITECTURE.md`, The boundary, audited) |

Found while building W1 to W3; needed before Cloud runs work nobody watches (Phase 2). Both done
(ADR 0038):

| # | Step | Done means |
|---|---|---|
| W5 (done) | **Work the chat hands off reports back to it.** `agents.delegate` sets `report_to` to the chat (as `agents.schedule` does), so a result reaches the conversation even when the turn that waited for it is gone (a restart) or did not wait (`wait: false`); a waited-for result is not posted twice | the chat delegates, the process restarts, the result appears in that chat |
| W6 (done) | **A stop is graceful.** On SIGTERM (what a deploy or a machine move sends) the runtime takes no new work, lets a running change finish within a grace period, saves running tasks to continue, and exits; the next start continues them with nothing cut short | a deploy during a change: the change runs once and the task finishes, with no "cut short" failure |

#### Reviewed against Tern and OMP (2026-10-05)

Both come from Stencil Labs. OMP (Oh My Pi, MIT, a fork of Pi, about 34k stars, several releases
a day) is a coding-agent harness. It has 31 tools, among them LSP, a DAP debugger, AST edits and
hash-anchored edits. It also has 60+ providers with per-role models, subagents with filesystem
clones, a compaction cascade, remote MCP with OAuth, TypeScript extensions, an NDJSON RPC with
host tools and SDKs in four languages, and a native ACP server. Its default approval mode runs
everything and it has no OS sandbox. Tern (closed source, closed beta, 0.4.x) is a native
terminal and workspace. A daemon owns the panes, and the desktop, iOS, a web tab and remote
hosts over QUIC mirror them. Its in-band UI protocol (TSP: typed nodes, incremental ops, events
back, ANSI fallback) lets any program draw native views. Luau plugins add lenses over command
output, blocks and an agents API. Sources and detail: ADR 0039 › Context.

| Area | Tern / OMP | ARK | Verdict |
|---|---|---|---|
| Durable sessions | Tern: panes outlive windows, scrollback and omp's conversation come back after a reboot. OMP: session files, a tree, resume | work outlives the process: tasks resume, questions are kept, changes are not repeated, results reach their chat (ADR 0037, 0038) | ahead. They keep sessions; ARK keeps work |
| Clients on one runtime | Tern: desktop, iOS, web, remote, typing mirrored | window, browser page, terminal, remote, Cloud; one protocol | at par. Phone only through the browser (a phone app can wait) |
| Agent state | Tern: working, idle, waiting from OSC 9;4 progress, any agent | each agent's step and what it waits for, stored (W3) | ahead |
| Programs drawing UI | Tern: TSP, 40+ node kinds, forms and events back, any program on the pty | outputs are files with a kind and one view each (ADR 0021); app views through `ark.view`; tool cards worded in `ark-interact` | different layer. Lesson below; no in-band terminal protocol |
| Protocol for others | OMP: RPC with a JSON schema, generated SDKs, ACP. Tern: CLI and NDJSON events against the daemon | JSON over HTTP and SSE; a Rust client; no published schema, no version in `hello` | gap when the first outside client comes (item below) |
| Capabilities | OMP: browser, computer, eval (persistent Python), web, MCP stdio, http and SSE with OAuth | browser, Computer (every action asks), Run code contained on three systems, Files, connections with OAuth, stdio MCP | ahead on safety and non-code work. Behind on remote MCP with sign-in |
| Context efficiency | OMP: compaction cascade, cache-aware pruning, cache warming, big outputs as `artifact://`, code read as outlines | no transcript replay, bounded context, distilled cards, raw output in the store, cost per success measured | ahead in design. Live cache reads still unmeasured (Known limitations) |
| Models | OMP: 60+ providers, roles (smol, slow, plan), fallback chains on quota, subscriptions through OAuth | Ollama, Anthropic, OpenAI, Claude and ChatGPT subscriptions through their CLIs, named OpenAI-compatible endpoints, roles | at par. ARK does not move work to another provider without asking (ADR 0014) |
| Isolation between agents | OMP: a clone per subagent (APFS, reflink, overlay, copy), merged back as a patch | version guard, versions before (ADR 0034) | enough for ARK's own agents. Becomes a floor once a worker writes with its own tools (ADR 0039) |
| Coding tools | OMP: LSP, DAP, AST and hashline edits, git, per-model edit formats | none, on purpose | not ARK's to build: comes with a worker |
| Agent harness as a worker | Tern runs any agent in a pane, omp natively. OMP speaks ACP | vendor CLIs are models only; every task runs in ARK's `Harness` | gap, structural (below) |

Agent harnesses as workers (ADR 0039, Accepted; started by ADR 0043: the ACP spike first, then H1 to H3). ARK's task boundary already fits a worker: a
brief in (ADR 0005), an answer and outputs out, `HarnessEvent`s in between. Five gaps block it.
None is a new work type:

| # | Gap | Generic fix |
|---|---|---|
| H1 (done, step 2) | `Orchestrator::attempt` always builds ARK's `Harness` | an agent's model spec names a worker (`agent:<name>`), resolved through the app's `Workers` catalog; orchestration names no vendor or protocol |
| H2 | ARK is only an MCP client; nothing outside its loop can call its capabilities | serve the agent's filtered `Registry` to the worker: ACP `fs/*` and `terminal/*`, and MCP per task, through the same gate and invocation log |
| H3 (done, step 2) | A worker's permission request has no path to the `ApprovalGate` | ACP `session/request_permission` as an `OnBehalf` request, so it becomes a stored question (W1); a grant names the file or the command |
| H4 (outputs done, step 2) | Outputs, versions before and "never repeat a change" come from ARK's invocation log; a worker's own writes are invisible | the folder as the record (ADR 0043 › A worker's results): listed and copied at the task's first start, compared when it ends. Left: a copy of the folder per task, so two tasks or the person never share one folder while a task waits |
| H5 (done, step 2) | ADR 0004 says vendor sessions are disposable; a worker's transcript is its own | canonical at the task boundary; the worker's session is a cache, loaded after a restart (`session/load`) |

First slice, done (ADR 0043 step 2, 2026-10-07): Claude Code and Codex through their ACP
adapters (`ark-acp`), H1, H3, H5 and H4's outputs, measured against ARK's own agent on two
workloads (`bench/RESULTS.md`: both succeed; ARK's agent is cheaper and faster on them and
stays the default). Writes are not routed through ARK: neither program uses ACP's `fs/*` (the
spike), so the folder is the record. Left: H2 (ARK's capabilities served to a worker: a
workload that needs one), OMP (`omp acp`), a copy of the folder per task. Direct bridges
(Claude Code `stream-json`, Codex `app-server`) only where ACP measurably falls short.

What ARK takes from Tern, without becoming a terminal: (1) the daemon-owns-state, clients-mirror
model, which ARK already has for work; (2) a typed, versioned protocol with a schema, text
fallback and generated clients; (3) a small vocabulary of views a tool or worker can send
(table, key-value, checklist, progress, a form that answers back) that every client draws and
the terminal prints as text. Start from ACP's own `plan` and `diff` content and ARK's kinds. Do
not build a parallel UI system. Trigger: the first worker or MCP tool whose progress shows only
as text.

#### Reviewed against One and herdr (2026-10-07): attention, workers, where work runs (ADR 0043)

herdr (herdr.dev, Apache-2.0, one founder, YC F26) keeps coding agents in persistent terminal
panes across machines and guesses each one's state from its screen. One (getone.one, Mac,
closed) puts an inbox, a toolbar of agent states, a voice router and an iPhone app on top of
herdr. Checked 2026-10-07:

| Signal | Value | Weight |
|---|---|---|
| herdr stars | 42.7k since 2026-03-27; steady growth, one HN front page (July), no one-day jump | real (stargazer sample not possible) |
| herdr Homebrew installs | about 16k a month (formulae.brew.sh) | the hardest to fake |
| herdr issues | about 600 a month from about 90 authors | real use |
| herdr "1.29M installs", "$6M seed" | release downloads (every update counts again); the seed only on herdr's blog | soft |
| One | domain from 2026-08; Pro $12.99 a month, a lifetime ladder; no public reception found | no traction yet |

What users value: which agent needs them, jumping to it, sessions that survive a disconnect,
10+ agents at once. What they complain about: wrong states from screen rules, lag with several
remote machines, the phone, Windows, and "this will fold into Claude Code and Codex". The
vendors are taking the single-vendor part: Claude Code's `claude agents` (local, Claude only,
lost on shutdown) and Remote Control (phone), the Codex app. Nobody has shown people pay for
supervision alone (ARK's business note: `../BUSINESS`).

| Area | One / herdr | ARK | Verdict |
|---|---|---|---|
| Agent state | guessed from the screen | records: task state, kept question, each agent's step (ADR 0037) | ahead; keep it a record |
| What needs me | One's inbox, keys to answer, 2 s undo | questions per task, answered from any client; no single list | gap: one attention list (step 1) |
| Away from the computer | One's iPhone app and relay; herdr has none | the page works on a phone; no notification reaches it | gap: notifications (step 3) |
| Other agents | any agent in a pane | vendor CLIs as models only | gap: workers by protocol (ADR 0039; steps 0, 2) |
| Machines | herdr over SSH; One's connector (Node, systemd with limits, E2E, pairing by QR) | a runtime anywhere with tokens (ADR 0016, 0040); no install or pairing for a person's server | gap: My machine as a location (step 3) |

The order (ADR 0043). Each step starts when the one before holds:

| # | Step | Done means |
|---|---|---|
| 0 (done 2026-10-07) | ACP spike: an ARK task on Claude Code and on Codex through their ACP adapters. Both passed, also across a restart; findings for step 2 in ADR 0043 › Step 0 results | permission asked, kept as a question, answered by ARK, worker continues, result and written file back; a restart with a question open recorded per agent |
| 1 (done 2026-10-07) | Attention in one runtime: questions, failures and handed-off results, any workload, one list in `ark-interact` (`/waiting`, rows in the window's tray), a cleared mark per item. ADR 0043 › Step 1 results. Limit: each read of the list reads every task record (it parses in full only those that can be items); an index when a profile shows it | the same list in both front-ends; one key answers or opens; cleared survives a restart |
| 2 (done 2026-10-07) | One ACP worker, H1 to H3, shaped by step 0 and reassessed after step 1: grants per command or path (ARK stays the authority), outputs from the task's folder, ARK sets model and mode. Claude Code first, Codex as the second catalog entry. ADR 0043 › Step 2 results | its permission request is an item like any other; measured against ARK's agent on two workloads (success, cost, time, times asked) |
| 3 (done 2026-10-07, real devices waiting) | Reach: Web Push from the runtime itself (ADR 0047); My machine as a place in ARK Desktop, paired with a typed code (`token pair`), the deploy with limits. Defer ARK-funded compute, not the distributed architecture: My machine proves the remote path on the person's compute. ADR 0043 › Step 3 results | a VPS paired in one command; its question reaches the phone, is answered there, the task continues |
| 4 (done 2026-10-07, Desktop's link waiting) | Attention across runtimes: an app links a runtime (a name, an address, a token that stays in its process); its items join the list, named, and are answered, cleared or opened on it; a link that does not answer leaves its items marked. One way; each runtime notifies its own devices. ADR 0043 › Step 4 results | when a person has more than one runtime: one list, each item answered on its own runtime |

Not taken: a floating toolbar, a voice router, terminal panes, typing into terminals, ARK's own
model calls on a person's vendor subscription, a paid tier for attention.

Can wait, each until its trigger:

| Item | Trigger |
|---|---|
| A copy of the project folder per task (the generic worktree; a clone or reflink where the filesystem has one, as OMP's `pi-iso`), and running one task N ways to compare | a workload or a user shows agents overwriting each other, asks for best-of-N, or the first worker that writes with its own tools (H4) |
| A done-check on a work item (acceptance criteria the runtime verifies) | the board workload on a hosted model shows items marked done that are not |
| Teams from the chat (`agents.create` with `delegates_to`), inputs and `after` on the chat's `agents.delegate` | the same workload shows the chat needs them |
| Remote MCP servers with sign-in on ARK's connections | after Desktop is public, before ARK builds more services itself: the scalable way to business apps. OMP, Claude Code and Codex all have it: the floor for capabilities |
| The protocol in its own crate, out of `ark-ui`, with a version in `hello`, a published schema and a client outside Rust (OMP and Tern both publish theirs) | the first client outside Rust (a Cloud web app, a phone app). Attention across runtimes (ADR 0043 step 4) is a client of another runtime, but in Rust in `ark-interact`, and it reads an older or newer runtime without a version: a missing method is "too old", items are read one by one |
| A phone app | after the phone's browser with notifications (ADR 0043 step 3) falls short on a remote or Cloud runtime |
| `present` lists the views the host has instead of naming them in `ark-runtime` (today only the window offers `present`, and every window has a Terminal panel) | a host that offers `present` without a terminal or browser |

Kept out: git worktrees, branches, pull requests and terminal multiplexing as runtime concepts.
Watching or controlling agents ARK did not start (screen scraping, other tools' session files,
typing into terminals), ADR 0043.
They belong to a coding app built on ARK. Also kept out after the Tern and OMP review: LSP, debugger,
AST and hash-anchored edit tools, per-model edit formats (a worker brings them); a terminal
emulator, an in-band pty UI protocol, a plugin language in the runtime (Adapters, MCP and skills
stay the extension seams); compaction tricks and mid-stream rule injection without a benchmark
that pays; ARK as an ACP agent for editors (no user asks; ARK's client is the person, not an IDE).

### Windows (proposed, not approved)

ARK Desktop on Windows is planned in [`../ark-desktop/docs/WINDOWS.md`](../ark-desktop/docs/WINDOWS.md)
(analysis of 2026-10-05). The ARK part, waiting for the owner's go:

| # | Work | Why |
|---|---|---|
| X1 | Merge `ci/windows` (`ark-os`, ADR 0022) into `main`; move code written since onto it: stop handling, restore, `FileSecrets`, API key index, uploads, `open_in_browser` | the port is 56 commits behind; new code bypasses the boundary |
| X2 | One runtime per store: the process that opens a store holds a lock on it until it exits; a second one is refused or connects as a client (ADR 0024) | on Windows a second process re-runs tasks the first still runs; removes the pid check everywhere (an ADR if accepted) |
| X3 | Windows stop events in `ark-os` (Ctrl+Break, close, logoff, shutdown) for ADR 0038's safe point | today only Ctrl+C gives grace |
| X4 | `ark-files`: a "file in use" error with plain words, legacy code pages and CSV BOM kept, `~$` lock files hidden; the data skill writes `utf-8-sig` | Windows knowledge workers keep workbooks open in Excel; Windows-1252 text loses accents on edit today |
| X5 | `scripts/ci.sh` runs ADR 0022's `cfg` grep and a Windows cross-lint on the Mac; a self-hosted Windows runner for tests | Windows cannot regress silently while no hosted Windows CI runs |
| X6 | After the Desktop beta: the Computer's `Screen` on UI Automation | the trait fits; about 600 lines, 2 to 3 weeks with the native pass |

### Deferred: measured runtime

Left open when the milestone closed at v0.7.0. Step 4 of Next takes the Haiku check and
P3; the rest is not scheduled. Pick one up only with a before/after in `bench/RESULTS.md`.

| Item | What is known |
|---|---|
| Haiku check of the P2 defaults | preloading, the floor, the ready list, small arrays whole and planner off are measured live on qwen3:4b only. P1's Haiku runs (`bench/p1/`) are the baseline: 42/42 at $0.0703 per success |
| `parallel` overhead | 1.42x the naive loop per success on qwen3:4b: the model calls one item per reply, where the naive loop gets all three in one |
| `team` overhead | 1.37x: the lead and each worker pay a final answer; a lead can delegate in two replies instead of one |
| Output tokens | ARK answers use 2 to 4 times naive's output tokens (the instructions ask for facts, inference and a next step); output is billed at 5x input |
| `tool-lookup` | 1.16x: one extra call before the conversion |
| P2 items not started | step checkpoints, a model routing policy, tool-result compression, a cost model for delegating, recovery rules per failure class |
| P3 prove | one script and one report, ARK against the naive loop on the same tasks and models |
| Live checks of v0.15.0 | released without live Claude runs by the owner's choice (2026-10-08): ADR 0051 on `claude:sonnet`, a paid-model run of scheduling (ADR 0053), a real-VPS run of ADR 0052 with a subscription. Simulated bench, page tests and `ARK_TEST_SSH=1` container tests only |

### Milestone: a measured runtime (0.7, closed)

The claim to prove: agents on ARK do more work, more reliably, for fewer tokens. Each phase
ends with numbers in `bench/RESULTS.md`; nothing in P2 lands without a before/after.

| Metric | What it says |
|---|---|
| success rate, cost per successful task | the headline; tokens alone can hide a lost success |
| uncached input tokens per success | what a provider bills at full price |
| wall time per success, parallel speedup | whether delegation and parallel calls pay |
| recovery rate | runs that hit a fault and still succeeded |
| interventions per task | approvals, messages and retries a person had to give |
| variance across repetitions | whether a result is reproducible |

| Phase | Work | Done means |
|---|---|---|
| Before P0 | Orchestration control (spawn, submit, pause, resume, end, message, cancel, retry) moves from `ark-ui`'s Host into `ark-interact`, so the terminal can operate agents and an eval driven from it can too | `/agent` and `/task` in both front-ends; the Host forwards |
| P0 foundations | In `ark-bench`: a naive baseline harness (full transcript every call, every tool offered, raw results, no guards) graded by the same checks; orchestration workloads (a lead and workers); deterministic fault injection (temporary provider errors, malformed calls); record and replay of a live run; a trace per run | `ark-bench run --harness naive`, `--faults`, `--record`/`--replay`, `--traces`; simulated numbers for both harnesses |
| P1 measure | Live runs of both harnesses on the suite (2 or 3 models, 3 repetitions) | a baseline table in `bench/RESULTS.md`, no harness change |
| P2 improve | One change at a time, each measured. Done: action preloading (default 2); tool choice on small models (preload floor, ready-to-call list, small arrays whole: qwen3:4b 35/42 to 41/42, ahead of the naive loop's 36/42; Haiku not yet re-measured). Done: the planner off by default (its steps caused most of the extra calls on small tasks; qwen3:4b 42/42 at $0.0181 per success, ADR 0008). The rest is deferred (above) | before/after per change |
| P3 prove | Deferred (above) | `bench/RESULTS.md` headline, reproducible |

Folded in from the earlier list:

- **Orchestration workload in `ark-bench`**: P0. ARK Desktop is the second orchestration
  consumer (agents and tasks through the protocol), so no other app is needed for that.
- **Live cache measurement** on Anthropic and OpenAI: P1, when an API key is at hand.
- **Small-model tool choice** (`tool-lookup` and `approval` fail live on qwen3:4b): P2,
  measured against the P1 baseline.

Outside the milestone:

1. **Native window test**: drive the Tauri IPC path in CI, or document why it cannot be.
2. **API trim at 0.7**: did not ship with 0.7. Moved to v0.8.0 (Next, step 1).
3. **ark-cli in its own repo**: not before 0.8. First orchestration control in
   `ark-interact`, then one or two releases without a breaking `ark-interact` change.

## Worth investigating

| Idea | Why |
|---|---|
| A second hosted model in the live benchmark | all live numbers come from one 4B model |
| Working state placement vs time to first token | the 137 to 259 ms rise above |
| Drop the `list_actions` / `record_note` handlers | no longer offered; kept so an older prompt still works |

## Benchmark and optimization opportunities

| Opportunity | Measure with |
|---|---|
| Cost per success on a hosted model with real cache reads | live `ark-bench` with an API key |
| Fewer reasoning steps per task (228 of 257 live calls are `reason`) | live, `Model calls / run` |
| Uncached input in workloads that never record state (+2% simulated) | simulated, `uncached` |

Already measured and rejected (do not retry without a new reason): action summaries in the
index, planner on a smaller model. (Planner off was rejected in M5 and adopted after P2: ADR 0008.) See `bench/RESULTS.md`.

## Notable changes

| Version | Change |
|---|---|
| 0.4 | `ark-bench`; cheaper request layout and smaller tool set (cost per success -65% live); timeouts, retries, crash recovery, flat memory; release scripts |
| 0.3 | `ark-interact` shared by both front-ends; `ark-ui` window and browser workspace; steering |
| 0.2 | `ark-cli` interactive shell; streaming, approvals, cancel, sessions |
| 0.1 | extraction from SecRes; runtime, SDK, MCP bridge, two example apps; SecRes migrated onto ARK |

## Breaking changes and migrations

Upgrade steps: [`docs/RELEASING.md`](docs/RELEASING.md#upgrading-an-ark-app). What to change
per version: the `Breaking` sections of [`CHANGELOG.md`](CHANGELOG.md).

| From | To | Main changes for an app |
|---|---|---|
| 0.3 | 0.4 | `ActionDescriptor::reusable: bool` becomes `reuse: Reuse`; `Selection` marks; new event variants `Retry`, `Stall` |
| 0.2 | 0.3 | `ArkCli::new(app)` with an `ark_interact::App`; `Command::run` returns `Reply`; `ToolRenderer` becomes `ToolLabeler` |
| 0.1 | 0.2 | `HarnessEvent` owned and serializable with new variants |

## Work and automation limits

Sequences have at most eight steps. Agent, Approval and Result are supported. Branches,
loops and parallel graph editing are deferred. Codex subscription execution does not certify
host-controlled actions and is refused for protected automation runs. Ordinary chat remains
available. Public webhook use requires an existing HTTPS listener configuration; local
connection evidence does not establish external reachability.
