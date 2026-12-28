# 0054. Native apps opt in to signed background updates

Status: Accepted
Date: 2026-10-08

## Context

`ark-ui` owns the Tauri builders for both a local window and a window that opens directly on
another runtime. A consumer cannot add the official Tauri updater in both paths without copying
the window shell or opening a general builder hook. A custom downloader would duplicate package
replacement and signature checks that Tauri already maintains.

An update must not interrupt an agent or a schedule. ARK already lets work reach a safe point
when the app quits, but an automatic restart could still arrive while a person or agent is in
the middle of work.

## Decision

`ark-ui` has an opt-in `desktop-updater` feature. It registers Tauri's updater in both native
window paths. On macOS it first proves that the enclosing app bundle's folder accepts a temporary
write. A read-only disk image therefore remains unchanged, and the person copies the app to
Applications before trying again. It then checks after startup, and downloads and installs a signed update in the
background on macOS and Linux. It never restarts the app unless the person turns on the switch in the amendment below. The new version opens after the person
next quits and reopens it. Updater 2.12 or later is used with signed-version verification, HTTPS
transport and the normal no-downgrade version comparison. Windows stays disabled because the
Tauri updater must exit the running process to launch its installer; it needs a separate design
before ARK releases a Windows updater.

Notification page setup is restricted to the own main window and main webview (ADR 0029).
Its adapter forwards every hook of the original plugin: setup, command dispatch, window,
webview, navigation, page load and app events. The Rust service remains initialized for native
questions and updater notifications. The updater registration and permissions do not change.

The own page gets three native commands for state, a manual check and state events. The
commands use the same origin guard as the rest of the window IPC. `transport.js` exposes them
as `window.ark.updates`; it is absent in a browser and reports no updater in development. They
are not runtime protocol calls. A page on another runtime cannot update this app. JavaScript
cannot supply a URL, request header, version or downgrade flag, and gets no updater plugin
permission.

The consumer owns the release contract:

| Concern | Owner |
|---|---|
| HTTPS endpoint and public key | the consumer's Tauri config |
| Private key and recovery copy | the consumer's release operator, outside Git |
| Versioned package, signature and manifest | the consumer's release process |
| Update status in its own Settings | the consumer, through `window.ark.updates` |
| Package replacement and signature verification | Tauri's updater plugin |

The release publishes immutable versioned packages first and the mutable manifest last. A bad
network response, malformed manifest or invalid signature leaves the running app unchanged.
Only platforms with a published package appear in the manifest.

## Consequences

Browser, server and Windows builds do not run the updater. A consumer must ship one
updater-capable version through its old download path before later versions can arrive
automatically. Losing the private key strands those installed versions, so the encrypted key
needs a separate recovery copy.

## Check

Run `cargo test -p ark-ui --features desktop-updater updates::tests` and `scripts/ci.sh`. A
consumer proves the release path by installing its first updater-capable version manually,
then updating it to one staged version through the published endpoint without a forced restart.

## Amendment (2026-12-28): restart on its own, only when quiet

The person can turn on "Update automatically" (Settings, General; off by default; stored as
`{ "auto": true }` in `updates.json` in the app's config folder, not in the ARK store). With it
on, the app also looks for a version every six hours while it stays open, and restarts itself
once the update is ready. With it off, nothing changes: the app never restarts on its own.

A restart on its own never stops or cancels anything. It waits until the host reports no
blocker (`Host::blocker`) for two minutes in a row, checked every 15 seconds:

| Blocker | Known from |
|---|---|
| A chat turn, an agent's task, a lent model call | `Host::busy` |
| A question that waits for the person | the host's open approvals and the questions tasks keep |
| A message waiting in a chat's queue | the `chat_queue` records |
| A program an agent started | the process list (running or ready) |
| A Terminal with a program in front | the PTY's foreground process group is not the shell's own, or the Terminal is a program that has not ended. An idle shell prompt does not block |
| A schedule due in 5 minutes | the schedules' next times |
| The person at work | a key, click or scroll in any window in the last 2 minutes (`ark.updates.input`, at most one report every 30 seconds) |
| Something open the person is in the middle of | `ark.updates.hold()`; a page load or a closed window gives its holds back |
| Work being admitted now | `Admission::entering` |

Nothing may start between the last check and the end of the process. `ark-orchestrate` has one
gate for the process (`admission()`): two atomics, a `closed` flag and an `entering` count, no
lock. Every way work comes in calls `enter()` first and holds the ticket until the work counts as
running: `Orchestrator::start` (every task start, delegation, hand-off received and schedule
run), `Orchestrator::submit` and `submit_once` (before the task is stored, so a refused submit
leaves no task), a chat turn (`start_turn_with`), a phone change (`apply_client_mutation`), a lent
call (for the whole call) and a reflect (for the whole reflect). `restart_when_quiet` checks quiet, sets
`closed`, checks the count and quiet again, and only then calls the restart, which ends the
process. All of it is `SeqCst`, so an `enter` either sees `closed` and is refused, or the second
check sees its ticket or its work. A refused start fails as `OrchError::Restarting`: the page
keeps the text as a draft, a schedule's run waits in the store and runs after the relaunch, a
hand-off is sent again by its watch (ADR 0140). A message that was waiting in a chat's queue and
is refused stays in `chat_queue`, untouched, and starts after the relaunch
(`resume_chat_queues`). The phone gets the answer it already sends again on: `503`,
`mutation_unavailable` with `retryAfterSeconds` 5. The phone keeps an unresolved change unless
the code is `invalid_request`, `mutation_epoch` or `input_digest` (ark-ios `RuntimeClient`
`submitMutation`), and the refusal comes before the counter is used, so the same request goes
through after the relaunch.

The "Restart now" button keeps its path: the person chose it, so it stops work as before.
After a day of waiting, if the blocker is a program, the notice names it and still offers
Restart now. ARK never ends a program on its own. Windows has no restart here and no switch.
Linux compiles the same path and is not yet run.

The process ends through `app.restart()`, which runs `RunEvent::Exit` and so `Host::stop`. That
stays: `stop` flushes the stores. After the quiet check has passed, `stop` has nothing to end:
it only cancels runs and calls `stop_all` on processes that are running or ready, and both
are blockers. The test `stopping_after_the_restart_check_passed_ends_no_task_and_drops_no_queued_message`
holds it: a task waiting for a paused agent and a queued message are the same after `stop`.

A Terminal with an idle shell does not block, so its scrollback is not kept across an automatic
restart: the shell ends with the process. "Restart now" has always lost it too.

The notice says one line while it waits: "ARK restarts to update when you're not using it." with
Restart now. After 24 hours Ready, if the blocker is a program (one an agent started or one in
a Terminal), it says "ARK updates when <program> stops."; if the blocker is something the
person has open (a sheet, a dialog, a plugin's page, also in a window that closing hid), it says
"ARK updates when you finish what's open in ARK." and keeps Restart now; any other blocker keeps
the general line. A hold in a hidden window stays: it is unsaved work. With the switch off it says "Restart ARK to finish the update."

No capability entry was added for the four new commands (`ark_update_auto`,
`ark_update_set_auto`, `ark_update_input`, `ark_update_hold`). The existing update commands
have none, and `from_own_page` guards all four.

`ark.updates.hold()` is taken in one place on the page (`web/js/hold.js`): while a dialog or a
sheet is open (`dialog[open]`, `[data-ark-overlay]`), while a plugin's page is on screen (`.pl`),
while an upload is in course (`Progress` in `drop.js`) and while a dictation is recording,
starting or finishing (`DictationController.paint`).
