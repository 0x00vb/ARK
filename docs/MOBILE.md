# ARK for iPhone

Status: approved and in implementation. The first native and protocol slices exist.

## 1. Product decision

Build a native iPhone app in SwiftUI. The owner's explicit request for a native app triggers the
external-client protocol work named in the roadmap. The existing browser page remains supported,
but it is not the iPhone release and it does not decide the native app's navigation.

| Concern | Decision |
|---|---|
| Product | A pocket client for checking work, answering, and continuing a chat |
| First native release | iPhone, distributed through development builds and TestFlight before App Store review |
| Runtime | An ARK runtime at a stable HTTPS address |
| Authority | The runtime is the only authority for chats, work, approvals, files and results |
| Local state | Navigation, restoration hints and unsent drafts only |
| UI | SwiftUI screens. No embedded web app |
| Repo boundary | ARK owns the generic protocol. The owner-confirmed sibling `ark-ios` consumer owns the app |
| Android | Not in native v1. The browser page remains available |
| Minimum system | iOS 18.0. Support it and every later iOS release that can run the app |

The mental model is: **ARK is a team you message. Work happens on a computer. The phone lets
you check it, answer it, and keep it moving.**

The app is not a small Desktop window. It does not expose every panel, editor or setup control.

## 2. Native value

App Store release is gated on native utility, not a wrapper around the runtime page.

| Native capability | Person-visible value |
|---|---|
| SwiftUI Chats, Notifications, Conversation, Review, Result and Account | Native navigation, restoration, Dynamic Type and accessibility |
| Voice dictation | Speech becomes editable composer text and is never sent automatically |
| PhotosPicker and document picker | A photo or file can be attached without browser upload behavior |
| System share sheet | Results can be handed to another app |
| Keychain credential | The phone remains signed in without exposing a token to a URL or app storage |
| Native lifecycle handling | Foreground reconnects and resyncs. Background suspension is represented honestly |

App Review receives a stable review runtime and least-privilege review access that remains valid
through review, is explicitly revocable and is not a production bypass. Review notes explain the
native workflows. The app has no dependency on another installed app.

## 3. Jobs and navigation

The first release supports these jobs, in order:

1. See what needs me.
2. Answer a question or approval.
3. Check what is working and what finished.
4. Continue or start a chat.
5. Open and share a result.

Use three destinations. Frequent tab changes do not animate.

| Destination | Contains | Excludes |
|---|---|---|
| Chats | The root inbox, search and New chat | Projects, Terminal, agent setup, provider setup and a file tree |
| Notifications | Attention items that need a response | Push delivery; notifications are refreshed from the runtime |
| Account | Connected account and routes, appearance and settings | Protocol and runtime words outside Advanced |

## 4. Screens

### Pair this iPhone

The app opens with Google as the primary account flow. The account registry discovers compatible
Mac routes and the app connects to each route without asking the person to choose infrastructure.
This source path is implemented, but the registry is not deployed end to end. The accountless QR
fallback connects to a self-hosted runtime:

1. The existing client presents a versioned pairing grant in a QR code.
2. The app scans and validates the complete grant, then uses the unchanged pairing endpoint.
   The QR contains no device credential; the runtime issues one after the exchange.

A loopback-only runtime refuses Add an iPhone and explains that a reachable HTTPS address is
needed. The app has no manual address or separate pairing-code form. A QR code or link never
contains a credential or mutation.

### Chats

Chats is the root inbox. Notifications has its own destination for attention items. Results remain
in their conversation.

### Chats and conversation

Chats groups recent conversations and searches loaded titles locally. New chat chooses a project
and opens the composer. Account routes are discovered and managed by the account flow, not chosen
through a single-computer setup screen. Unavailable routes remain visible and read only.

The conversation top bar shows the chat title without a computer subtitle. Messages, activity,
results and simple agent questions stay in the thread, with natural-language choices inline. The
composer includes attachments, dictation, Send or Stop.

- The computer becomes fixed after the first message.
- Model choice stays in the overflow menu.
- A failed send keeps the draft and never claims it was sent without a durable receipt.
- Offline state is read only. No mutation queues silently.
- The composer stays above the keyboard and home indicator.
- Phone navigation never changes the chat shown on Desktop.

### Future Terminal artifacts

The iPhone does not yet have a generic path for interactive artifacts, so Terminal is not part of
the first release. If that path is added, Terminal must use it. It must not add a Projects section,
project page, Open Terminal button or standalone destination. The project-scoped protocol in ADR
0060 remains available for that future artifact.

### Review, result and Account

A short approval is an inline card. A long request is a page. Every choice has words and an icon;
destructive or lasting choices are separate. A resolved request says so and returns to its conversation.

The result screen previews text, Markdown, images and PDFs. Other files show their name, kind and
size with Download and Share. It does not recreate Desktop editors.

Account contains connected account and route state, appearance and sign-out. Advanced
contains the runtime address, protocol diagnostics and device details.

## 5. UI development kit

Use SwiftUI and system controls first. Do not add a general component library. Use ARK's paper,
ink, mist and one blue accent from `ark-site/BRAND.md`. Add a missing brand token at the brand
source before copying it into the app asset catalog.

| Primitive | Contract |
|---|---|
| `ARKScreen` | Safe-area aware title, scroll content and optional bottom action |
| `ARKRow` | Entire row is one action, 44 point minimum target, title, state and metadata |
| `ARKButton` | Primary, secondary and destructive roles with immediate pressed feedback |
| `ARKStateLine` | Icon plus words for online, reconnecting, offline, waiting, working and failed |
| `ARKEmptyState` | One image, one sentence and at most one action |
| `ARKComposer` | 16 point minimum text, attachment, Send or Stop and retained draft |
| `ARKApproval` | Request, scope, ordered choices, resolved state |
| `ARKResult` | Preview, file facts and system share action |

Rules:

- One primary action per screen or card.
- Every control is at least 44 by 44 points.
- Every action gives visible feedback in the same frame.
- Constraints prevent invalid actions before an error is needed.
- Content remains selectable. Control labels do not.
- Appearance follows System by default and supports Light and Dark.
- Reduced Motion removes movement but keeps useful opacity and state feedback.
- VoiceOver, Voice Control and Dynamic Type are release gates.
- Routine navigation is immediate. Occasional sheets use short ease-out transitions.

Target usability score is 10/10: discoverability, outcome visibility, recovery, mapping and
constraints each pass first-use observation.

## 6. External client protocol

ARK first extracts a generic protocol boundary before the app connects to it. ARK never depends
on or names iOS. Wording and display semantics stay computed in `ark-interact` and cross the wire.

### Compatibility

A version-independent, additive `/client/bootstrap` envelope returns the protocol majors served,
their latest minors, the runtime version and an update URL. After negotiation, `hello` returns the
selected major and minor, runtime-scoped capabilities, payload and upload limits, and the minimum
client protocol it accepts. A registered computer also returns the stable account route id.

A major change is incompatible. A minor version only adds optional fields, events or
capabilities. Clients ignore unknown object fields and unknown events, retain their sequence
cursor, and request a snapshot when an unknown event may affect the open screen. Stable enums use
an `unknown` representation in generated Swift. Timestamps are RFC 3339 UTC strings. Sequence and
mutation counters are unsigned 64-bit integers encoded as decimal strings so JavaScript, Swift and
Rust preserve the same range.

Protocol v1 stays additive through the first native release. A later runtime serves its current
and prior major together. The prior major cannot retire until a compatible iPhone build is
approved and publicly available for at least 12 months. Runtime release tests use the last
approved iPhone build, including a simulated delayed or rejected App Store review.

Capabilities are discovered at the runtime that owns the selected chat. A held chat uses a
chat-scoped handshake with its destination. Missing support says “Update this computer” and never
falls back to the origin runtime.

### Schema and client

ARK checks in generated JSON Schema and golden JSON fixtures for every phone-visible request,
response, event and error. CI fails when Rust types and checked-in schema drift. The Swift protocol
module is generated from that released schema, then pinned by the `ark-ios` release. Handwritten
transport code is allowed; handwritten duplicate wire models are not.

Every error has a stable code, a safe display sentence and optional retry information. Bounds are
part of the schema: string length, page size, event payload, upload part and full upload size.

### Event stream

Events have a stable id and sequence. The client reconnects with its last sequence. A retained
range resumes in order. A gap returns an explicit resync event and disables mutations until fresh
attention and open-chat snapshots arrive. The client consumes a bounded buffer, cancels the stream
when signed out, and backs off reconnects. iOS may suspend the app in background; the app makes no
claim that SSE continues there. Foreground always rechecks the session and resyncs before enabling
actions.

### Durable mutations

Every mutating request carries a server-issued epoch, a strictly increasing counter, operation,
target and input digest. One device sends one mutation at a time.

The runtime stores acceptance in one transaction before the effect: device, epoch, counter, input
digest, durable operation intent, high-water mark and accepted receipt. A restartable idempotent
consumer applies the intent and records completed, refused or no-longer-applicable. An exact retry
returns the first receipt. A counter reused with different input is refused. A lower counter whose
receipt aged out is reported as already applied and reconciled from a snapshot, never executed.
A counter may not skip a pending counter.

Send binds to the durable turn record. Approval binds to the kept question. Steer and cancel bind
to the named turn and become no-longer-applicable when it no longer exists. Attachment settlement
binds to the exact staged manifest and apply receipt. Epoch rotation is allowed only with no pending
intent. Revocation or expiry invalidates the epoch.

Failpoint tests restart before acceptance, after acceptance, during effect, after effect before
completion and after completion before response for send, approve, steer, cancel and attachment
settlement. No boundary may lose or repeat an effect.

### Conformance gate

- Rust server conformance tests and schema-drift CI.
- Golden fixtures decoded by Rust and Swift.
- Old-client/new-runtime and new-client/old-runtime matrix for supported minor versions.
- Web, Desktop, CLI and iPhone parity for chat, approval, result and error meaning.
- Simultaneous phone and Desktop navigation without shared selection.

ARK releases the protocol first. The app then pins that release.

## 7. Native authentication and local data

The pairing exchange issues one random `external_client` credential. Only its hash is stored by
the runtime, outside the legacy owner-token array so older binaries fail closed. It is bound to an
immutable device id, expiry and mutation epoch. Account pairing also records the installation id
for revocation and diagnostics. Re-pairing that installation replaces its earlier credential. The
editable device name is not identity.

The app stores the credential only in Keychain with a ThisDeviceOnly accessibility class. It
never enters UserDefaults, a file, URL, universal link, custom scheme, notification, crash report
or log. App Transport Security allows valid HTTPS only, with no broad exception.

The credential is accepted only by `/client/v1/*` on a client-only listener. It cannot authenticate
the runtime page, generic RPC, browser carrier, generic event stream or screen control. The typed
contract still includes bounded project terminal actions, so hiding a control is never treated as
authorization. Another signed-in device can revoke it immediately. A 401 removes only the rejected route credential and its route state; other routes and the account
session remain. Explicit sign-out attempts revocation for every route and the account before it
clears local credentials and protected data.

Google sign-in gives the app an ARK Account access token with `runtime.pair`. The implemented
source flow discovers compatible Mac routes and obtains a route-bound assertion for each route.
The registry deployment and real-account end-to-end proof remain open. The app sends that
token only to the ARK Cloud API, which returns a 60-second ES256 assertion addressed to the exact
runtime route. The app sends that assertion as the bearer credential to
`POST /client/v1/account-pair`; the account token never reaches the computer. `ark-account`
verifies the API's
separate pairing JWKS, issuer, route audience, type, `azp=ark-ios`, scope, owner `sub`, route id,
`iat`, `exp` and one-use `jti`. Credential issuance and the persisted `jti` hash share one locked
write, so a process restart cannot replay an assertion that has not expired. The account registry
returns no runtime credential.

First release keeps chat lists, titles, results and drafts in memory. It stores no persistent
work-content index. Downloaded previews use protected temporary files and are removed after the share or
preview session. A cold offline launch shows connection state and no work content.

A restored backup or app install on another device has no usable credential. Reinstall requires
pairing again.

## 8. Future APNs and links

The Notifications destination shows runtime-refreshed attention items. APNs push delivery is not
included in the current binary. The following relay flow is a future proposal, not an implemented
or deployed capability. Apple credentials never ship in a self-hosted runtime.

1. The attested app registers its APNs token directly with the relay and receives a route id plus
   route-bound send and manage capabilities. No ARK Account is required.
2. The app keeps manage in Keychain and hands only route id and send to its paired runtime.
3. The runtime can request only a fixed generic payload for that route. Capabilities are hashed,
   expire, rotate, revoke and cannot address another device.
4. The relay separates sandbox and production, deduplicates request ids, applies per-route quotas
   and retains no work content.
5. A tap routes by validated ids inside the app, reconnects to the bound runtime and fetches fresh
   state before showing or enabling an action.

The app and self-hosted runtime remain fully usable in foreground without the relay. Relay outage
delays notifications but does not delay work or foreground refresh. Native push for arbitrary
self-hosting is not claimed until the relay path passes production APNs tests.

Universal Links may use an ARK-owned HTTPS domain with its associated-domain file. Arbitrary
self-hosted domains cannot be entitlements and therefore enter only through the in-app QR scanner.
A custom scheme never carries credentials. No incoming link executes a
mutation.

## 9. iOS implementation and release gates

The app target uses Swift 6 strict concurrency, Approachable Concurrency and MainActor default
isolation. Protocol models remain nonisolated value types. Use URLSession, Codable, structured
cancellation and an AsyncSequence SSE adapter. Prefer no third-party SDK in v1. Use Swift Testing
for logic and XCTest only for UI automation and performance.

Before release, record:

| Gate | Evidence |
|---|---|
| Project | Bundle id, minimum iOS, version/build policy and ARK protocol pin |
| Signing | Owner-selected team, automatic development signing, distribution signing and archive validation |
| Entitlements | Only the ARK-owned Associated Domain, where used. Add Push Notifications if the relay ships |
| Configurations | Debug, TestFlight and App Store use correct runtime environments. Add APNs configuration with relay delivery |
| Privacy | `PrivacyInfo.xcprivacy`, privacy nutrition answers, support URL, privacy-policy URL and data retention |
| Store record | Name, subtitle, description, keywords, age rating, export compliance, accessibility declarations, icon and screenshots |
| Review | Stable review runtime, review access, notes and no expiring pairing step |
| Quality | Crash and hang diagnostics without secrets, network logs with private values redacted |
| Distribution | Clean archive, export validation, TestFlight install, upgrade, reinstall and revoke tests |

Only the owner submits or releases. Building, signing for development, archiving and preparing
App Store artifacts are implementation work; public TestFlight or App Store submission needs the
owner's explicit request and App Store Connect access.

The app signs in to an existing ARK Account and does not create account credentials. The account
registry deployment and real-account route-continuity proof remain release gates. Reassess account
deletion requirements before submission if account creation becomes available in the app.

## 10. Test matrix

Release automation must cover all protocol and model states, fixture decoding, mutation failpoints,
offline transitions, restoration, redaction and accessibility identifiers. UI tests must cover pairing,
Chats, Conversation, Review, Result, Notifications, Account and sign-out.

Simulator matrix:

- smallest supported iPhone;
- current standard iPhone;
- light and dark;
- Dynamic Type through accessibility sizes;
- VoiceOver labels and ordered focus;
- Reduce Motion;
- portrait, landscape and software keyboard;
- online, reconnecting, offline, revoked, old runtime and unknown event.

Physical evidence requires one older supported iPhone and one current iPhone. It covers QR scan,
pairing, Keychain persistence, safe areas, keyboard, PhotosPicker, document
picker, share sheet, background and foreground, device lock, poor network, TestFlight upgrade,
reinstall and revoke. Simulator output is not evidence for touch feel, APNs production, camera,
device lock or TestFlight.

APNs token registration and tap routing remain future acceptance work if the relay is implemented.

Five first-use participants start with an unlocked phone. They exercise Google account discovery
after registry deployment and the accountless QR fallback. All five must connect and answer without
help. At least four must complete
every other core job without help. Nobody may cause an unintended mutation.

## 11. Delivery order

| Phase | Repo | Deliverable | Gate |
|---|---|---|---|
| 0. Decisions | ARK and workspace | External protocol ADR, native auth ADR, APNs relay ADR, minimum iOS and owner-confirmed repo boundary | Independent design QA says GO |
| 1. Protocol | ARK | Types, schema, compatibility, chat-local calls, SSE resume and durable mutations | Conformance, failpoint and cross-version tests pass |
| 2. App foundation | `ark-ios` | Generated models, transport, pairing, Keychain, restoration shell and UI kit | Unit, fixture, accessibility and snapshot checks pass |
| 3. Core app | `ark-ios` | Chats, Conversation, Review, Result, Notifications and Account | Core UI tests and parity tests pass |
| 4. Native services | ARK, relay and `ark-ios` | APNs, notification routing, pickers and share | Sandbox and production APNs plus physical-device checks |
| 5. Distribution | `ark-ios` | Signed archive, TestFlight, metadata and review runtime | Release QA says GO; owner approves submission |

## 12. Acceptance criteria

1. A new person connects through Google account discovery or scans a complete QR grant without written help.
2. Phone and Desktop show different chats without moving each other.
3. A phone message appears once on Desktop. Response loss and retry never repeat it.
4. One approval closes on every client. An already-resolved notification explains that state.
5. Offline state never sends, approves, stops or uploads silently.
6. Chats look the same wherever they run. A computer is named only when its being offline blocks a
   send, and a send never falls back to another runtime.
7. Unknown protocol additions do not crash the app. Incompatible major versions give one clear
   update path and disable mutations.
8. Revocation closes the stream, invalidates the epoch, removes local secrets and prevents push.
9. Attachments reach only the selected chat's runtime and never leave partial project files.
10. Native screens, notifications, pickers, share, restoration and accessibility demonstrate
    utility beyond a repackaged website.
11. Swift tests, Rust conformance, simulator matrix, physical iPhone matrix, TestFlight upgrade and
    clean archive all pass.
12. App Store metadata, privacy disclosures, review notes and stable review access are complete.

## 13. First-release cuts

- Desktop's Agents canvas
- Rich teammate configuration
- Full file tree and editors
- Browser and Computer control
- Billing and Cloud machine lifecycle
- Custom swipe gestures
- Voice input beyond the system keyboard
- Persistent offline chats or drafts
- Arbitrary self-hosted Universal Links
- Android native app
- Interactive Terminal artifacts, until the generic artifact path owns their presentation


Protocol1.5 adds optional `ChatSummary.participants`, the sorted names of agents assigned work for the chat through durable reporting and delegation links. Missing/null means unknown; an empty list is known empty. It does not prove an agent contributed a message or grant authority. Clients may show up to three faces with an overflow count, and expose all assigned names to accessibility. Legacy runtimes retain the neutral identity. The minimum supported minor version stays unchanged.

Protocol1.6 adds optional `ChatSummary.agent` with name and role. The runtime advertises
`agents.conversations` when it supports persistent agents. Agent chats use a project-qualified
ID on the existing chat read, result and mutation endpoints. An underlying agent session ID
resolves to the same agent route. Sends use the agent's profile and durable device mutation
identity. They do not use the app-default chat loop. Agent task results retain their full text,
originating author, approvals and produced output access. Agent creation and completion invalidate
phone snapshots even without a desktop listener. Feed lag invalidates chats and open conversations.
The native client groups Agents and Chats and searches roles. Missing metadata preserves ordinary
chat behavior. A matching runtime release is required; this change does not deploy a Cloud image.

Protocol1.11 adds an agent-first model for a phone. The runtime advertises `agents.threads` beside `agents.conversations`.

| Call | Shape |
|---|---|
| `GET /client/v1/agents` | `{"agents":[{project, project_name, name, title, look, role, state, asking, running, updated_ms, preview, program}], "links":[{project, from, to, may, flow}]}`, the rows of host `agents {all:true}`; `links` (1.18) is who works with whom: `from` asks, `to` works, `may` when the list of `from` names `to`, `flow` `none`, `past` or `live`. Absent from older runtimes, and for the agents of an older computer; `look` (0.43.0, ADR 0112) is the app's avatar key, empty when none, absent from older runtimes. `location {runtime, project}` is where the agent lives: two rows with the same one and the same `name` are one agent, listed by two computers |
| `GET /client/v1/agents/{project}/{name}/conversations` | `{"conversations":[{id, title, updated_at, turns, running, asking, default}]}`, newest first. Path segments are percent-decoded and checked. An unknown agent is `404` with code `agent_missing` |
| Mutation `agent.conversation.start` | input `{project, agent}`. Idempotent per mutation id. The receipt's `resourceId` is the new conversation (session) id. `refused` for an agent on an agent program, `no_longer_applicable` for an agent that is gone |

Each conversation id is a plain session id that opens with `GET /client/v1/chats/{id}`. `agent:<project>:<name>` stays the default conversation. `chat.send` to a conversation id runs the task in that conversation (`TaskSpec.thread`); while a task runs there, the text steers it. A send is `refused` for an agent on an agent program and for a session that is not that agent's conversation. The conversation read shows that conversation's tasks only. `GET /client/v1/chats` also lists each agent's non-default conversations that have turns, with `agent` set. The minimum supported minor version stays unchanged.

Protocol1.12 lets a phone do what the page already does. Each call runs the page's own server
function. A mutation's receipt says `completed`, `refused` (with words to show) or
`no_longer_applicable`.

| Capability | Operation | Target, input |
|---|---|---|
| `chat.rename` | `chat.rename` | chat id, `{title}`. An agent's chat is refused |
| `chat.stop` | `chat.stop` | chat id, `{}`. An agent's chat stops that conversation's tasks |
| `chat.attachments` | `chat.send` | chat id, `{body, uploadId}`. Files staged with `POST /client/v1/uploads` |
| `agents.rename` | `agent.rename` | `agent:<project>:<name>`, `{title}` |
| `agents.delete` | `agent.delete`, `agent.restore` | `agent:<project>:<name>`, `{}` |
| `schedules.control` | `schedule.pause`, `schedule.resume`, `schedule.run`, `schedule.delete` | the agent's chat id, `{schedule}` |
| `tasks.change` | `task.change` | the task's id, `{state: "done" or "open"}` or `{agent}` |
| `tasks.create` | `task.create` | the project's id, `{title}` or `{title, due}` |
| `tasks.due` | `task.change` | the task's id, `{due}`; empty clears it |

Protocol 1.18 adds `turns` to a chat read: what each turn said between its actions, kept after it ends
and after a restart. Each turn has `id`, `after` (the message to draw it under; absent, it comes
first), `running`, `writing` (the words no action has ended yet) and `parts` in order. A part has
`said` (never cut), `steps` (its last 5 labels, the window's words; a read carries the newest 200)
and `stepCount` (all of them). The answer stays only in `messages`. `turns` is absent from an older
runtime, and when nothing was said or done.

For the words as they are written, open `GET /client/v1/events?words=1`. Events with `words`
(`{chat, turn, text}`) then arrive a few times a second. `text` is all the words so far: replace,
do not append. They change nothing to read again. A linked computer's chat sends none: its words
come with each read.

Protocol 1.17 adds `canContinue` to a chat read. True when the chat's last turn stopped halfway or was stopped, with
nothing running: offer Continue and send "Continue" with `chat.send`, as the window does. Re-read the
chat on `turn_finished`; a linked computer's chat carries that computer's answer.

Protocol 1.18 adds `task.create`: a new task on the project's own list, on the computer that answers
the phone, owned by nobody. `due` is a day (`2026-12-31`) or a time with its zone
(`2026-12-31T15:00:00+01:00[Europe/Madrid]`). The receipt's `resourceId` is the task's id.
It also adds `{due}` to `task.change` (capability `tasks.due`): the day or time of a task, as the
page writes it.

Protocol 1.16 adds `task.change`. `{agent}` hands the task to an agent of its project, which starts
now, or on the task's day when that is later. Continue on a stopped task is the same write with its
own agent. A refusal's receipt says why in `display`, ready to show. A task that is running is
neither handed over nor marked done: stop it in its chat first.

`POST /client/v1/uploads` takes `{uploadId, parts: [{path, data, offset}], cancel}` and answers
`{written}`. It needs no mutation counter: a part sent again is written once. A part holds at most
`uploadPartBytes`, an upload at most `uploadBytes`, and one device never reads another's upload.
`chat.send` moves the files into the chat's project. Up to 8 pictures of 3.5 MB each go to the
model; other files are named in the message. A running conversation refuses files, and so do chats
tied to a board item or an agent on a linked computer.

The page has no way to delete a chat or to remove a project from its list, so the protocol has
neither.

Protocol1.13

| Capability | Operation | Target, input |
|---|---|---|
| `agents.commands` | `agent.command` | chat id as for `chat.stop`, `{command}`: `compact` or `skills`. The receipt's `display` is the reply in plain text |

Each row of `GET /client/v1/agents` lists its `commands`: `{name, summary, runs_there}`. With
`runs_there` false the app's own control does it (new, resume, model, stop) and nothing is sent.

Protocol1.14 adds `GET /client/v1/done` (capability `attention.done`): what each agent did, as
Desktop's list (ADR 0183), newest first, at most 100, linked computers included. `chatId` is null
when the phone cannot open the chat. Marking as seen and clearing are not offered yet.

Protocol 1.15 adds `GET /client/v1/tasks` (capability `tasks.list`): the tasks of the Tasks page, as it
words them, at most 200, open ones before done ones, those kept on a linked computer included, each once.
A linked computer that does not answer in the page's time (3 seconds) is left out. It is read only.
`status` is `todo`, `doing`, `ask` (it waits for the person), `stopped` (its run ended without
finishing it) or `done`, decided by the runtime. `blocked` says why a task cannot go on. Grouping by
date is the client's. A board that cannot be read is left out. Like `done`, a hub token is refused.

Protocol 1.18 also adds `GET /client/v1/notes` and `GET /client/v1/notes/{id}` (capability
`notes.read`): the pages of Notes, newest first, linked computers included; one note carries its
Markdown, its tasks and what you decided on them. A note named like a file that holds keys
(`.env`, `*.pem`, `*.key`) is not sent. The rule reads the name, not the text. A page over 512 KB
has an empty `body` and a `note` saying why. A hub token is
refused.

Protocol 1.18 also adds `GET /client/v1/chats/{id}/changes` (capability `changes.read`): the files
each of the last 50 turns changed, with the text before and after, from the same records the
window's changes view reads. Each turn's `messageId` is the id of the message in the chat that
its changes belong under (a turn still running may have none there yet); `index` only orders the
turns. A linked computer answers only for a chat it made for the runtime it joined; for another it says `chat_missing` (404). Files made to be opened and files whose name says they hold keys are
left out. A version over 512 KB, not text, or past 4 MB in one answer has a `note` and no text.

Protocol 1.18 adds `chatId` to a question of Home: the chat it waits in, read with
`GET /client/v1/chats/{id}`. Absent for a question of a linked computer, whose chats this phone
cannot open.

Protocol 1.19 adds `GET /client/v1/usage` (capability `usage.read`): how much of each AI plan is
used, the report of host `plan_usage`. `today` is the computer's local day, in days since 1970. Each
of `plans` has `account`, `name`, `reportedMs` (absent when the plan has not reported), `windows`
(`bucket` for a window of one model or feature, `minutes`, `usedPercent`, `resetsAt`, and `runsOut`
only when it is used up before it resets; times in Unix seconds) and `uses` (`agent`, absent for
chats that ran no task, `model`, `day`, and `share`, the percent of ARK's own use of the plan). A
client shows no usage screen or line when the capability is absent. A hub token is refused.
