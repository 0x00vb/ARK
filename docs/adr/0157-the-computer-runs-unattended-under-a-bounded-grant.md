# 0157. The Computer runs unattended under a bounded grant

Status: Replaced by 0181 (one permission per agent). Date: 2026-12-17. Amends 0128 (the Computer asks once a turn).

## Context

ADR 0128 makes the Computer ask once a turn outside Auto, and a scheduled or automation run is
not Auto, so it asks. Nobody watches those runs: the question waits and the run stalls. An
agent that must read a chat app every morning and answer inside a limit cannot work that way.

The owner wants one explicit, bounded, revocable permission per agent. Inside it, that agent's
scheduled and automation runs use the Computer without asking. Everything else keeps 0128.

## Decision

| Topic | Rule |
|---|---|
| Record | `UnattendedComputerGrant`, one per (project, agent), in the project store (record kind `computer_unattended`, id `<project>/<agent>`). Fields: `apps`, `actions`, `sends_per_run` (8), `sends_per_day` (12), optional `window` (days, from, to, local time, may cross midnight), `expires_ms` (required, at most 90 days ahead), `created_ms` |
| Actions | Default: look, open, click, type, keys, scroll, draft, send. `see` and `point` only when listed. `cancel` is covered by `draft`. `menu` and `active_window` always ask |
| One check | `UnattendedComputerGrant::check` is the only place the limits are read: expired, outside the window, app not listed, action not listed, send caps. It returns Allow, Ask or Refuse |
| Verdicts | Allow: the call runs with no card and the invocation records `granted_by` (`<agent>@<created_ms>`). Ask: today's behavior (0128 unchanged for chats, delegated and started work). Refuse: `computer.keys` with cmd+q, cmd+w or cmd+delete, and a send over a cap |
| Who creates it | Only the person, through the window calls `computer_unattended_get`, `computer_unattended_set` and `computer_unattended_revoke`. No tool reaches them. A hub or a team member refuses them (`hub_scope`, `member_scope`). Test: `no_agent_tool_reaches_the_grant` lists every agent action |
| Read each call | The grant is read from the store at every call, so a revoke or an expiry takes effect inside a running run |
| Automations | `authority.rs` and `automations.rs` accept `once_a_turn` actions only when the executing agent has a live grant that covers the call. Creating an activation checks that some frozen agent has a live grant. Running checks the agent that executes |
| Caps | Sends per run are counted in memory. Sends per day are persisted (record kind `computer_sends`, per agent, app and local day) and counted when the send is decided, so a send whose result is unknown still counts and is not retried. Over a cap the send is refused with "Stop and say what was not sent" and the run ends Done |
| Permissions | Before a run with a live grant starts, Accessibility is read with `macos::access()`. It never opens the system prompt unattended. Missing: the run does not start and says so in a plain sentence. Screen Recording is read with `CGPreflightScreenCaptureAccess`. Missing: `see` and `point` are refused for that run and the rest goes on. Builds for other systems report not supported |
| Stop signals | After `computer.look`, the window title, text lines and element names are scanned against `signals.json` (English and Spanish): QR, sign-in, verification code, captcha. A hit stops the run with the reason ("WhatsApp is asking to scan the QR code") and tells the person through the existing Asking path (the pending call's summary is the reason). A destructive button name (delete, remove, log out, clear chat, empty trash, and their Spanish forms) makes the action that would press it refused. A later clean look clears the pause |

### Why a separate hook and not a `CallGuard`

`CallGuard` is global: installing it on scheduled runs would change the verdict for every action
(Ask on a non-Mutate action refuses; meta tools refuse unless safe). The grant has to touch only
actions marked `once_a_turn`. So `ark-runtime` gets `StandingGrant` (`decide` and `observed`),
consulted only for those actions. `Standing::Allow` approves without a card unless the action is
`person_only` or a guard already refused it. `Standing::Ask(Some(reason))` forces a question and
the reason is its summary. `Standing::Refuse` is a refused result. The automation `RunGuard`
keeps its own check and also accepts the call when the agent's grant covers it.

## Limits, said plainly

| Limit | Detail |
|---|---|
| No partial state | `TaskState` has no partial. A run that hits a cap ends Done and the model says what it did not send. A new state is a larger change than this one |
| Signals read short texts | Only texts of at most 120 characters, so a long message that mentions a code does not stop the run. A short label that matches can stop it with a false positive. A missed phrase in another language is not caught. Stopping is the cheap error |
| Not a login tool | ARK never solves a captcha, enters a code or signs in. A challenge always stops the work and tells the person |
| Local only | The window calls act on this computer's agents. A placed agent has no row |

Review amendment (2026-12-18):

| Rule | Detail |
|---|---|
| The grant is always asked | every unattended run carries the standing grant, which reads the grant and live counts at each call, so a grant given mid-run holds the same send and focus limits; the run guard alone never approves a changing `once_a_turn` call |
| Counts in one transaction | a send is checked and counted in one store transaction, for the day and for the run; continuations of one slot share the run count |
| No passwords | `computer.type` refuses a secure text field. `computer.keys` presses one key or shortcut and cannot see which field has focus, so it is not checked |

## Alternatives

| Option | Result |
|---|---|
| A `CallGuard` for scheduled runs | Changes every action's verdict (above) |
| Let a model tool create the grant | A prompt injection could widen its own authority. Only the person's window does |
| Count sends after they finish | A crash between the send and the count lets a retry go over the cap |

## Tests

- `crates/ark-orchestrate/src/orchestrator/computer_unattended.rs`: the limits (expired, window
  across midnight, app, action, caps, keys) and `no_agent_tool_reaches_the_grant`.
- `crates/ark-orchestrate/tests/computer_unattended.rs`, with a fake Screen: a scheduled run with
  a grant drives the screen unasked, without one it asks, another app asks, a revoked grant asks,
  a QR stops the run and says why, the daily cap ends the run, a quit shortcut is refused,
  Screen Recording off refuses `see`.
- `crates/ark-orchestrate/tests/chat_mode.rs`: `a_scheduled_run_with_a_grant_runs_the_screen_and_work_outside_it_still_asks`
  next to the unchanged without-grant test.
- `crates/ark-orchestrate/src/orchestrator/authority.rs`: an automation run uses `once_a_turn`
  actions only under its agent's grant.
- `crates/ark-computer/tests/signals.rs` with fixtures in `tests/fixtures/screens`.
- `crates/ark-ui/tests/orchestration.rs`: the person gives, reads and ends the grant; bad input
  never reaches the store.
- `crates/ark-ui/tests/web/unattended.test.mjs`: the Details row, off, on with its date,
  expired, revoked, and the editor.

## Note 2026-12-27

The Automation rows (`authority.rs`, `automations.rs`) are removed with Automations (ADR 0169). The grant applies to scheduled runs.
