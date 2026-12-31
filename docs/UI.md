# ark-ui: the graphical workspace

`ark-ui` opens an ARK app in a window: the conversation, what the agent is doing, approvals,
sessions, and inline views of context, usage, state and traces. It opens the same
`ark_interact::App` the terminal shell opens, so commands, sessions, labels and traces mean
the same thing in both. It holds no agent logic: one `Interaction` drives the one runtime.

```text
 ark-runtime          ark-interact            ark-ui
 ┌────────────┐      ┌───────────────┐      ┌──────────────────────────┐     ┌──────────────┐
 │ Harness    │ ◄──► │ Interaction   │ ◄──► │ Host  (call / events)    │ ◄──►│ web/ page    │
 │ Approval…  │      │ App, Report   │      │  ├ Tauri window (desktop)│     │ + app scripts│
 │ Cancel,    │      │ activity,     │      │  └ HTTP + SSE (serve)    │     │   (window.ark)│
 │ Steering   │      │ trace, inspect│      └──────────────────────────┘     └──────────────┘
 └────────────┘      └───────────────┘
```

## Three ways to run

| Mode | How | Needs |
|---|---|---|
| Native window | `ArkUi::new(app).run_desktop(tauri::generate_context!())` | feature `desktop` (default), Tauri |
| Local browser | `ArkUi::new(app).serve("127.0.0.1:0").await` prints a URL with a token | nothing extra (`default-features = false`) |
| Your own front-end | `ArkUi::new(app).open().await` gives a `Host`; call it and subscribe to its events | nothing extra |
| A runtime elsewhere | `ArkUi::new(app).access(Access::Tokens(..)).serve(addr)` on a server; clients use `remote::Client` or `remote::run_window(url, token, ctx)` | saved access tokens, a TLS proxy ([`REMOTE.md`](REMOTE.md)) |

A headless consumer depends on `ark-sdk` alone and never compiles Tauri. The writer example
serves in a browser without the desktop feature: `writer --serve`.

## What the workspace shows

| Area | Contents |
|---|---|
| Conversation | Your messages, streamed answers, and the agent's work as short activity lines ("Reading chapter-04.md"). A work block folds to one line ("Reading notes and 2 more steps") when the turn ends. A tool row opens on click: arguments, the result the model saw, duration, approval, and what it added to the context. |
| Composer | Model, and a quiet "24% context" meter that runs `/context` when clicked. The model menu lists models by backend (subscriptions, Ollama, APIs with a key). Claude Code and Codex models with effort choices open an effort page; a spec keeps it as `model@effort`. A backend that is not ready shows the step that fixes it, and an API without a key a field to paste one (checked, then kept in the system keychain). An app can draw this menu itself (`ark.modelPicker`); then, while the app says no model is chosen, the button asks for one and sending opens the menu with the text kept. |
| Sidebar | Search, New chat ("New chat with {agent}", ⌘N), then the agents: ARK first, then pinned, then most recent, as tiles (face, name) and then rows (face, name, latest chat title, age). A dot marks one working, a badge one that needs you; a folder name shows only when two agents share a name. One tab stop: arrows, Home, End, typeahead; the menu (right-click, long press, Shift+F10) has New chat, Chats and Pin. A click opens the agent's latest chat in its own folder (ARK: the newest chat with turns of any folder). No project tree and no chat rows (ADR 0110). Settings at the bottom. |
| Top bar | The title (the chat's, or the project's over one of its views). With app views marked `nav`: tabs, "Chat" first. On the right, a + menu: Terminal, Browser, Files, then app panels marked `nav`. |
| Side pane | What the person or the agent opened, beside the conversation: Terminal, Browser, Files, an artifact, an evidence record, an app panel. Tabs, resizable. Closed, the conversation gets the width. |
| Terminal | The project's shell, in its folder (one per project; closing the tab keeps it, reopening re-attaches with its scrollback). The agent's `present` may type a command at the prompt; the person presses Enter. |
| Browser | A page with an address bar; words become a search, and `localhost:3000` (or `127.0.0.1`, `[::1]`, `*.localhost`) opens over http. In the window the page is a view of its own over the pane (ADR 0044), so any site shows; it steps aside while ARK's menus, palette or dialogs cover it. An address that does not answer says "can't be reached" with Try again; a line under the bar shows a load. In a browser it is a frame: a page that refuses frames says so, with Open in your browser (`frame_check`; pages on this machine or a private network are not asked and may show blank). |
| Processes | When the app offers processes (ADR 0041): what agents started (command, folder, state, address), the selected one's live output, Stop, and Open in the Browser. Opens when a process starts in the project the window shows; a process started with `open` opens that page in the Browser once ready. |
| Files | The project's folder. A file opens in a tab of its own (see [Files](#files)). A path outside the folder is refused. |
| A file | A spreadsheet as a grid, a document as a page, text in an editor: the file the agent works on, edited in place. A turn that wrote files ends with a card per file that opens it. |
| Inline reports | `/context`, `/usage`, `/state`, `/trace` and every other command render in the conversation. There is no permanent inspector. |
| App views | An app's `ark.view` takes the main column in place of the conversation (ARK Desktop's graph, agents and tasks). The "Chat" tab, or choosing a chat, brings the conversation back. |
| Settings | One page in the main column for the app's and the account's configuration, with the sections apps register (`ark.setting`), then ARK's own (Appearance, Capabilities, Permissions). Sections marked `advanced` (the app's, then Skills and Tool servers) stay behind the Advanced disclosure. Direct links open the section and its navigation. Additional appearance options are collapsed until requested. A project's own settings are in its menu. |
| Settings › Appearance | ARK's own section: System, Light or Dark, then a palette for the scheme in use. Light: Light, Grok Light, GitHub, Xcode, Solarized Light, Catppuccin Latte, Gruvbox Light. Dark: Dark, Grok Dark, Monokai, Dracula, Solarized Dark, Nord, Tokyo Night, Catppuccin Mocha, Gruvbox Dark, One Dark. The choice is kept in the page's storage and set on `<html data-theme>` before the first paint; `data-color-scheme` says light or dark. Until the person chooses, the app's `.theme(...)` applies. Pages that draw their own colours read those attributes and listen for `ark:theme` on `window` |
| Settings › Vault | ARK's own section, when the app has connections: the logins and tokens the person keeps (ADR 0179). New, edit, Replace, Delete with Undo, Import from a password manager's CSV. A value is never shown. A login says who may use it without being asked (with Remove) and when it was last used, and when ARK stopped trying it, why, with one button ("Asked for a code. Try again"). On a touch screen it is the list only. The card of `vault.ask` saves one from a chat |
| Settings › Skills | ARK's own section: the skills of the project folder and the store (name, "This project" or "All projects", description). Add skills opens the Terminal in the project folder with `npx skills add <package>` typed; Enter is the person's |
| Settings › Tool servers | ARK's own section, when the app has plugins: the MCP servers (running or why not, their tools, the command), Add (a name and a command, or a pasted `mcpServers` snippet), Restart, Remove (a second click confirms). The same as `/plugin`. An app section with the id `plugins` replaces it |
| Boards | In an app that runs agents, one board per goal, in the side pane beside the chat ([`ORCHESTRATION.md`](ORCHESTRATION.md#the-boards), ADR 0083): the goal's work as To do, In progress and Done. It opens when this window's chat makes a board, when the agent presents one, or from the palette; a board item waiting for you marks ARK's tile. The goal is renamed in place; More deletes the board with its items. A card is a status circle, a title and its owner; "Needs you" and a dot while its agent works are the only marks. Drag moves a card (a line shows where it lands), the circle completes it, + adds one (Enter keeps the box open for the next). A click opens it in the board's place, with Back (or Escape): title and note in place, owner, "Give to…" an agent (starts a task linked to it), what blocks it, each run's answer and files, its history, Delete (with Undo). Keys on a card: Enter opens, Space completes, Backspace deletes, arrows move the focus, Shift with arrows moves the card. Changes by agents and other windows glide into place |
| Agents' questions | An orchestrated agent's approval waits in a tray at the bottom right, whatever the main column shows. In the native window, a question that arrives while the window is not in front (hidden, minimized, another app in use) also shows a system notification. |
| What waits for you | In the same tray, above the questions: work you started that failed and results posted into a chat while you were elsewhere, in any project (ADR 0043). A row opens its chat, or shows why the work failed when it has no chat; x or Delete clears it. The terminal's `/waiting` lists the same items |

Narrow windows (up to 760 px, or up to 1000 px with the pane open) fold the sidebar into a
drawer opened from the top-left button. Below 760 px an open pane covers the window.

## Files

What the window does with a project's files ([ADR 0019](adr/0019-files-are-shared-in-place.md)).
The file in the folder is the only copy: the agent's `files.*` tools and the window read and
write it, and each sees the other's changes.

| | |
|---|---|
| Open | A file card in the conversation, "Open file" in an answer's changed files, the Files panel, the agent's `present {view: "file", path}`, or a stored copy of the file (an artifact with a `path`). Each file is a tab; the view follows the kind the host reports (`text`, `markdown`, `sheet`, `document`, `pdf`, `image`; [ADR 0021](adr/0021-an-output-is-a-file-with-a-kind.md)) |
| Spreadsheet | Click selects, typing replaces, Enter or a double click edits, the bar above shows the cell's formula. Arrows, Tab, Shift for a range, Delete clears, copy and paste as tab-separated text, sheets at the bottom. Each change saves at once as `{cell, value}`; formulas are computed again |
| Document | Type to change a block; Enter starts the next; `# `, `## `, `- `, `1. ` at the start of a line make a heading or a list; ⌘B and ⌘I; Tab indents a list item. Saves itself a moment after typing stops, as block edits |
| Text | The editor, saved with ⌘S |
| Markdown | A page, with the project's images it links to (`![chart](chart.png)`); Edit shows the text, saved with ⌘S |
| PDF, image | The file itself (`file_media`): a PDF in the browser's own viewer. Read only |
| Map, 3D model | A consumer's registered `ark.fileViewer` uses an immutable snapshot in the same tab. Map source stays editable through Source. Missing viewers and unsupported platforms keep the file and external-app recovery. In development under ADR 0071 |
| Someone else's change | The tab reads the file again when the agent (or another agent) writes it, or the window comes back to the front, unless the person has unsaved typing. A document edit based on an old version is refused and the tab reloads |
| What the agent is told | While the tab is visible: the file, the cell or block selected, and what the person changed since their last message (`edited`) |
| Open in its app | When the runtime is local (`ark.isLocal()`), for any file ARK has a format for |

## Keys

Written the Mac way. On Windows and Linux ⌘ is Ctrl, and the page shows them that way ("Ctrl+K")
(`web/js/keys.js`: `mod(e)` and `label()`; the system is the one the browser reports). In the
desktop window, reload and print keys do nothing and the browser's menu shows only on text, a
link or a selection.

| Key | Action |
|---|---|
| ↩ | Send. While the agent works: the message reaches the agent at its next step |
| ⌘↩ | While the agent works: queue the message for the next turn |
| ⇧↩ | New line |
| esc | Close the palette, else deny a pending approval, else stop the turn, else close the pane |
| ⌘K | Command palette |
| ⌘N | New chat |
| ⌘, | Settings (when it has a section) |
| ⌘B | Sidebar |
| ⌘\ | Side pane |
| ⌃` | Terminal |
| ⌘T | Browser (in the window; a browser keeps ⌘T for itself) |
| ⌘P | Files |

A message sent while the agent works waits above the composer as "Sending" and joins the conversation where
the agent read it. A steer that arrives after the agent's last step becomes the next prompt.

## Approvals, cancel, sessions

- Approvals come from the runtime's `ApprovalGate` through `ChannelApprover`, the same path
  the shell uses. The card offers Allow and Not now, with "Always allow this" as a small choice
  under them. The window only shows the question. The tray of questions floats over the chats;
  each thread keeps room at its end so a question never covers the agent's last lines.
- With `App::orchestrate`, the orchestrator's agents ask through the same approver. Their
  request carries `agent` and `task`; it is answered from the tray and outlives the
  conversation's turn. esc denies only the conversation's own question.
- The headline is `ark_interact::approval_title`, the same in the terminal and the window:
  "The agent wants to run:" for the conversation's own question, "reader-a (task t-…) wants
  to run:" for an agent's.
- Stop uses the turn's `CancelToken`. A cancelled tool call kills its process group.
- Several chats can work at once (ADR 0017). Moving to another chat while a turn runs leaves
  it running in the background: the sidebar marks it with a dot, its questions wait in the
  tray under "In ‹chat›", and opening it again shows its turn as it goes. A chat in the
  background ends with its turn; its session is stored as usual.
- While an agent uses the person's computer (ADR 0018), the top bar shows "‹who› is using your
  computer · Stop". Stop takes the screen back; nothing shows otherwise.
- Opening a session loads its stored turns for display (paged, "Show earlier turns") and
  restores ARK working state. The model still receives only the bounded carry-over: stored
  transcript is not model context.

## Building a workspace

From ARK Desktop (`ark-desktop/src/main.rs`, `setup.rs`), trimmed; its `ui_files!` macro is
one `.asset` per file:

```rust
let ui = ArkUi::new(app(root, secrets)?)
    .asset("logo.svg", include_bytes!("../ui/logo.svg").as_slice())
    .asset("desktop.js", include_bytes!("../ui/desktop.js").as_slice())
    .asset("desktop.css", include_bytes!("../ui/desktop.css").as_slice())
    .theme(Theme::Light)
    .keep_running(true)
    .accent("#335eb7")
    .logo("logo.svg")
    .script("desktop.js")
    .stylesheet("desktop.css")
    .welcome("What should we work on?", "")
    .suggestion("Make a checklist", "Make a packing checklist for a three-day work trip and save it as packing.md.")
    .handler("desktop.folder", |ctx, _v| async move {
        let dir = ctx.engine.workspace_dir(&ctx.project.id)?;   // in the app: ~/Documents/ARK/<name> on a Mac
        std::fs::create_dir_all(&dir)?;
        Ok(json!({ "path": dir }))
    });
```

| `ArkUi` method | Purpose |
|---|---|
| `new(app)`, `.start(Start)` | The app, and model/project/session choices as the shell's flags give them |
| `.accent(css)`, `.logo(asset)` | Theme colour and logo |
| `.theme(Theme::Light)` | The theme until the person picks one in Settings › Appearance (default `Theme::System`) |
| `.welcome(title, line)`, `.suggestion(label, prompt)` | Kept for compatibility. The page no longer draws them: an empty chat shows a typing mark, then a local greeting (ADR 0103) |
| `.asset(path, bytes)` | A file the page can load, served at `ext/<path>` |
| `.frame_asset(path, bytes)` | Trusted shipped HTML at an exact `ext/<path>`. Its HTTP response permits same-origin embedding. Root pages, ordinary assets and error responses still refuse embedding. Use a restrictive frame CSP and a worker for untrusted bytes; this does not create an authority sandbox |
| `.wasm_worker_asset(path, bytes)` | Trusted confined `.js` worker entry. Only its successful exact HTTP response permits WebAssembly compilation, never JavaScript eval. Connections are denied. Same-origin module imports remain possible, so the worker should replace `Worker` itself. Root and ordinary asset policies are unchanged. Only the HTTP serve path sends this header; a native window keeps the app's own CSP |
| `.script(asset)`, `.stylesheet(asset)` | Load an asset as a module or stylesheet after ARK's own |
| `.handler(name, f)` | A backend method the app's scripts call with `ark.ext(name, params)` |
| `.keep_running(true)` | The native window: closing it hides it and the app keeps running (schedules, agents' work), with Open and Quit in the menu bar (macOS) or the tray (Windows, Linux); the Dock icon opens it again. Default: closing quits |
| `.open()`, `.serve(addr)`, `.serve_background(addr)`, `.run_desktop(ctx)` | Start |

A handler gets `HandlerCtx { engine, project, emitter }`. `emitter.emit(name, payload)`
pushes an event the page receives with `ark.on(name, fn)`; ARK Desktop sends the progress
of a Copy to Cloud this way (`desktop:cloud_copy`).

## The page extension API

App scripts register on `window.ark`. ARK does not know what any of it means.

| Call | Registers |
|---|---|
| `ark.projectSection`, `ark.rail` | Removed (ADR 0110): calling either throws `RemovedExtensionPoint`. The sidebar lists agents; a pinned agent is pinned from its tile |
| `ark.panel({ id, title, icon, nav, presents, wide, fill, render })` | A side-pane panel; `nav: true` lists it in the top bar's + menu. An app panel with the id `terminal`, `browser` or `files` replaces ARK's, and an app panel's `presents` wins over a built-in one for the same view |
| `ark.view({ id, title, icon, nav, render })` | A view of the current project in the main column, in place of the conversation; `nav: true` makes it a round button in the sidebar's foot, beside the profile (a string names it). Built once, kept while hidden |
| `ark.action({ where: "agent", label, when(ctx), run(ctx, api) })` | An item in an agent tile's menu, not ARK's; `ctx` is `{ agent: { name, project, title } }`. `agent_end` and `agent_restore {project, agent}` end and bring back an agent in any folder |
| `ark.newAgent({ open({ location }) })` | What the sidebar's + does (ADR 0112): make an agent in that folder and open its chat. Without it, + starts a chat |
| `ark.setting({ id, title, icon, advanced, render(el, api) })` | A section of the Settings page; `advanced: true` lists it under Advanced |
| `ark.plugin({ id, name, summary, category, icon, render(el, api) })` | Register an optional app integration in Plugins. Use a bundled same-origin image URL. The detail renderer may return `{ dispose() }`; ARK calls it on Back, detail replacement or leaving Plugins. Listing an entry never enables it. |
| `ark.modelPicker({ label(model), render(el, { close }) })` | The app draws the composer's model menu. `label` gets the host's model ("claude sonnet") and returns the button's text, or `{ text, missing: true }` while nothing is chosen. `ark.refreshModel()` asks again after the app's state changed |
| `ark.onSubmit(fn)` | `fn(text)` sees each message before it is sent (typed, queued or a suggestion; not `/commands`). Returning true (or a promise of true) means the app took it and nothing is sent |
| `ark.artifactViewer({ id, label, match, primary, presents, wide, render })` | A view of an artifact; when several match, the artifact header switches between them (plus Raw) |
| `ark.fileViewer({ id, kinds, render })` | A trusted consumer viewer for `map` or `model`. `render(el, file, api)` may return a promise of `{update, dispose}`. It must resolve only after parsing and rendering succeed. `api.read(offset)` reads one immutable chunk, `signal` cancels, `changed()` retries, `setFocus(selection)` reports bounded fields, and `h` creates DOM. `await api.confirm(label)` waits for one host-owned local opening choice beside Cancel (nonempty text, at most 80 characters), without creating a grant. Snapshot copying may already have occurred. No path to the native filesystem is supplied |
| `ark.toolRenderer({ match, render })` | How a tool call's full output renders when its row is opened |
| `ark.action({ id, label, icon, where, when, run })` | A button on an artifact, or an entry in the ⌘K palette |
| `ark.status({ id, render })` | A line at the bottom of the sidebar |
| `ark.on(name, fn)` | App events, and ARK's own as `ark:<kind>` (`ark:turn_finished`, `ark:event`, ...; in a browser also `ark:reconnecting`, `ark:disconnected` with `retry()`, `ark:connected`) |

`render(el, params, api)` may return `{ update(params), refresh(), focus(), beforeRemove(), dispose() }`.
`beforeRemove()` may return a promise. ARK removes the tab only when it resolves to `true`.
Returning another value or rejecting keeps the controller and view. ARK coalesces concurrent close
requests and makes the view inert during the handoff. The controller must also stop changes from
its own asynchronous callbacks and retain any unsaved work before returning `true`. A project tab
is hidden while a project-change handoff is pending or refused. Opening it again waits for that
handoff. Closing the pane only hides it and does not call `beforeRemove`. This hook does not guard
process termination, crashes, or window shutdown; consumers must retain drafts independently.
`presents` lists the `PresentDirective` views it handles, so an agent's "show this" opens
it. `focus()` returns `{ surface, selection }`: while the panel is visible the agent is told
what the person is looking at.

Helpers on the same object: `ark.h` and `ark.icon` (DOM), `ark.markdown`, `ark.call` (a Host
method), `ark.ext` (an app handler), `ark.runAction(action, input)`, `ark.command(line)`,
`ark.compose(text)` (puts text in the composer, unsent, so an empty state can suggest a request),
`ark.openArtifact(id, viewer, params)`, `ark.openPanel(id, params)`, `ark.closePanel(id)`,
`ark.openView(id, params)`, `ark.showConversation()`, `ark.currentView()`, `ark.setPanelTitle`,
`ark.openInvocation(id)`, `ark.project()`, `ark.setFocus`, `ark.toast`, and
`ark.pickFolder({ title })`: the window's own folder picker (a path, `null` if dismissed,
`undefined` in a browser, which cannot see the runtime's disk; ask for a typed path then). `ark.isLocal()`: true when the runtime runs on the computer
showing the page (the window's own runtime, or a browser on this machine's loopback address),
false for a runtime elsewhere; `<html data-runtime="local|remote">` says the same for styles.
Offer actions that need the person's own computer (open a local app, a native picker, "on
this Mac") only when it is true.

In the window the Browser panel's page is drawn above the page (ADR 0044). An app's element that
can cover the pane (a dialog, a menu, a sheet) carries `data-ark-overlay`, and the Browser steps
aside while it is shown. `ark.browserView` is the window's carrier for the Browser panel
(`undefined` in a browser: `show`, `act`, `reach`, `listen`); apps do not need it.

A small real viewer, ARK Desktop's diagrams (`ui/diagram.js`, trimmed):

```js
ark.artifactViewer({
  id: "diagram", label: "Diagram", wide: true, presents: ["diagram"],
  match: (a) => a.kind === "diagram" || /\.(mmd|mermaid)$/i.test(a.name),
  render(el, artifact) {
    const stage = h("div.dk-diagram");
    el.append(stage);
    ark.call("artifact", { id: artifact.id }).then((r) => renderMermaid(stage, r.text || ""));
    return { focus: () => ({ surface: { kind_tag: "diagram", title: artifact.name, artifact: artifact.id } }) };
  },
});
```

ARK Desktop adds its agents view, the inspector, its model menu, the account and Cloud settings,
the This Mac | Cloud switch and the diagram viewer this way, one module each under `ui/`.

## Protocol

Both transports carry `call(method, params) -> Value` and one event stream. A custom
front-end uses the same.

| Methods | |
|---|---|
| Skills | `skills` (each: `name`, `description`, `scope` `project` or `store`, `chat`: the conversation may read it). Does not wait for a running turn |
| Plugins | `plugins` (each: `name`, `command`, `args`, `env_keys`, `running`, `tools`, `error`; null when the app has none), `plugin_add {text}` or `{spec}` (answers the plugins added), `plugin_remove {name}`, `plugin_restart {name}`. None waits for a running turn |
| Workbench | `frame_check {url}` (whether a frame may show the page, from its headers: `{framable, reason?}`; public addresses only), `term_open {cols, rows}` (the project's shell: `session`, `cwd`, `history`), `term_write {session, data}`, `term_resize`, `term_close`, `files {path?}` (entries with `kind`) |
| Files | `file_read {path}` (`kind`, `version` and `text`, `sheets` or `blocks`; or `why` it cannot be shown), `file_edit {path, edits, base?}` (the file as saved), `file_write {path, text, base?}` (text files), `file_version {path}`, `file_media {path}` (a PDF or an image: `media_type`, `version`, base64 `data`), `file_open {path}` (in its app), `file_restore {artifact, expect}` (puts a file back as a version kept before a call changed it, ADR 0034: `{state: "done", path, undo}`, `undo` puts back what it replaced; `{state: "changed"}` and nothing written when the file is not the version `expect` names, or is there when `expect` is null; `force: true` writes anyway; `check: true` answers `{restored, undo}` and writes nothing). All inside the project folder; none waits for a running turn |
| Uploads | `upload_parts {upload, parts}`, then `upload_project {upload, name}` (a new project, ADR 0030) or `upload_add {upload}` (into the open project's folder: `{added, as}`, names in use get a number, `as` maps each dropped name to its path, ADR 0035), or `upload_cancel {upload}`. None waits for a running turn |
| Session | `hello`, `summary`, `sessions {project?}`, `projects`, `new_session`, `open_session`, `rename_session`, `switch_project`, `open_project {id}` (back to its last chat), `add_project {path?, name?}` (a folder becomes a project, or opens the one it is), `rename_project {id, name}`, `project_folder {id, path}`, `workspace {path?}` (the project's folder; `/folder` in the terminal), `model`, `models`, `subscription_usage` (each subscription's limits as its CLI last reported them: `[{account, plan?, windows: [{minutes, used_percent, resets_at}], limited, reported_ms}]`) |
| Keys | `api_keys` (`can_save`, `saved`: providers with a saved key), `api_key_save {provider, key}` (checked with the provider, then kept in the system keychain), `api_key_forget {provider}`. Need an app with connections; a key in the environment still comes first |
| Turn | `send` and `chat_send` (`images: [project path]`, at most 8 PNG, JPEG, GIF or WebP files of at most 3.5 MB each and 20 MB in all, shown to the model with the message, ADR 0106; `ask: false` refuses the turn's state-changing actions instead of asking: a client nobody answers), `steer`, `cancel` (both take `session` for a chat in the background), `approve {id, decision}` (a live question's number, or a kept question's string id: a task's question after a restart, ADR 0037), `command`, `working` (the chats running a turn: `[{session, title, project, input}]`) |
| Views | `transcript {session?}`, `trace`, `call`, `context`, `usage`, `state` |
| Computer | `computer_stop` (take the screen back from the agent using it) |
| Store | `artifacts`, `artifact` (the project's, or one an orchestrated agent produced), `invocation`, `run_action` |
| Agents | `graph` (each agent has `doing`: what it does now in words, as `/agents` shows it), `agents`, `tools`, `profiles` (what `AgentSpec.profile_name` may name), `spawn_agent {spec}`, `suspend_agent`, `resume_agent`, `terminate_agent`, `message_agent {agent, text}` |
| Tasks | `submit_task {agent, task}` (`task.images`: project paths of the person's pictures, ADR 0121; `task.expect`: files the task must leave, and `task.budget`, cut to the unattended ceilings, ADR 0159, outside the chat-turn path; `message_agent` takes none; `hello.images` says a runtime takes them), `work_admit {task.images}` for a new chat, `task {task}` (record, `end`: why it ended in one word or `null`, timeline lines and `feed`: its events as `orch` messages), `task_call {task, call}` (one tool call's detail), `task_trace`, `cancel_task`, `retry_task`, `unschedule {schedule}`, `orch_events {after, limit}` |
| Boards | `board` (`boards`, every board's `items`, the `tasks` run for them, the live `agents`; null without an orchestrator), `board_add {title, board?, note?, owner?, state?, blocked?, before?}`, `board_change {item, change}` (a `WorkChange`; `board` moves it), `board_remove {item}`, `board_give {item, agent}` (answers the `task`), `board_rename {board, goal}`, `board_delete {board}` (with its items). Follow it with `orch` events of type `board`, `board_removed`, `work` and `work_removed`. The page shows a board in the `board` panel (`present {view: "board", locator}`) and lists them in the current project (ADR 0083) |
| Waiting for you | `attention` (what waits in any project: questions tasks keep, failures, results posted into a chat; `ark_interact::attention::Item`), with `done: true` also what was read and the ends of the person's own turns, each with `done` (ADR 0183), `attention_open {id}` (marks a failure or a result read and returns it with `text`), `attention_clear {id}` (not a question: it leaves when answered), `attention_restore {id}` (undoes a clear), `attention_seen {session}` (the window shows this chat to the person: what was posted there is seen; a window sends it on a post into the chat it shows while in view, and when it comes back into view); `attention_all` (this runtime's list and each linked runtime's, an item from a link with `runtime` and its place starting with the link's name, plus `notes` (a link that refused this computer or is too old) and `away` (links not answering, whose items show as last read)), `attention_answer {runtime, id, decision}` (a linked runtime's kept question, answered there), `attention_go {runtime, id}` (a window opens that runtime's page on the item); `attention_open`, `attention_clear` and `attention_restore` take `runtime` for a linked item (ADR 0043 step 4) |
| Plan usage | `plan_usage` (`{today, plans}`: each AI plan's windows with `runsOut` when one is used up before it resets, and the share of ARK's use by agent, model and day; `ark_orchestrate::plan_usage`), shown in Settings and, near a limit, in a line above the composer |
| Notifications to devices | `push_key` (the runtime's public key, for `PushManager.subscribe`), `push_add {subscription, name}` (the server adds who asked and the page's address), `push_remove {id \| endpoint}`, `push_devices` (names and times), `push_here {endpoint, visible}` (this device's page is in view: it is not notified of what it shows), `devices_signed_in` (devices signed in with a code), `device_sign_out {name}`. `POST /pair` makes a code for another device. ADR 0047 |
| Page | `focus`, `ext` (an app handler) |

| Events (`kind`) | |
|---|---|
| `turn_started`, `text`, `event`, `turn_finished` | A turn, with its chat's `session`. `event` carries the `HarnessEvent` and its described `Activity`. `turn_finished` carries `summary` only for the chat windows show |
| `working` | The chats running a turn changed (`working`, as the method answers) |
| `busy` | `{on}`: this computer starts or stops working, a chat turn or an agent's task runs (`Host::busy`). An app keeps the computer awake while `on` |
| `computer` | Who uses the screen changed (`user`: `{owner, who, session}` or null) |
| `term` | A terminal's output (`session`, `data`), or `exit: true`. Not replayed to a window that rejoins a turn; `term_open` returns the scrollback |
| `approval`, `approval_closed` | A pending approval (`request`, `line`, `title`; for a chat's question `session` and `chat`, its title; for an agent's question `project`, `{id, name}`), and its end (answered, or the turn ended) |
| `attention` | What waits for the person may have changed in some project (a question asked or answered, a task queued or finished, a post, a clear): read `attention` again. With `linked: true`, only a linked runtime's list changed: a runtime following this one ignores it |
| `post` | Work a chat set up posted its result there (`session`, `post`: `{from, title, text, ok, at, after}`, ADR 0025). Stored turns from `transcript` carry theirs in `posts` |
| `summary` | Session, model, project or context changed |
| `files_changed` | Files of a project changed without a tool call: a restore or files added (`project`, `paths`) |
| `ext` | An app handler's `emitter.emit` |
| `orch` | An orchestration event: `event` (an `OrchEvent`; `said` is what the agent said before this action, live and in `task`'s `feed` and `orch_events` alike), `line` and `tone` (its timeline line, from `ark_interact::orchestration::event_line`), `activity` (for an agent's runtime event, what the conversation would show; none for steps and context reports) |
| `orch_text` | Text an agent is writing: `project`, `task`, `agent`, `text`, `from` (how much of the same words came before, in UTF-16 units). Live only: not numbered, not replayed after a reconnect, not sent to native clients; the graph has the words so far (a task's `writing`) and the result |

App scripts following these with `ark.on("ark:…")` see every chat's turn events, the ones in
the background too: compare `msg.session` with `ark.summary().session.id` to keep to the open chat.

The agent and task methods need an app with an orchestrator and do not wait for the
conversation: they answer while a turn runs. The ones that change something build an
`ark_interact::orchestration::Control`, the same one the terminal's `/agent` and `/task`
build, and only shape the answer. `spawn_agent` takes an `AgentSpec` as JSON and
`submit_task` a `TaskSpec`; both are what the orchestrator stores, so the same definitions
work wherever the runtime runs. Tests: `tests/orchestration.rs`.

Every event carries `seq`, one higher than the last. `hello` returns `seq` (everything up to
it is in its answer), `approvals` (live questions and those tasks kept across a restart), `working`, `computer`, and `live`, the open chat's running turn's events so far, so a window that opens or
reconnects mid-turn rebuilds the turn and then follows it; the page drops events it has
already shown and reloads on a gap. In a browser the stream reconnects with backoff (1 s
doubling to 30 s) and stops after ten failures with a Retry button.

Locally, the HTTP server requires the per-run token on every request except static files
and `GET /health`, and rejects a `Host` header that is not the loopback address, so another
local process or a web page cannot drive the agent. With saved access tokens
(`Access::Tokens`) it accepts any `Host` and checks the token instead: a runtime other machines
connect to ([`REMOTE.md`](REMOTE.md), ADR 0016). A token is read from `Authorization: Bearer`,
`X-Ark-Token` or `?token=` (the page's `EventSource`).

## Developing the page

- `ARK_UI_WEB=<dir>` serves ARK's page files from disk instead of the embedded copy;
  `ARK_UI_ASSETS=<dir>` does the same for the app's. Reload the browser to see a change.
- `ARK_PROVIDER=mock ARK_MOCK_SCRIPT=<file>` gives a scripted model (see `CLI.md`).
- `cargo test -p ark-ui` runs the protocol tests (`tests/host.rs`) and the neutrality test.
- The page tests drive the real page in WebKit, the engine behind the macOS window, and with
  `ARK_UI_BROWSER=chromium` in Chromium, the engine behind WebView2 on Windows. They need Node
  and a browser, so they run only when asked:

  ```text
  cd crates/ark-ui/tests/web && npm ci && npx playwright-core install webkit
  ARK_UI_PAGE_TESTS=1 cargo test -p ark-ui --test page
  ```

## Tokens

The window sends the model what the shell sends. `tests/host.rs` runs 500 turns through a CLI
`Interaction` and 500 through the `Host` and compares every request: the system prompt and
messages byte for byte (invocation ids aside), and the tool list, which differs only by
`present` (a window can show things; a terminal cannot). Output from a run of that test:

| path | requests | turn 50 answer request | turn 500 answer request |
|---|---:|---:|---:|
| CLI (Interaction) | 1000 | 1231 | 1234 |
| GUI (Host) | 1000 | 1231 | 1234 |

## Limits

- The page is plain ES modules with no build step and no CDN. xterm.js 5.3 (MIT) ships in
  `web/vendor/xterm/` for the terminal. App scripts may ship their own libraries (ARK Desktop
  ships Mermaid in its `ui/vendor/`).
- In the window, while the person types in the Browser's page, ARK's keys (⌘K, ⌘N, Esc) go to
  the page; a click in ARK gives them back. In a browser the Browser is a frame, and a page on
  this machine that refuses frames shows blank. The editor is a plain text area (no
  highlighting).
- A spreadsheet tab shows values, not cell styles (colours, fonts, merged cells); a document
  shows headings, lists, tables, bold and italic, not fonts or images (an image is a marker).
  Both survive edits. No undo beyond the browser's own while typing.
- A `present` directive for a view nothing shows (no panel or viewer lists it) is a toast in
  the window; the model is still told it was presented.
- Windows on one `Host` show one chat, the same one: two browser tabs on one server, or a
  window and a browser on a remote runtime, move together. Other chats can be working in the
  background.
- "Always allow this" grants last until removed in Settings › Permissions (or `/grants`).
- There is no macOS WebDriver for the native window; its page is tested in WebKit instead,
  and an app's bundle can be checked through its browser transport.

## The calm page

ADR 0103, ADR 0110, ADR 0112. One sidebar: Search and + (a new agent, from the app's `ark.newAgent`) at the top, agent tiles centered, the profile and the app's views at the foot; its edge drags to resize or hide it. There is no Work page: an agent makes and runs work when asked.

| Part | Behavior |
|---|---|
| Composer | Images dropped, pasted or chosen wait as small pictures above the text, each with a remove button, and go with the message (ADR 0106). Attach and dictation on the left, Send alone on the right. The model chip shows while no model is chosen. There is no mode control and no Shift+Tab: the person asks in words and the chat calls `mode.set` (ADR 0104). A chat nobody chose a mode for (revision 0) is Auto, and Auto asks only what asks at every call (ADR 0107) |
| Title bar | The chat's face opens the details in the side pane: face, name, description, model row (the app's picker, with the provider's mark when `modelPicker.mark` exists), Title (rename in place) and Folder (Change folder…, Rename, Copy path, the app's project actions). The title with a chevron opens Recent chats: New chat, the agent's last 8 chats, All chats. An app view supplies it with `identity()` on its controller |
| `/history [words]` | This agent's chats in the search overlay, filtered as you type; Enter opens one, switching folder when needed. ARK's list spans every folder. The terminal shows the same list as a report (ADR 0110) |
| Folders | Palette: Open folder…, Upload a folder…, Show {name} again (a folder hidden before ADR 0110). An empty ARK chat's Folder row: Choose folder… |
| Agent exchanges | When an agent's turn reached other agents, its chat shows one quiet line under that turn ("2 messages with CMO", "Messaged CSO and CMO"), in the muted colour with the pets at 16 px. It is one button: it opens what they said over the chat surface (no modal), read only, with Back and Esc returning to the same scroll. Apps pass `exchanges` to `ark.chatView` (ADR 0119) |
| Long message | A message to an agent over 8 lines shows its first 8 and a round arrow that opens and closes it |
| Drawing | A turn that goes on is added to where it is (`TurnView.goOn`); one read again takes the place of the old one and keeps every node that says the same (`replace`). `tests/web/steady.mjs` watches a page for what is drawn again, goes away, moves or loses focus |
| Empty chat | Nothing, then a typing mark for one second, then one line from `greeting.js`, with the first word of `ark.profile()` when there is one. Not sent to the model, not stored. A chat already greeted in this window shows its line at once |

A consumer can mark its agent chat view with `agentConversation: true`. The shared
`ark.openAgentChat(name, conversation)` opens that view with `{name}` through the scoped
view API. Without a registered agent conversation view it opens the supplied conversation.
Navigation refuses a different runtime or project.

Secondary click and Shift+F10 open the relevant card, project, chat, task, message or
file actions. Menus skip disabled items with arrow keys and support Home, End and Escape.
Text fields, links and text selections retain their native menus.

Product control sizes follow the brand `--ark-control-*` tokens through the shared
`--control-*` aliases. Chat and file close buttons are 24px square with zero padding.
Standard desktop buttons are 32px. Coarse-pointer targets are at least 44px.

Consumer views can call `ark.contextMenu(event, anchor, actions)` with action records containing
`label`, `run` and optional `disabled`. It returns a close function when opened. The shared
menu preserves native text editing and owns keyboard navigation, placement and dismissal.

Studio places the shared conversation at the right; its content, history and composer are
the same chat surface.
