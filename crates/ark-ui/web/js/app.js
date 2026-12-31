// Boot and glue. Connects to the host, installs `window.ark` for app scripts, then wires the
// conversation, composer, sidebar and side pane to the host's event stream.

import { contextMenu, controlActions, bindContextMenu } from "./context-menu.js";
import { connect, reportInput } from "./transport.js";
import { watchHolds } from "./hold.js";
import { h, icon, clear, $, hydrateIcons, tokens, ago, agentFace, duration } from "./dom.js";
import { markdown } from "./md.js";
import { Thread, approvalCard } from "./conversation.js";
import { projectPath } from "./reader.js";
import { Composer } from "./composer.js";
import { createChatSurface } from "./chat-surface.js";
import { chatView, PLACED, writerAt } from "./chat-view.js";
import { firstScreen } from "./first.js";
import { acceptDrops, uploadFolder } from "./drop.js";
import { besideViews, besideDrag, lastShown } from "./beside.js";
import { setChip, withContext } from "./context-chips.js";
import { diffLines, diffView, onNotes } from "./diff.js";
import { Sidebar, ARK, agentKey, hiddenProjects, sidebarGrip } from "./sidebar.js";
import { openRecent } from "./recent.js";
import { Topbar } from "./topbar.js";
import { SETTINGS, settingsView, registerAppearance, registerUpdates } from "./settings.js";
import { Pane, invocationView, artifactView } from "./pane.js";
import { registry, installApi, dispatchExt, presenterFor, onExt, waitForExtension, loadedExtensions, viewForCommand } from "./ext.js";
import { registerBuiltins, BUILTINS } from "./workbench.js";
import { fileView, fileRecovery, kindOf, KIND_ICON, setFileKinds } from "./file.js";
import { registerGrants } from "./grants.js";
import { registerInstructions } from "./instructions.js";
import { registerVault } from "./vault.js";
import { registerPlugins } from "./plugins.js";
import { registerMarketplace } from "./marketplace.js";
import { registerSkills } from "./skills.js";
import { registerBoard, boardWaiting } from "./board.js";
import { registerCalendar } from "./calendar.js";
import { registerPlan } from "./plan.js";
import { registerDocuments } from "./documents.js";
import { Kept, keptItems } from "./kept.js";
import { previewFrame } from "./preview.js";
import { registerNotes } from "./notes.js";
import { Side } from "./side.js";
import { nameIn, openItemChat, registerNow } from "./now.js";
import { openWork } from "./destination.js";
import "./agent-change.js";
import { registerSections, SECTION } from "./sections.js";
import { SectionStore } from "./section-store.js";
import { show, shownFields } from "./section-values.js";
import { plain } from "./text.js";
import { glyph, keyOf, PLUGIN, registerPluginViews } from "./plugin-view.js";
import { PlanStore, PERSON } from "./plan-store.js";
import { quickAdd } from "./quick-add.js";
import { dayFrom, dueWords } from "./due.js";
import { emptyState, echo } from "./empty.js";
import { Waiting, whereOf } from "./waiting.js";
import { registerDevices, keepInStep, openItems, deviceName } from "./devices.js";
import { os, label, relabel } from "./keys.js";
import { Places } from "./places.js";
import { Identity, DETAILS } from "./identity.js";
import { registerComputers } from "./computers.js";
import { reviewComputerMessage } from "./computer-recovery.js";
import { openLinksOutside, openPlaces, setOpener } from "./links.js";
import { hereUrl, loopbackPort } from "./ports.js";

const transport = connect();
if (transport.updates) {
  reportInput(transport.updates);
  watchHolds();
}
const openInBrowser = (url) => transport.openLink
  ? transport.openLink(url).catch(() => window.open(url, "_blank", "noopener"))
  : window.open(url, "_blank", "noopener");
/// Whether a port of the computer `summary`'s chat runs on can open on this one (ADR 0164).
const carriesPorts = (summary) => !!(transport.local && summary?.place?.ports);
function openAddress(url, { summary = activeSummary(), offered = false } = {}) {
  if (!carriesPorts(summary) || !loopbackPort(url)) return openInBrowser(url);
  // A browser lets a page open a tab only at the click, before the port is ready.
  const tab = transport.openLink ? null : window.open("", "_blank");
  hereUrl(url, { location: summary.location, call: (method, params) => transport.call(method, params), offered, toast }).then((here) => {
    if (!tab) return openInBrowser(here);
    tab.opener = null;
    tab.location = here;
  }, (e) => {
    tab?.close();
    toast(e.message);
  });
}
setOpener((url) => openAddress(url));
openLinksOutside(document);
openPlaces(document, (view, section, link) => (view === "settings" ? api.openSettings(section) : view === "section" ? openSection(section) : view === "plugins" && section ? openPlugin(section, writerAt(link) || ((text) => api.compose(text, { append: true }))) : showView(view === "plugins" ? "marketplace" : view)));
const pageParams = new URL(location.href).searchParams;
const detachedSession = pageParams.get("detached") || "";
const detachedWindow = !!detachedSession;
document.documentElement.dataset.runtime = transport.local ? "local" : "remote";
const appEl = $("#app");
const state = { summary: null, ui: {}, runtime: null, sessionId: null, running: false, approvals: new Map(), working: [], online: true, connectionEpoch: 0, extChanged: false, restyle: false, view: null, chatView: null, past: null, agent: null };
const secondaryChats = new Map();
let activeSession = null;
const resourceOnline = new Map();
const resourceNames = new Map();
const resourceUpdate = new Map();
const focusWrites = new Map();
const locationKey = (location) => `${location?.runtime || ""}:${location?.project || ""}:${location?.session || ""}`;
let readyResolve;
let isReady = false;
const firstReady = new Promise((resolve) => (readyResolve = resolve));
const validLocation = (location) => !!(location?.runtime && location?.project && location?.session);
// Main-column views (`ark.view`), built on first show and kept while hidden.
const views = new Map();

// ---- the api views and app scripts use ------------------------------------------------------

const api = {
  h, icon, markdown, duration,
  fileSnapshots: () => !!state.fileSnapshots,
  // Whether this page's own runtime takes `task.images` in `submit_task` and `work_admit` (its
  // hello says so). A runtime without the flag drops them without saying so. A chat asks
  // `ark.at(location).taskImages()`, which is also false for a computer whose ARK is too old
  // (its `resource_connection` says `update`).
  taskImages: () => !!state.taskImages,
  // Whether this page's own runtime resolves an agent chat's files in the agent's folder (its
  // hello says so). A chat asks `ark.at(location).agentChatFiles()`, which is also false for a
  // computer whose ARK is too old.
  agentChatFiles: () => !!state.agentChatFiles,
  // Whether an agent there may be set to "ARK chooses".
  modelAuto: () => !!state.modelAuto,
  // The `/` list of an agent's chat (`ark_interact::agent_commands`).
  agentCommands: () => state.agentCommands || [],
  // Open a server ARK started on another computer here (ADR 0164); null where it cannot.
  portOpener: (location) => {
    const summary = [activeSummary(), state.summary, ...[...secondaryChats.values()].map((c) => c.summary)]
      .find((s) => s?.location?.runtime === location?.runtime && carriesPorts(s));
    return summary ? (url) => openAddress(url, { summary, offered: true }) : null;
  },
  on: onExt,
  call: (method, params = {}) => resourceMethod(method, params)
    ? scopedApi(currentLocation()).call(method, params)
    : transport.call(method, params),
  // What only the chat's computer can answer is not asked while it is away: the refusal it
  // would send is given here. `transcript` is asked: the copy here answers it.
  windowCall: (method, params = {}) => {
    const place = state.summary?.place;
    return (method === "context" || method === "dictation_status") && placeAway(state.summary)
      && (params.place ?? place.name) === place.name
      ? Promise.reject(new Error("That computer is not answering"))
      : transport.call(method, params);
  },
  ext: (name, params = {}) => transport.call("ext", { name, params }),
  runAction: (action, input = {}, approved = false) => scopedApi(currentLocation()).runAction(action, input, approved),
  setFocus: (focus) => scopedApi(currentLocation()).setFocus(focus),
  resourceRef: (kind, id = "", location = currentLocation()) => ({ location: { ...location }, kind, id: String(id || "") }),
  resource: (ref, kind, input = {}) => resourceOnline.get(locationKey(ref?.location)) === false
    ? Promise.reject(new Error("That computer is not answering"))
    : transport.call("resource", { ref, operation: { kind, input } }),
  at: (location) => scopedApi(location),
  chatView: (el, options) => chatView(el, window.ark || api, options),
  // The chat the person is in, `{ id, runtime, project }`, or null; `ark:chat` says it changed.
  currentChat: () => currentChat(),
  setChip,
  previewFrame,
  diff: { lines: diffLines, view: diffView, onNotes },
  // The questions waiting for an answer, as `ark:approval` brought them (also those asked
  // before the app's code ran).
  approvals: () => [...state.approvals.values()],
  // The system's folder picker in the window: a path, or null when dismissed. Undefined
  // where there is none (a browser), so the caller asks for a typed path instead.
  pickFolder: ({ title } = {}) => transport.pickFolder(title),
  askFolder: (anchor, title) => askFolder(anchor, title),
  // The folders the person removed from the sidebar: their agents are not offered anywhere.
  hiddenFolders: () => [...hiddenProjects().keys()],
  // Whether there is a folder picker (the window's own runtime).
  canPickFolder: transport.kind === "desktop",
  // The window's own view for the Browser panel (`show(rect, url)`, `act(action)`,
  // `listen(fn)`); undefined in a browser, where the panel is a frame.
  browserView: transport.browserView,
  // Signed native-app updates. Undefined in a browser; `status()` is null in development and
  // when the packaged consumer did not opt in.
  updates: transport.updates,
  pageUpdates: transport.pageUpdates,
  // True when the runtime runs on the computer showing this page (the window's own runtime,
  // or a browser on this machine). False for a runtime elsewhere: its files, programs and
  // sign-ins are on that machine, so actions that need this one should not be offered.
  isLocal: () => transport.local,
  // In the window, on a runtime elsewhere it opened: back to this computer's runtime.
  // Undefined anywhere else (the window's own page, a browser).
  openLocal: transport.openLocal,
  summary: () => activeSummary(),
  // App modules load beside this module, while the first `hello` is still in flight. Wait for
  // its resource location before making a project-scoped call. A failed hello can recover; this
  // promise therefore stays pending instead of caching the startup failure.
  ready: async () => {
    if (!isReady) await firstReady;
    return state.summary;
  },
  // This computer as a sentence names it ("this Mac"), once the places are read.
  hereName: () => places?.here,
  pendingPlace: () => places?.pending || null,
  dictationRoute: () => ({ place: places?.pending || state.summary?.place?.name || "", session: state.sessionId || "", runtime: places?.pending ? undefined : state.summary?.location?.runtime }),
  pendingModel: () => composer?.pendingModel || "",
  placeChanged: (place) => composer?.placeChanged(place),
  // Resolves once the page shows chat `id`, rebuilt (a chat the host just opened): 5 s at most,
  // or sooner when `stop()` says so.
  shown: async (id, stop) => {
    // A chat on a computer that is not answering never finishes booting: it is shown as it is.
    const booting = () => feed.booting && !AWAY.has(activeSummary()?.place?.state);
    for (let i = 0; i < 200 && !stop?.() && (state.sessionId !== id || booting()); i++) await new Promise((r) => setTimeout(r, 25));
  },
  project: () => activeSummary()?.project,
  send: (text) => submit(text),
  // Put text in the composer, unsent, with the conversation in view.
  compose: async (text, { append = false, images = [] } = {}) => {
    if (!assistant()) return composeToAgent(text, images);
    leaveStart();
    const draft = append ? composer.input.value : "";
    if (!await showConversation()) return;
    composer.set(draft ? `${draft}\n\n${text}` : text);
    if (images.length) composer.addImages(images);
  },
  /// The same where the person is: in a view with the conversation under it they stay there.
  ask: async (text) => { if (!pane?.ask(text)) await api.compose(text, { append: true }); },
  submit: (text, options) => submit(text, options),
  steer,
  cancel: () => transport.call("cancel").catch(() => {}),
  command: (line) => (line.endsWith(" ") ? composer.set(line) : runCommand(line)),
  newChatView: el => renderNewChatView(el, currentLocation()),
  /// New chat: in `project`, a new ARK chat there; without one, a new chat with the agent the
  /// window shows (ARK at start).
  newSession: (project) => project ? newChatIn(project) : newChatWithCurrent(),
  // A code to sign in another device (Settings › Devices, ADR 0047).
  pairCode: () => transport.pairCode(),
  openSession: (id, by) => {
    opens++;
    leaveStart();
    return underway(() => openChat(id, by));
  },
  /// An agent's chat in the app's `agentConversation` view. `options` is `{ project,
  /// conversation }` (another folder: the window goes there first), or, as before, a session
  /// that opens as a plain chat when no app draws agents' chats.
  openAgentChat(name, options) {
    return underway(() => openAgentView(this, name, options));
  },
  /// `/history [words]`: this agent's chats in the search overlay.
  history: (words = "") => openHistory(currentEntry(), words),
  openView: (id, params) => showView(id, params),
  contextMenu,
  present: directive => present(directive),
  // A view closing itself, and Now's action: with nothing to go back to, the first screen.
  showConversation: () => goBack(),
  currentView: () => state.view,
  switchProject: (name) => detachedWindow ? switchWindowProject(name) : change("switch_project", { name }),
  openProject: (id) => detachedWindow ? openWindowProject(id) : change("open_project", { id }),
  // `{ path }` makes a folder a project (or opens the one it is); `{ name }` an empty one.
  addProject: (params) => change("add_project", params),
  openSettings: (section) => showView(SETTINGS, section ? { section } : undefined),
  loadEarlier,
  openInvocation: (id) => {
    const location = currentLocation();
    const ark = scopedApi(location);
    const key = resourceKey("inv", location, id);
    pane.openTab(key, `inv:${String(id).replace(/^inv:/, "").slice(0, 6)}`, "file", (el) => invocationView(el, ark, id), undefined, { api: ark });
  },
  // A stored copy of a project file opens as the file, as it is now (one view per kind), unless
  // an app's viewer is asked for or matches it.
  openArtifact: (id, viewerId, params) => {
    const location = currentLocation();
    const ark = scopedApi(location);
    if (viewerId) return openArtifactTab(id, viewerId, params, location);
    ark.call("artifact", { id, length: 1 }).then((r) => {
      const a = r.artifact;
      const lens = registry.viewers.some((v) => { try { return v.match(a); } catch { return false; } });
      if (a.path && !lens) ark.openFile(a.path, params);
      else openArtifactTab(id, undefined, params, location);
    }).catch(() => openArtifactTab(id, undefined, params, location));
  },
  openSide: (id, title, make, params) => scopedApi(currentLocation()).openSide(id, title, make, params),
  // A file of the project in a tab of its own: a spreadsheet, a document or text.
  openFile: (path, params) => {
    path = projectPath(path);
    const location = currentLocation();
    const ark = scopedApi(location);
    openFileTab(path, params, location, ark);
  },
  // A file of the project drawn into `el` (the chat's reader), as its tab would draw it.
  mountFile: (el, path, params) => fileView(el, projectPath(path), scopedApi(currentLocation()), params),
  openPanel(id, params) {
    const p = registry.panels.get(id);
    if (!p) return toast(`No panel named ${id}`);
    const current = currentLocation();
    const project = params?.project || state.summary?.project;
    if (!panelShown(p, project)) return toast(`${p.title} is not available for this project`);
    // An agent's chat on screen: a project panel opens where that agent runs, not where the
    // window's chat underneath runs.
    const row = shownAgent();
    const place = params && Object.hasOwn(params, "place") ? params.place
      : row ? row.place || ""
      : state.summary?.place?.name || "";
    const location = p.projectScoped ? { ...current, session: "" } : current;
    if (p.projectScoped) params = { ...(params || {}), project, place, ...(row ? { agent: row.name } : {}) };
    const ark = p.follows ? api : scopedApi(location);
    const title = p.projectScoped ? `${p.title} · ${project?.name || "Project"}` : p.title;
    pane.openTab(panelKey(p, location, id), title, p.icon || "box", (el, prm) => p.render(el, prm, ark) || {}, params, {
      wide: !!p.wide, fill: !!p.fill, expandable: !!p.expandable, api: ark, projectScoped: !!p.projectScoped, closesWithProject: !!p.closesWithProject, project: project?.id,
    });
  },
  panelOpen: (id) => {
    const p = registry.panels.get(id);
    const location = p?.projectScoped ? { ...currentLocation(), session: "" } : currentLocation();
    return !!pane?.isOpen && pane.active === panelKey(p, location, id);
  },
  setPanelTitle: (id, title) => {
    const p = registry.panels.get(id);
    const location = p?.projectScoped ? { ...currentLocation(), session: "" } : currentLocation();
    retitle(panelKey(p, location, id), title);
  },
  closePanel: (id) => {
    const p = registry.panels.get(id);
    const location = p?.projectScoped ? { ...currentLocation(), session: "" } : currentLocation();
    return pane.remove(panelKey(p, location, id));
  },
  toast,
  popover,
  empty: emptyState,
  contextMenu,
  refreshSidebar: () => sidebar.refresh(state.sessionId),
  refreshNavigation: () => { topbar?.render(); sidebar?.paintProfile(); },
  refreshModel: () => { composer.setModel(state.summary?.model); showTitle(); },
  setExecutionMode: async (mode) => {
    try {
      const summary = await transport.call("execution_mode", {
        mode,
        revision: state.summary?.execution_mode_revision || 0,
      });
      applySummary(summary);
      dispatchExt("ark:summary", { kind: "summary", summary });
      return summary;
    } catch (error) {
      toast(error.message || String(error));
      const summary = await transport.call("summary");
      applySummary(summary);
      throw error;
    }
  },
  // Ask the window to reflect a view's focus again (after its selection changed).
  reportFocus: () => reportFocus(),
  refreshViewTitle: () => showTitle(),
  _changed: (restyle = false) => {
    state.extChanged = true;
    state.restyle ||= restyle;
    queueMicrotask(() => {
      if (!state.extChanged) return;
      state.extChanged = false;
      sidebar?.renderExtensions();
      if (state.restyle) {
        state.restyle = false;
        sidebar?.restyle();
      }
      topbar?.render();
      composer?.setModel(state.summary?.model);
    });
  },
};

const RESOURCE_METHODS = {
  project_models: ["project", "models"],
  term_open: ["terminal", "terminal_open"], term_read: ["terminal", "terminal_read"],
  term_write: ["terminal", "terminal_write"], term_resize: ["terminal", "terminal_resize"], term_close: ["terminal", "terminal_close"],
  procs: ["process", "processes"], proc_output: ["process", "process_output"], proc_stop: ["process", "process_stop"],
  files: ["file", "files"], file_read: ["file", "file_read"], file_write: ["file", "file_write"], file_edit: ["file", "file_edit"],
  file_media: ["file", "file_media"], file_version: ["file", "file_version"], file_restore: ["file", "file_restore"],
  file_snapshot_open: ["file", "file_snapshot_open"], file_snapshot_status: ["file", "file_snapshot_status"],
  file_snapshot_cancel: ["file", "file_snapshot_cancel"], file_snapshot_chunk: ["file", "file_snapshot_chunk"],
  file_snapshot_close: ["file", "file_snapshot_close"], file_probe: ["file", "file_probe"],
  upload_parts: ["file", "upload_parts"], upload_add: ["file", "upload_add"], upload_cancel: ["file", "upload_cancel"], file_open: ["file", "file_open"],
  workspace: ["project", "workspace"], state: ["project", "state"], call: ["project", "call_detail"],
  graph: ["project", "graph"], task_trace: ["project", "task_trace"], task: ["project", "task"], task_call: ["project", "task_call"], orch_events: ["project", "orch_events"],
  agents: ["project", "agents"], create_agent: ["project", "create_agent"], spawn_agent: ["project", "spawn_agent"], submit_task: ["project", "submit_task"],
  agent_conversation_start: ["project", "agent_conversation_start"], agent_conversations: ["project", "agent_conversations"],
  agent_command: ["project", "agent_command"],
  work_admit: ["project", "work_admit"], work_receipt: ["project", "work_receipt"], work_execute: ["project", "work_execute"],
  work_answer: ["project", "work_answer"], work_cancel: ["project", "work_cancel"],
  work_get: ["project", "work_get"],
  work_list: ["project", "work_list"], work_archive: ["project", "work_archive"], work_resolve: ["project", "work_resolve"],
  cancel_task: ["project", "cancel_task"], retry_task: ["project", "retry_task"],
  schedules: ["project", "schedules"], schedule: ["project", "schedule"], unschedule: ["project", "unschedule"],
  documents: ["project", "documents"],
  schedule_pause: ["project", "schedule_pause"], schedule_resume: ["project", "schedule_resume"], schedule_run: ["project", "schedule_run"],
  board: ["project", "board"], board_add: ["project", "board_add"], board_change: ["project", "board_change"],
  board_remove: ["project", "board_remove"], board_give: ["project", "board_give"],
  board_rename: ["project", "board_rename"], board_delete: ["project", "board_delete"],
  suspend_agent: ["project", "suspend_agent"], resume_agent: ["project", "resume_agent"], terminate_agent: ["project", "terminate_agent"], message_agent: ["project", "message_agent"],
  profiles: ["project", "profiles"], grants: ["project", "grants"], grant_remove: ["project", "grant_remove"],
  skill_packages: ["project", "skill_packages"], skill_package_install: ["project", "skill_package_install"], skill_package_remove: ["project", "skill_package_remove"],
  skills: ["project", "skills"], tools: ["project", "tools"], usage: ["project", "usage"],
  artifacts: ["artifact", "artifacts"], artifact: ["artifact", "artifact"], invocation: ["invocation", "invocation"],
  picture: ["picture", "picture"], computer_picture: ["picture", "computer_picture"],
};

/// Which calls are resource operations of the chat's location. `agents {all}` reads every
/// folder's agents from the runtime, like `projects`.
function resourceMethod(method, params) {
  return method === "agents" && params?.all ? null : RESOURCE_METHODS[method];
}

/// Opens of an agent's chat, counted: only the latest one shows. Each open (a tile, a row, New
/// chat, an app's call) takes a number and stops after any wait if a later one took another.
let opens = 0;
// The states of a far computer that is not answering, as a held chat's summary names them.
const AWAY = new Set(["down", "refused", "too_old", "gone"]);

/// Pictures waiting in a chat's composer while another chat is shown, by chat.
const imageStash = new Map();

/// Whether the chat `summary` names runs on a computer that does not answer now.
function placeAway(summary) {
  return !!summary?.place && summary.place.state !== "ok";
}

function activeSummary() {
  return secondaryChats.get(activeSession)?.summary || state.summary;
}

function currentLocation() {
  const location = activeSummary()?.location;
  if (!location?.runtime || !location?.project || !location?.session) throw new Error("This chat has no resource location");
  return location;
}

function resourceKey(prefix, location, id) {
  return `${prefix}:${location.runtime}:${location.project}:${location.session}:${id}`;
}

/// The sidebar row of the agent whose chat is on screen: the one the window's chat is, else this
/// computer's. None with ARK's own chat.
function shownAgent() {
  const agent = registry.views.get(state.view)?.agentConversation ? state.agent : null;
  if (!agent) return null;
  const rows = (sidebar?.agents || []).filter(a => a.name === agent.name && a.project === agent.project);
  const session = activeSummary()?.location?.session;
  return rows.find(a => a.session && a.session === session) || rows.find(a => !a.place) || null;
}

/// A panel's tab. A project panel of an agent of this computer is that agent's own: another
/// agent of the project opens its own.
function panelKey(panel, location, id) {
  // One that shows who is on screen is one tab of the window, not one of each chat.
  if (panel?.follows) return `panel:${id}`;
  const row = panel?.projectScoped ? shownAgent() : null;
  return resourceKey("panel", location, row ? `${id}:${row.name}` : id);
}

function openFileTab(path, params, location, ark) {
  pane.openTab(resourceKey('file', location, path), path.split('/').pop(), KIND_ICON[kindOf(path)],
    (el, p) => fileView(el, path, ark, p), params, { wide: true, fill: true, api: ark,
      onShow: () => fileRecovery(location, path, 'remember'),
      onClose: () => fileRecovery(location, path, 'clear'),
    });
}

function renderNewChatView(el, location) {
  return registry.newChat?.render?.(el, { location: { ...location }, api: scopedApi(location) }) || null;
}

function scopedApi(location) {
  // Consumer capabilities may be installed or replaced after boot (the Desktop Browser view is
  // one). A resource tab snapshots its location, not the API object's early boot values.
  const scoped = Object.create(window.ark || api);
  scoped.location = { ...location };
  const resourceLocation = location.session ? { ...location } : { ...activeSummary()?.location };
  const authorizedLocation = () => {
    if (resourceLocation.runtime !== location.runtime || resourceLocation.project !== location.project || !resourceLocation.session) {
      throw new Error("Return to the original project to use this panel");
    }
    return resourceLocation;
  };
  scoped.chatView = (el, options) => chatView(el, scoped, options);
  scoped.newChatView = el => renderNewChatView(el, location);
  scoped.openView = (id, params) => {
    const current = currentLocation();
    if (registry.views.get(id)?.resourceScoped && (current.runtime !== location.runtime || current.project !== location.project)) {
      toast("Open the original project to continue.");
      return false;
    }
    showView(id, params);
    return true;
  };
  scoped.remoteResource = location.runtime !== state.runtime;
  scoped.taskImages = () => !!state.taskImages && !scoped.outdated();
  scoped.agentChatFiles = () => !!state.agentChatFiles && !scoped.outdated();
  scoped.modelAuto = () => !!state.modelAuto && !scoped.outdated();
  scoped.destinationBrowser = scoped.remoteResource || transport.kind === "browser";
  scoped.online = () => resourceOnline.get(locationKey(location)) !== false;
  // The name of the chat's computer, "" for this one.
  scoped.computer = () => resourceNames.get(locationKey(location)) || "";
  // The computer's name while its ARK is too old to open files here, else "".
  scoped.outdated = () => resourceUpdate.get(locationKey(location)) || "";
  if (scoped.destinationBrowser) scoped.browserView = undefined;
  scoped.call = (method, params = {}) => {
    const spec = resourceMethod(method, params);
    if (!spec) return (window.ark || api).call(method, params);
    const [kind, operation] = spec;
    const id = kind === "terminal" ? (params.session || "")
      : kind === "process" ? (params.id || "")
      : kind === "artifact" || kind === "invocation" ? (params.id || "")
      : kind === "picture" ? (params.invocation || params.app || "")
      : kind === "file" && method !== "files" && !method.startsWith("upload_") && method !== "file_restore" ? (params.path || "") : "";
    return api.resource(api.resourceRef(kind, id, authorizedLocation()), operation, params);
  };
  if (api.on) scoped.on = (name, fn) => api.on(name, (message) => {
    if (["ark:term", "ark:proc", "ark:orch"].includes(name) && !message?.ref) return;
    if (message?.ref && JSON.stringify(message.ref.location) !== JSON.stringify(resourceLocation)) return;
    if (message?.location && JSON.stringify(message.location) !== JSON.stringify(resourceLocation)) return;
    fn(message);
  });
  scoped.present = directive => present(directive, scoped);
  scoped.ext = (name, params = {}) => api.resource(api.resourceRef("extension", name, authorizedLocation()), "extension", { name, params });
  scoped.runAction = (action, input = {}, approved = false) => api.resource(api.resourceRef("project", "", authorizedLocation()), "run_action", { action, input, approved });
  // A project panel has no chat of its own: its focus goes to the chat the window shows, when
  // that chat is in the panel's project.
  scoped.setFocus = (focus) => {
    const chat = activeSummary()?.location;
    const at = location.session ? location : chat?.project === location.project && chat?.runtime === location.runtime ? chat : null;
    if (!at?.session) return Promise.resolve();
    const target = { ...at };
    const snapshot = structuredClone(focus);
    const key = JSON.stringify([target.runtime, target.project, target.session]);
    const prior = focusWrites.get(key) || Promise.resolve();
    const next = prior.then(() => api.resource(api.resourceRef("project", "", target), "focus", { focus: snapshot }))
      .catch(error => { console.error("Could not update focus:", error); });
    focusWrites.set(key, next);
    void next.then(() => { if (focusWrites.get(key) === next) focusWrites.delete(key); });
    return next;
  };
  scoped.openFile = (path, params) => {
    path = projectPath(path);
    openFileTab(path, params, location, scoped);
  };
  scoped.mountFile = (el, path, params) => fileView(el, projectPath(path), scoped, params);
  // One tab per `id` and place; `make(el, api, params)` may return `{ update(params) }`.
  scoped.openSide = (id, title, make, params) => {
    pane.openTab(resourceKey("side", location, id), title, "doc", (el, p) => make(el, scoped, p), params, { wide: true, api: scoped });
  };
  scoped.openInvocation = (id) => {
    const key = resourceKey("inv", location, id);
    pane.openTab(key, `inv:${String(id).replace(/^inv:/, "").slice(0, 6)}`, "file", (el) => invocationView(el, scoped, id), undefined, { api: scoped });
  };
  scoped.openArtifact = (id, viewerId, params) => {
    if (viewerId) return openArtifactTab(id, viewerId, params, location);
    scoped.call("artifact", { id, length: 1 }).then((r) => {
      const artifact = r.artifact;
      const lens = registry.viewers.some((v) => { try { return v.match(artifact); } catch { return false; } });
      if (artifact.path && !lens) scoped.openFile(artifact.path, params);
      else openArtifactTab(id, undefined, params, location);
    }).catch(() => openArtifactTab(id, undefined, params, location));
  };
  scoped.openPanel = (id, params) => {
    const panel = registry.panels.get(id);
    if (!panel) return toast(`No panel named ${id}`);
    if (panel.follows) return api.openPanel(id, params);
    if (panel.projectScoped) {
      const current = currentLocation();
      if (current.runtime !== location.runtime || current.project !== location.project) return toast("Return to the original project to open this panel");
      return api.openPanel(id, params);
    }
    pane.openTab(resourceKey("panel", location, id), panel.title, panel.icon || "box", (el, prm) => panel.render(el, prm, scoped) || {}, params, {
      wide: !!panel.wide, fill: !!panel.fill, expandable: !!panel.expandable, api: scoped, closesWithProject: !!panel.closesWithProject, project: location.project,
    });
  };
  const panelLocation = id => registry.panels.get(id)?.projectScoped ? { ...location, session: "" } : location;
  scoped.setPanelTitle = (id, title) => retitle(panelKey(registry.panels.get(id), panelLocation(id), id), title);
  scoped.closePanel = (id) => pane.remove(panelKey(registry.panels.get(id), panelLocation(id), id));
  return scoped;
}

// Terminal, Browser and Files first, so an app's panel with the same id replaces one.
registerBuiltins(installApi(api));

let thread, composer, sidebar, topbar, identity, pane, waiting, places;
let primarySurface;
// The chat the window shows: the window's own, or a detached window's.
let chatLayout = null;
const chatLeaf = (session) => ({ kind: "chat", session });

function draftKey(session, runtime = state.runtime) {
  return `ark-draft:${runtime || "runtime"}:${session}`;
}

function saveDraft(session = state.sessionId, value = composer?.input?.value, runtime = state.runtime) {
  if (!session || value == null) return;
  try { localStorage.setItem(draftKey(session, runtime), value); } catch (error) { console.error(error); }
}

function savedDraft(session, runtime = state.runtime) {
  try { return localStorage.getItem(draftKey(session, runtime)) || ""; } catch { return ""; }
}

function captureDraft(location) {
  const runtime = state.runtime;
  return (text, images = []) => {
    const key = locationKey(location);
    const target = locationKey(state.summary?.location) === key ? composer
      : [...secondaryChats.values()].find(chat => locationKey(chat.summary.location) === key)?.composer;
    if (images.length && target) target.addImages(images);
    else if (images.length) {
      // No window shows this chat: the files are named in its draft instead.
      text = [text, `Added to the project: ${images.map(i => i.path).join(", ")}`].filter(Boolean).join("\n");
      for (const image of images) URL.revokeObjectURL(image.url);
    }
    if (!text) return;
    if (target) {
      target.addLine(text, { focus: false });
      saveDraft(location.session, target.input.value, runtime);
    } else {
      const draft = savedDraft(location.session, runtime).replace(/\s+$/, "");
      saveDraft(location.session, `${draft}\n${text}`, runtime);
    }
  };
}

async function openChat(id, by) {
  if (!assistant() && !detachedWindow) return openStored(id, by);
  if (!id) return focusChat(state.sessionId);
  if (chatLayout?.session === id) {
    if (!await showConversation(false)) return;
    return (id === state.sessionId ? composer : secondaryChats.get(id)?.composer)?.focus();
  }
  if (detachedWindow) {
    const before = activeSession;
    if (!await loadSecondary(id)) return;
    chatLayout = chatLeaf(id);
    if (before && before !== id) removeSecondary(before);
    renderWorkspace();
    focusChat(id);
    return;
  }
  saveDraft();
  if (!await showConversation(false)) return;
  await change("open_session", { id });
}

/// A chat by its id in an app with only its agents: an agent's opens as the agent's. One that
/// belongs to none was made before every chat had an agent: it is read, never written. `by`: the
/// agent whose work was reported there, `{ agent, project }`: its own chat opens instead.
async function openStored(id, by) {
  if (!id) return goBack();
  const gen = opens;
  const held = sidebar.agents?.find((row) => row.session === id);
  if (held) return api.openAgentChat(held.name, { project: held.project, session: id });
  let whose;
  try { whose = await transport.call("session_agent", { session: id }); } catch (error) { toast(error.message); return false; }
  if (gen !== opens) return false;
  whose ||= by && { ...by, default: true };
  if (whose) return api.openAgentChat(whose.agent, { project: whose.project, ...(whose.default ? {} : { conversation: id }) });
  const landed = await goTo(id, () => gen !== opens);
  if (landed === "refused" || gen !== opens || state.sessionId !== id) return false;
  state.past = id;
  await showConversation(false);
  showTitle();
  return true;
}

function buildSecondarySurface(session) {
  return createChatSurface({ session });
}

class SecondaryChat {
  constructor(read, elements) {
    this.elements = elements;
    this.summary = read.summary;
    this.session = read.summary.session.id;
    this.running = false;
    const base = scopedApi(read.summary.location);
    const chat = this;
    this.api = Object.create(base);
    this.api.summary = () => chat.summary;
    this.api.dictationRoute = () => ({ place: chat.summary?.place?.name || "", session: chat.session, runtime: chat.summary?.location?.runtime });
    this.api.submit = (text, options) => chat.submit(text, options);
    this.api.send = this.api.submit;
    this.api.steer = async (text) => {
      try {
        await transport.call("chat_steer", { session: chat.session, text });
        chat.composer.steering(text);
      } catch {
        chat.composer.enqueue(text);
      }
    };
    this.api.cancel = () => transport.call("chat_cancel", { session: chat.session }).catch(() => {});
    this.api.loadEarlier = async (before) => {
      const read = await transport.call("chat_read", { session: chat.session, model: chat.summary.model, before, limit: 30 });
      chat.thread.renderStored(read.transcript || [], { prepend: true, hasMore: (read.transcript || []).length === 30 });
    };
    this.api.chooseModel = async (spec) => {
      const summary = await transport.call("chat_model", { session: chat.session, spec, model: chat.summary.model });
      chat.applySummary(summary);
      return summary;
    };
    this.api.setExecutionMode = async (mode) => {
      const summary = await transport.call("chat_execution_mode", {
        session: chat.session,
        mode,
        revision: chat.summary.execution_mode_revision || 0,
        model: chat.summary.model,
      });
      chat.applySummary(summary);
      return summary;
    };
    this.thread = new Thread(elements.threadEl, elements.scroller, this.api);
    this.composer = new Composer(this.api, { ...elements, captureDraft });
    this.composer.commands = state.commands || [];
    this.composer.placeholder = `Ask ${read.summary.name} anything`;
    this.applySummary(read.summary);
    if (read.transcript?.length) this.thread.renderStored(read.transcript, { hasMore: read.transcript.length === 30 });
    else this.thread.greet(this.session);
    // A chat opens at its newest message.
    this.thread.scroll(true);
    if (read.running) {
      this.thread.begin(read.running);
      this.setRunning(true);
      for (const message of read.live || []) this.handle(message);
    }
    for (const approval of read.approvals || []) this.handle({ kind: "approval", ...approval });
    elements.surface.addEventListener("pointerdown", () => this.focus(false), true);
    this.composer.input.value = savedDraft(this.session);
    this.composer.restoreImages(imageStash.get(this.session));
    imageStash.delete(this.session);
    this.composer.changed();
    this.composer.input.addEventListener("input", () => saveDraft(this.session, this.composer.input.value));
  }

  applySummary(summary) {
    this.summary = summary;
    this.composer.setModel(summary.model);
    this.composer.setExecutionMode(summary.execution_mode || "auto", summary.execution_mode_revision || 0);
    if (detachedWindow && activeSession === this.session) {
      state.summary = summary;
      state.sessionId = this.session;
      state.title = summary.session.title || (summary.session.turns ? "Untitled chat" : "");
      showTitle();
      document.title = summary.session.title ? `${summary.session.title} · ${summary.name}` : summary.name;
    }
  }

  setRunning(running) {
    this.running = running;
    this.composer.setRunning(running);
  }

  async submit(text, { images = [], named = false } = {}) {
    text = String(text || "").trim();
    if (!text) return;
    // The agent began meanwhile: the message waits for it, pictures with it.
    if (this.running) return this.composer.enqueue(text, images);
    this.thread.begin(text, { images }).local = true;
    this.setRunning(true);
    try {
      await transport.call("chat_send", {
        session: this.session,
        text,
        images: images.map(i => i.path),
        model: this.summary.model,
        execution_mode: this.composer.executionMode || "auto",
        execution_mode_revision: this.composer.executionModeRevision || 0,
      });
    } catch (error) {
      this.thread.finish({ ok: false, error: error.message });
      this.setRunning(false);
      // A text made of the file names was never typed: it is not put back.
      this.composer.set(named ? "" : text);
      this.composer.addImages(images.map(({ path, name }) => ({ path, name })));
      toast(error.message);
    }
  }

  handle(message) {
    if (message.session && message.session !== this.session) return false;
    switch (message.kind) {
      case "turn_started":
        if (!this.thread.live) this.thread.begin(message.input);
        this.asked = message.input;
        this.setRunning(true);
        break;
      case "turn_cleanup": toast(message.message); break;
      case "text": this.thread.event(message); break;
      case "event":
        this.thread.event(message);
        if (message.event?.type === "steered") this.composer.delivered(message.event.text);
        else if (message.event?.type === "present" && activeSession === this.session) present(message.event.directive, this.api);
        break;
      case "approval":
        state.approvals.set(message.id, { ...message, session: this.session });
        sidebar.setAttention([...state.approvals.values()]);
        this.thread.approval(message, (id, decision) => transport.call("chat_approve", { session: this.session, id, decision }).catch((error) => toast(error.message)));
        break;
      case "approval_closed":
        state.approvals.delete(message.id);
        sidebar.setAttention([...state.approvals.values()]);
        this.thread.approvalClosed(message.id);
        break;
      case "post": this.thread.post(message.post); break;
      case "turn_finished": {
        this.thread.finish(message);
        this.setRunning(false);
        if (message.summary) this.applySummary(message.summary);
        this.composer.clearSteering();
        if (message.model_away) chooseAnother(this.composer, this.asked);
        const next = this.composer.takeNext(message.undelivered || []);
        if (next) setTimeout(() => this.submit(next.text, { images: next.images, named: next.named }), 120);
        break;
      }
      default: return false;
    }
    return true;
  }

  focus() {
    focusChat(this.session);
  }

  dispose() {
    this.thread.dispose();
    this.composer.dispose();
    imageStash.set(this.session, this.composer.stashImages());
    saveDraft(this.session, this.composer.input.value);
    this.elements.release();
    this.elements.surface.remove();
  }
}

async function focusChat(session = state.sessionId, focusComposer = true) {
  if (!await showConversation(false)) return;
  activeSession = session;
  if (detachedWindow && secondaryChats.has(session)) {
    const summary = secondaryChats.get(session).summary;
    state.summary = summary;
    state.sessionId = session;
    state.title = summary.session.title || (summary.session.turns ? "Untitled chat" : "");
    showTitle();
    document.title = summary.session.title ? `${summary.session.title} · ${summary.name}` : summary.name;
  }
  for (const surface of document.querySelectorAll(".chat-surface")) surface.dataset.active = String(surface.dataset.session === session);
  if (focusComposer) (secondaryChats.get(session)?.composer || (session === state.sessionId ? composer : null))?.focus();
  pane?.syncConversation();
}

async function loadSecondary(id, suppliedRead) {
  if (!id) return null;
  if (secondaryChats.has(id)) return secondaryChats.get(id);
  try {
    const read = suppliedRead || await transport.call("chat_read", { session: id, model: state.summary?.model, limit: 30 });
    const current = state.summary?.location;
    const other = read.summary?.location;
    if (!current || !other || current.project !== other.project || current.runtime !== other.runtime) {
      toast("That chat is in another folder or on another computer");
      return null;
    }
    const chat = new SecondaryChat(read, buildSecondarySurface(id));
    secondaryChats.set(id, chat);
    return chat;
  } catch (error) {
    toast(error.message || String(error));
    return null;
  }
}

async function showWindowSession(id) {
  const request = ++viewRequest;
  if (!await leaveCurrentView() || request !== viewRequest) return null;
  const read = await transport.call("chat_read", { session: id, model: activeSummary()?.model, limit: 30 });
  if (request !== viewRequest) return null;
  pane?.restoreConversation();
  for (const chat of secondaryChats.values()) chat.dispose();
  secondaryChats.clear();
  state.summary = read.summary;
  state.sessionId = read.summary.session.id;
  state.title = read.summary.session.title || (read.summary.session.turns ? "Untitled chat" : "");
  const chat = new SecondaryChat(read, buildSecondarySurface(id));
  secondaryChats.set(id, chat);
  chatLayout = chatLeaf(id);
  renderWorkspace();
  await focusChat(id, false);
  pane.reset(read.summary.project?.id);
  sidebar.refresh(id);
  showTitle();
  return read.summary;
}

async function newWindowSession(project = activeSummary()?.project?.id) {
  try {
    const summary = await transport.call("window_new_session", { project });
    return await showWindowSession(summary.session.id);
  } catch (error) {
    toast(error.message || String(error));
    return null;
  }
}

async function openWindowProject(project) {
  if (project !== state.summary?.project?.id && !await leaveCurrentView()) return false;
  try {
    const sessions = await transport.call("sessions", { project });
    if (sessions?.length) return await showWindowSession(sessions[0].id);
    return await newWindowSession(project);
  } catch (error) {
    toast(error.message || String(error));
    return false;
  }
}

async function switchWindowProject(name) {
  try {
    const projects = await transport.call("projects");
    const project = projects.find((entry) => entry.name === name || entry.id === name);
    if (!project) throw new Error(`No project named ${name}`);
    return await openWindowProject(project.id);
  } catch (error) {
    toast(error.message || String(error));
    return false;
  }
}

function removeSecondary(id) {
  const chat = secondaryChats.get(id);
  if (!chat) return;
  pane?.restoreConversation();
  chat.dispose();
  secondaryChats.delete(id);
}

function renderWorkspace() {
  const workspace = $("#chat-workspace");
  if (!workspace || !chatLayout) return;
  chatLayout = pruneLayout(chatLayout) || chatLeaf(state.sessionId);
  clear(workspace).append(renderLayoutNode(chatLayout));
  thread?.restore();
  for (const chat of secondaryChats.values()) chat.thread?.restore();
  pane?.syncConversation();
}

/// The window shows one live chat surface; a missing one falls back to the window's chat.
function pruneLayout(node) {
  return node?.kind === "chat" && (node.session === state.sessionId || secondaryChats.has(node.session)) ? node : null;
}

function renderLayoutNode(node) {
  const surface = secondaryChats.get(node.session)?.elements.surface
    || (node.session === state.sessionId ? primarySurface : null);
  const leaf = h("div.chat-layout-leaf", { "data-session": node.session });
  if (surface) leaf.append(surface);
  return leaf;
}

function applyPrimaryChange(after) {
  pane?.restoreConversation();
  chatLayout = chatLeaf(after);
  activeSession = after;
  renderWorkspace();
}

const expectedExtensions = [...document.querySelectorAll("script[data-ark-extension]")]
  .map((script) => ({ id: script.dataset.arkExtension, src: script.getAttribute("src") }));
const extensionErrors = [];
let rejectExtension;
const extensionFailed = expectedExtensions.length
  ? new Promise((_, reject) => { rejectExtension = reject; })
  : null;
addEventListener("error", (event) => {
  const source = event.filename || event.target?.src;
  if (source && expectedExtensions.some((entry) => source.includes(entry.src))) {
    const failure = { source, message: event.message || "The module did not load" };
    extensionErrors.push(failure);
    rejectExtension?.(new Error(failure.message));
  }
}, true);

async function extensionsReady() {
  if (!expectedExtensions.length) return;
  const loaded = () => new Set(loadedExtensions().map((entry) => entry.id));
  const pending = expectedExtensions.filter(({ id }) => !loaded().has(id));
  if (!pending.length) return;
  let timeout;
  try {
    await Promise.race([
      Promise.all(pending.map(({ id }) => waitForExtension(id))),
      extensionFailed,
      new Promise((_, reject) => {
        timeout = setTimeout(() => reject(new Error("The app extension did not finish loading")), 5000);
      }),
    ]);
  } catch (error) {
    const ready = loaded();
    const missing = expectedExtensions.filter(({ id }) => !ready.has(id));
    console.error("ARK extension startup failed", { missing, loaded: [...ready], errors: extensionErrors, cause: error });
    document.body.replaceChildren(h("main.startup-failure", { role: "alert" },
      h("div.startup-failure-card",
        h("h1", "ARK could not finish opening"),
        h("p", "A Desktop component did not load. Quit and open ARK again."),
        h("details", h("summary", "Details"), h("pre", JSON.stringify({ missing, errors: extensionErrors }, null, 2))))));
    throw error;
  } finally {
    clearTimeout(timeout);
  }
}

function retitle(key, title) {
  const t = pane.tabs.get(key);
  if (t) {
    t.title = title;
    pane.renderTabs();
  }
}

// ---- small UI services ----------------------------------------------------------------------

let toastTimer;
/// A short message. With `action` (`{ label, run }`), a button that undoes or follows up; the
/// message then stays long enough to reach it. No message takes the one shown away.
function toast(msg, { action } = {}) {
  const t = $("#toast");
  delete t.dataset.persist;
  t.textContent = msg;
  const hide = () => {
    t.dataset.show = "false";
    delete t.dataset.persist;
    t.querySelector("button")?.remove();
  };
  if (action) {
    t.append(" ", h("button.link", { type: "button", onclick: () => { hide(); action.run(); } }, action.label));
    t.dataset.persist = "";
  }
  clearTimeout(toastTimer);
  if (!msg) return hide();
  t.dataset.show = "true";
  toastTimer = setTimeout(hide, action ? 6000 : 3200);
}

function popover(anchor, children, { above = false, end = false, onClose } = {}) {
  document.querySelector(".popover")?.close?.();
  const el = h("div.popover", { role: "menu" }, children);
  document.body.append(el);
  const r = anchor.getBoundingClientRect();
  el.style.minWidth = `${Math.max(240, r.width)}px`;
  const w = el.offsetWidth;
  if (end) {
    el.style.right = `${Math.max(12, window.innerWidth - r.right)}px`;
    el.style.transformOrigin = "top right";
  } else el.style.left = `${Math.min(r.left, window.innerWidth - w - 12)}px`;
  el.style.maxHeight = `${Math.max(0, window.innerHeight - 24)}px`;
  el.style.overflowY = "auto";
  const height = el.offsetHeight;
  // Above is the default for a composer control. Menus fill in after they open, so an anchor
  // in the top half has no room there for one that grows.
  if (above && r.top < Math.max(height + 18, 360) && window.innerHeight - r.bottom > r.top) above = false;
  // One that fits only above goes there, and does not cover its anchor.
  if (!above && r.bottom + height + 18 > window.innerHeight && r.top >= height + 18) above = true;
  if (above) {
    el.style.bottom = `${Math.max(12, Math.min(window.innerHeight - r.top + 6, window.innerHeight - height - 12))}px`;
    // One that grows after it opened scrolls, and keeps its top in the window.
    el.style.maxHeight = `${Math.max(0, window.innerHeight - parseFloat(el.style.bottom) - 12)}px`;
    el.classList.add("above");
    el.style.transformOrigin = end ? "bottom right" : "bottom left";
  } else el.style.top = `${Math.max(12, Math.min(r.bottom + 6, window.innerHeight - height - 12))}px`;
  requestAnimationFrame(() => el.classList.add("open"));
  const ofItsRows = (e) => el.dataset.holdsMenus === "" && !!e.target.closest?.(".context-menu");
  const onDown = (e) => { if (!el.contains(e.target) && !anchor.contains(e.target) && !ofItsRows(e)) close(); };
  const onKey = (e) => { if (e.key === "Escape" && !ofItsRows(e)) { e.stopPropagation(); close(); } };
  function close() {
    document.removeEventListener("mousedown", onDown, true);
    document.removeEventListener("keydown", onKey, true);
    el.classList.remove("open");
    if (el.contains(document.activeElement) && anchor.isConnected) anchor.focus();
    onClose?.();
    setTimeout(() => el.remove(), 120);
  }
  el.close = close;
  setTimeout(() => {
    document.addEventListener("mousedown", onDown, true);
    document.addEventListener("keydown", onKey, true);
  });
  return el;
}

// ---- actions --------------------------------------------------------------------------------

/// The model a computer was lending is gone (the words say so): the message waits in the
/// composer while the person picks another one, as with no model chosen.
function chooseAnother(target, text) {
  if (text) target.set(text);
  target.modelMenu();
}

let asked = "";

async function submit(text, { images = [], named = false, context = null } = {}) {
  text = String(text || "").trim();
  if (!text && !context) return;
  // A slash word that is not a command in this chat is ordinary message text. In particular,
  // selecting another computer must never make a hidden command mutate the local empty chat.
  if (sharedCommand(text)) return context?.kept();
  if (text.startsWith("/") && (viewForCommand(text, api.project()) || composer.commandAvailable(text))) return runCommand(text);
  if (state.running) return composer.enqueue(text, images, named, context);
  // No model chosen yet: the text waits in the composer while the person picks one.
  if (composer.missing) {
    context?.kept();
    composer.set(named ? "" : text);
    composer.addImages(images);
    return composer.modelMenu();
  }
  // The first message of a chat placed on another computer starts it there.
  const message = withContext(text, context);
  // What takes the message takes its context with it: the words it puts back hold both.
  if (await places.beforeSend(message, images, named)) return context?.sent();
  for (const hook of registry.submitHooks) {
    try {
      if (await hook(message)) { context?.sent(); return composer.addImages(images); }
    } catch (e) {
      context?.kept();
      composer.addImages(images);
      return toast(e.message || String(e));
    }
  }
  thread.begin(message, { images }).local = true;
  setRunning(true);
  try {
    await transport.call("send", {
      text: message,
      images: images.map(i => i.path),
      execution_mode: composer.executionMode || "auto",
      execution_mode_revision: composer.executionModeRevision || 0,
    });
    context?.sent();
  } catch (e) {
    context?.kept();
    toast(e.message);
    thread.finish({ ok: false, error: e.message });
    setRunning(false);
    composer.set(named ? "" : text);
    composer.addImages(images.map(({ path, name }) => ({ path, name })));
  }
}

async function steer(text) {
  try {
    await transport.call("steer", { text });
    // It waits above the composer until the runtime delivers it at a step boundary; then it
    // joins the thread where the agent actually read it.
    composer.steering(text);
  } catch {
    composer.enqueue(text);
  }
}

async function runCommand(line) {
  if (sharedCommand(line)) return;
  const view = viewForCommand(line, api.project());
  if (view) return showView(view.id);
  if (state.running) return composer.enqueue(line);
  let reply;
  try {
    reply = await transport.call("command", { line });
  } catch (e) {
    return toast(e.message);
  }
  const effect = reply.effect;
  if (effect?.type === "clear_view") thread.clear();
  else if (effect?.type === "exit") transport.call("quit").catch(() => toast("Close the window to leave. Your work is saved."));
  else if (effect?.type === "submit") {
    // The host started the turn; show it like any other.
    thread.begin(effect.text).local = true;
    setRunning(true);
  }
  thread.report(line, reply);
}

// ---- agents: who the window shows and opening their chats (ADR 0110) -----------------------

/// Resolves once the window shows `project`, a folder of this computer, opening it when it does
/// not: from another of its folders, or back from a chat on another computer.
async function arriveAt(project) {
  const now = currentLocation();
  const home = state.runtime;
  if (now.project === project && now.runtime === home) return;
  let off, timer;
  const observed = new Promise((resolve, reject) => {
    const inspect = () => {
      const at = currentLocation();
      if (at.runtime !== home && at.runtime !== now.runtime) reject(new Error("The computer changed. Try again."));
      else if (at.runtime === home && at.project === project) resolve();
    };
    off = onExt("ark:summary", inspect);
    timer = setTimeout(() => reject(new Error("The project did not open. Try again.")), 4000);
    inspect();
  });
  try {
    await Promise.all([observed, api.openProject(project).then(ok => { if (!ok) throw new Error("Could not open the project"); })]);
  } finally { off?.(); clearTimeout(timer); }
}

/// New chat in a folder: with ARK, or, in an app with only its agents, a new agent there.
function newChatIn(project) {
  return assistant() ? arkNewChat(project) : newAgent(undefined, { runtime: state.runtime, project: project || currentLocation().project });
}

/// A new chat with ARK: in `project`, else in the folder shown now.
async function arkNewChat(project) {
  opens++; // a chat asked for after another wins over it
  await api.ready();
  if (registry.newChat && project && project !== currentLocation().project) {
    try { await arriveAt(project); } catch (error) { toast(error.message); return false; }
  }
  const location = { ...currentLocation() };
  const createChat = () => {
    const current = currentLocation();
    if (current.runtime !== location.runtime || current.project !== location.project) throw new Error("The project changed. Open New chat again.");
    return createGeneralSession(project);
  };
  return registry.newChat ? registry.newChat.open({ project: project || location.project, location, createChat }) : createChat();
}

/// `on`: the api it was asked through, whose place an agent named without a project is in.
async function openAgentView(on, name, options) {
  const { project, conversation, session, fallback } = options && typeof options === "object" ? options : { fallback: options };
  const view = [...registry.views.values()].find(view => view.agentConversation);
  if (!view) return fallback ? on.openSession(fallback) : false;
  const params = { name, ...(project ? { project } : {}), ...(conversation ? { conversation } : {}) };
  // The latest open wins: an earlier one that finishes later does not take the window back.
  const gen = ++opens;
  if (session) {
    // An agent on another computer: its chat there puts the window at its project. The view
    // opens once the window is on that chat (its summary comes over the event stream), even
    // while the call still waits on a computer that is not answering.
    if (detachedWindow) await openChat(session);
    else if (await goTo(session, () => gen !== opens) === "refused") return false;
    if (gen !== opens) return false;
    if (state.sessionId !== session) { toast("That chat did not open. Try again."); return false; }
    await showView(view.id, params);
    return true;
  }
  if (project) {
    try { await arriveAt(project); } catch (error) { if (gen === opens) toast(error.message); return false; }
    if (gen !== opens) return false;
    await showView(view.id, params);
    return true;
  }
  const current = currentLocation();
  if (on.location && (on.location.runtime !== current.runtime || on.location.project !== current.project)) {
    toast("Open the original project to continue.");
    return false;
  }
  return on.openView(view.id, params);
}

/// The window's chat moves to `session` while what is on screen stays: what the person types
/// meanwhile is theirs. "refused" when it could not (the reason was said).
async function goTo(session, stop) {
  let refused = false;
  saveDraft();
  void change("open_session", { id: session }).then((done) => { refused = !done; });
  await api.shown(session, () => refused || stop());
  if (refused) return "refused";
  if (!stop()) reportFocus();
}

/// The sidebar's +: the app makes an agent in the folder in view and opens its chat.
async function newAgent(anchor = $("#new-agent"), location = sidebar.scopeLocation() || currentLocation()) {
  if (appEl.dataset.compact === "true") appEl.dataset.drawer = "closed";
  try {
    // A project picked in the sidebar is where the agent goes.
    await registry.newAgent.open({ location: { ...location }, anchor });
  } catch (error) {
    toast(error.message || String(error));
  }
}

const arkName = () => state.summary?.name || "ARK";

/// Whether the sidebar lists the built-in assistant (an app may show only its agents).
const assistant = () => registry.newAgent?.assistant !== false;

/// With no built-in assistant: no agent yet is the first screen (or one New agent button for an
/// app that cannot take a first message); at start, the agent shown last opens instead of the
/// assistant's chat.
/// Settings, a search result or any view opened from the start state replaces it.
let startLeft = false;
let hadAgents = false;
let noneNow = false;
let first = null;
const firstShows = () => appEl.dataset.noAgents === "true" && !state.view && first;

/// Nothing is on screen: no view, no old chat being read, no first screen. The chat the window
/// stands on belongs to no agent, so an app with only its agents never draws it.
const readsPast = () => !state.view && !!state.past && state.past === state.sessionId;
const nothingShown = () => !assistant() && !detachedWindow && !state.view && !readsPast() && appEl.dataset.noAgents !== "true";
function drawNothing() {
  appEl.dataset.nothing = String(nothingShown());
  appEl.dataset.past = String(readsPast());
}
/// `failed`: what should show could not be read or opened, and only the person can ask again.
function nothingCame(failed) {
  let el = $("#nothing-shown");
  if (!el) $(".main").append(el = h("div.nothing-shown", { id: "nothing-shown" }));
  if (failed && el.firstChild) return;
  clear(el);
  if (failed && nothingShown()) el.append(emptyState({ line: "Your chat did not open.", status: true, action: { label: "Try again", run: () => { nothingCame(false); void sidebar.refresh({ reorder: true }); } } }));
}

/// The chat to go back to when nothing else was asked for: the agents' chat under a view, the
/// agent shown last, else the latest one. With no agent, the first screen.
async function goBack() {
  if (assistant()) return showConversation(true, true);
  if (state.chatView && state.chatView !== state.view && registry.views.has(state.chatView)) return showView(state.chatView);
  state.past = null;
  const leaving = state.agent && state.view === state.chatView ? agentKey(state.agent.project, state.agent.name) : null;
  await showConversation(false, true);
  return openLast(leaving);
}

/// `leaving`: the agent whose chat closed: the list may still name it.
async function openLast(leaving = null) {
  const agents = sidebar?.agents ? sidebar.arrange(sidebar.entries()) : [];
  const last = lastShown(state.runtime);
  const entry = agents.find((e) => e.key !== leaving && last && e.key === agentKey(last.project, last.name)) || agents.find((e) => e.key !== leaving);
  if (!entry || !nothingShown()) return false;
  const wanted = last && entry.key === agentKey(last.project, last.name) ? last.conversation : undefined;
  const opened = await underway(() => openEntry(entry, wanted)).catch((error) => { console.error(error); return false; });
  // It was deleted while its chat was on its way.
  if (opened && state.view === state.chatView && !sidebar.entries().some((e) => e.key === entry.key)) return goBack();
  return opened;
}

/// Opens under way: until one lands, what is on screen stays and nothing else opens by itself.
let going = 0;
async function underway(go) {
  going++;
  nothingCame(false);
  try { return await go(); } finally {
    going--;
    if (!going && nothingShown()) nothingCame(true);
  }
}

/// Words another screen writes for the person go to the box of the agent in view, or of the one
/// they were with; with no agent yet, the first screen's.
async function composeToAgent(text, images) {
  if (!registry.views.get(state.view)?.agentConversation) await goBack();
  if (firstShows()) return first.write(text, images);
  const ctl = views.get(state.view)?.ctl;
  const origin = ctl?.captureUploadOrigin?.();
  if (!origin) return void toast("Choose an agent first.");
  origin.appendDraft(text, images);
  ctl.focusInput?.();
}

function leaveStart() {
  if (appEl.dataset.noAgents !== "true") return;
  startLeft = true;
  appEl.dataset.noAgents = "false";
  drawNothing();
}
async function agentsSettled(entries) {
  if (assistant()) return;
  const none = entries.length === 0;
  // The last agent gone (or none yet): the start state comes back.
  if (!none) startLeft = false;
  if (none && hadAgents) startLeft = false;
  hadAgents = !none;
  noneNow = none;
  // No chat opens by itself over a message on its way (its agent is listed before it is taken)
  // or over words and pictures not sent yet.
  const held = !!first?.holds();
  if (held && firstShows()) return;
  const shownBefore = appEl.dataset.noAgents === "true";
  appEl.dataset.noAgents = String(none && !startLeft);
  drawNothing();
  nothingCame(false);
  // A chat with an agent or group that is gone gives way to the start; Settings stays.
  const shown = state.view && registry.views.get(state.view);
  if (none && !startLeft && (shown?.agentConversation || shown?.groupConversation)) await showConversation(false);
  if (none) {
    let start = $("#no-agents");
    if (!start) {
      const take = registry.newAgent.start;
      if (take) first = firstScreen(api, { location: () => ({ ...(sidebar.scopeLocation() || currentLocation()) }), start: take });
      start = h("div.no-agents", { id: "no-agents" }, first?.el || emptyState({ pose: "friendly", line: "Ready when you are.", action: { label: "New agent", run: (e) => void newAgent(e.currentTarget) } }));
      $(".main").append(start);
    }
    if (!shownBefore && !startLeft) first?.focus();
    return;
  }
  if (!held && !going) await openLast();
}

function arkFace(size) {
  return state.ui.logo
    ? h("img.identity-logo", { src: state.ui.logo, alt: "", width: size, height: size })
    : h("span.identity-logo.fallback", { style: { width: `${size}px`, height: `${size}px` } }, icon("chat"));
}

/// The agent in view, or the last one shown; ARK at start.
function currentEntry() {
  const key = state.agent ? agentKey(state.agent.project, state.agent.name) : ARK;
  return sidebar?.find(key) || (state.agent
    ? { key, name: state.agent.name, label: state.agent.name, project: state.agent.project }
    : { key: ARK, ark: true, name: arkName(), label: arkName() });
}

function setAgent(agent) {
  state.agent = agent;
  sidebar?.markAgent(agent ? agentKey(agent.project, agent.name) : ARK);
}

const hasAgentView = () => [...registry.views.values()].some(view => view.agentConversation);
/// The host of the agents' chats side by side, once one was opened.
const besideHost = () => views.get([...registry.views.values()].find(view => view.agentConversation)?.id)?.ctl;
let besideMove = Promise.resolve(), besideWanted = null, besideMoves = 0;
const besideDeps = {
  locate: () => ({ ...currentLocation() }),
  scoped: (location) => scopedApi(location),
  runtime: () => state.runtime,
  rows: () => sidebar?.agents?.filter((row) => !hiddenProjects().has(row.project)) ?? null,
  /// A saved location as it is now: its chat may be gone, or its whole folder.
  async located(location) {
    if (location?.runtime !== state.runtime) return location;
    const chats = await transport.call("sessions", { project: location.project }).catch(() => []);
    if (!chats?.length) return null;
    return chats.some(chat => chat.id === location.session) ? location : { ...location, session: chats[0].id };
  },
  open: (row) => openEntry(row),
  /// One move at a time, to the column focused last: a second focus must not read where the
  /// window was before the first one landed.
  arrive(column) {
    besideWanted = column;
    besideMoves++;
    besideMove = besideMove.then(async () => {
      try {
        if (besideWanted !== column) return;
        const { location } = column, at = currentLocation();
        if (at.runtime === location.runtime && at.project === location.project) return;
        if (location.runtime === state.runtime) await arriveAt(location.project);
        else await goTo(location.session, () => besideWanted !== column);
      } catch (error) { toast(error.message); }
      finally { besideMoves--; }
    });
  },
  arriving: () => besideMoves > 0,
  focused(agent) {
    setAgent(agent);
    pane?.restoreConversation();
    showTitle();
    reportFocus();
  },
  popover: (...args) => popover(...args),
  toast: (text) => toast(text),
};
/// The app's view of a group's chat (`groupConversation: true`), if it draws them.
const groupView = () => [...registry.views.values()].find(view => view.groupConversation)?.id || null;

/// ARK's chats that have a turn or are running their first, newest first, without hidden folders.
async function arkChats() {
  const hidden = hiddenProjects();
  const asking = new Set([...state.approvals.values()].filter(item => !item.request?.agent).map(item => item.session));
  const running = (chat) => chat.working || state.working.some(w => w.session === chat.id);
  return waitingFirst((await transport.call("sessions", { general: true }) || [])
    .filter(chat => (chat.turns > 0 || running(chat)) && !hidden.has(chat.project))
    .map(chat => ({ id: chat.id, title: chat.title || "Untitled chat", updated_at: chat.updated_at, project: chat.project, folder: chat.project_name, model: chat.model,
      mark: asking.has(chat.id) ? "asking" : running(chat) ? "working" : null })));
}

/// Chats that wait for the person first, then those working, each kept newest first.
const RANK = { asking: 0, working: 1 };
const waitingFirst = (chats) => [...chats].sort((a, b) => (RANK[a.mark] ?? 2) - (RANK[b.mark] ?? 2));

/// An agent's chats: a tile opens the first, the Chats menu lists them in this order. The window
/// call answers for every agent, whichever chat is shown: an agent on another computer is asked there.
async function agentChats(entry) {
  const rows = await transport.call("agent_chats", { agent: entry.name, project: entry.project });
  return waitingFirst((Array.isArray(rows) ? rows : []).map(row => ({ id: row.id, title: row.title || "Untitled chat", updated_at: row.updated_at, default: !!row.default, turns: row.turns || 0, model: row.model, part_of: row.part_of, parts: row.parts,
    mark: row.asking ? "asking" : row.running ? "working" : null })));
}

/// Opens one of `entry`'s chats (a row of `agentChats`). An agent on another computer opens through
/// its chat held there, then the view shows the chosen conversation on that computer.
const openAgentRow = (entry, row) => openWork(api, entry, { conversation: row.default ? undefined : row.id });

/// A tile or row: the agent's latest chat in its own folder. ARK: its newest chat of any folder.
/// An agent with no chat yet opens its first one, which becomes its default chat. `wanted`: the
/// chat to open while the agent has it.
async function openEntry(entry, wanted) {
  const mine = ++opens;
  if (entry.group) {
    if (!groupView()) return false;
    await showView(groupView(), { id: entry.id });
    return true;
  }
  if (entry.ark) {
    const view = viewRequest;
    const newest = (await arkChats())[0];
    if (mine !== opens || view !== viewRequest) return false;
    if (!newest) return arkNewChat();
    if (newest.id === state.sessionId && !detachedWindow) return showConversation();
    await api.openSession(newest.id);
    return true;
  }
  if (entry.session) return api.openAgentChat(entry.name, { project: entry.project, session: entry.session });
  // One of an agent's chats at work (a row under it): that chat. The default opens without an id.
  if (entry.chat) {
    if (entry.agent.ark) { await api.openSession(entry.chat.id); return true; }
    if (!entry.agent.session && !await homeFor(entry.agent, mine)) return false;
    return openAgentRow(entry.agent, entry.chat);
  }
  // This computer's agent while the window shows a chat on another one: its chats are listed here.
  if (!await homeFor(entry, mine)) return false;
  const view = viewRequest;
  const chats = await agentChats(entry);
  const latest = chats.find((chat) => chat.id === wanted) || chats[0];
  if (mine !== opens || view !== viewRequest) return false;
  // The default chat opens without an id: the view knows it before it lists the agent's chats.
  return api.openAgentChat(entry.name, { project: entry.project, conversation: latest && !latest.default ? latest.id : undefined });
}

/// New chat with `entry`. An agent on an agent program has one chat: that one opens. Until an
/// agent has its default chat, a new chat is that one (the phone shows only the default chat).
async function newChatWith(entry) {
  if ((!entry || entry.ark) && !assistant()) return newAgent();
  if (!entry || entry.ark) return arkNewChat();
  if (entry.program) return api.openAgentChat(entry.name, { project: entry.project });
  const mine = ++opens;
  // An agent on another computer starts its new chat there, through its chat held here.
  const away = !!entry.session;
  if (!away && !await homeFor(entry, mine)) return false;
  let chats;
  try { chats = await agentChats(entry); } catch (error) { if (mine === opens) toast(error.message); return false; }
  if (mine !== opens) return false;
  return api.openAgentChat(entry.name, { project: entry.project, ...(away ? { session: entry.session } : {}), ...(chats.some(chat => chat.default) ? { conversation: "new" } : {}) });
}

/// The window back on this computer, at the folder of `entry` (an agent of this computer), when
/// it shows a chat on another computer. False when it could not go back (with a toast) or a later
/// open (`mine`) took over.
async function homeFor(entry, mine) {
  if (currentLocation().runtime === state.runtime) return true;
  try { await arriveAt(entry.project); } catch (error) { if (mine === opens) toast(error.message); return false; }
  return mine === opens;
}

function newChatWithCurrent() {
  return newChatWith(currentEntry());
}

function openHistory(entry, words = "") {
  return searchChats({ scope: entry, words });
}

/// The title's menu: New chat and the last chats with the agent in view.
function recentMenu(anchor, { keyboard, onClose }) {
  const entry = currentEntry();
  const agent = chatIdentity()?.agent;
  const program = entry.program || agent?.program;
  const conversation = agent?.conversation || null;
  return openRecent(anchor, {
    keyboard, onClose, popover, online: state.online, key: entry.key,
    load: () => entry.ark ? arkChats() : agentChats(entry),
    current: row => entry.ark ? !state.view && row.id === state.sessionId : row.id === conversation || (!conversation && row.default),
    newChat: program ? null : () => newChatWith(entry),
    open: row => entry.ark ? api.openSession(row.id) : openAgentRow(entry, row),
    more: () => openHistory(entry),
  });
}

/// `/new` and `/history [words]` act on the agent in view, in every conversation.
function sharedCommand(text) {
  const line = String(text || "").trim();
  if (line === "/new") { void newChatWithCurrent(); return true; }
  const history = /^\/history(?:\s+([\s\S]*))?$/.exec(line);
  if (history) { void openHistory(currentEntry(), (history[1] || "").trim()); return true; }
  return false;
}

/// A folder from the window's picker; where there is none (a browser), a typed path.
async function askFolder(anchor, title) {
  const picked = await api.pickFolder({ title });
  if (picked !== undefined) return picked;
  return new Promise((done) => {
    const input = h("input.menu-input", { placeholder: "/full/path/to/folder", "aria-label": title, spellcheck: "false" });
    const menu = popover(anchor, [h("div.menu-head", title), input], { onClose: () => done(null) });
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && input.value.trim()) {
        const path = input.value.trim();
        done(path);
        menu.close();
      }
    });
    input.focus();
  });
}

/// A new ARK chat in a folder the person picks (it becomes a project if it was not one).
async function openFolder(anchor) {
  const path = await askFolder(anchor || $("#session-title"), "Open a folder");
  if (!path || !await api.addProject({ path })) return;
  const opened = (await transport.call("projects").catch(() => [])).find(project => project.current);
  await newChatIn(opened?.id);
}

function projectActions(project) {
  return registry.actions.filter((a) => {
    if (a.where !== "project") return false;
    try { return !a.when || a.when({ project }); } catch { return false; }
  });
}

/// The details pane's Folder menu. An agent's chat offers the app's actions only.
function folderMenu(anchor, { agent = false } = {}) {
  const summary = activeSummary();
  const project = summary?.project;
  if (!project) return;
  const item = (text, run, sub) => h("button.menu-item", { type: "button", role: "menuitem", onclick: () => { menu.close(); run(); } },
    sub ? h("span.menu-item-main", h("span", text), h("span.menu-item-sub", sub)) : h("span", text));
  const own = agent ? [] : [
    !summary.session?.turns && (api.canPickFolder || api.isLocal()) && item("Choose folder…", () => void openFolder(anchor)),
    item("Change folder…", async () => {
      const path = await askFolder(anchor, `Choose the folder for all chats in ${project.name}`);
      if (!path) return;
      try { await api.call("project_folder", { id: project.id, path }); } catch (e) { toast(e.message); }
    }, `All chats in ${project.name}`),
    item("Rename", () => renameFolder(anchor, project)),
    project.workspace && item("Copy path", () => navigator.clipboard?.writeText(project.workspace).then(() => toast("Copied"), e => toast(e.message))),
  ].filter(Boolean);
  const actions = projectActions(project).map((a) => item(a.label, async () => {
    try { await a.run({ project }, window.ark); } catch (e) { toast(e.message || String(e)); }
  }));
  if (!own.length && !actions.length) return;
  const menu = popover(anchor, [...own, own.length && actions.length ? h("div.menu-sep") : null, ...actions].filter(Boolean));
  menu.querySelector("button")?.focus({ preventScroll: true });
}

function renameFolder(anchor, project) {
  const input = h("input.menu-input", { value: project.name, "aria-label": "Folder name", maxlength: "120" });
  const menu = popover(anchor, [input]);
  input.addEventListener("keydown", async (e) => {
    if (e.key !== "Enter" || !input.value.trim()) return;
    menu.close();
    if (input.value.trim() === project.name) return;
    try { await api.call("rename_project", { id: project.id, name: input.value.trim() }); } catch (error) { toast(error.message); }
  });
  input.focus();
  input.select();
}

async function createGeneralSession(project) {
  leaveStart();
  if (!await showConversation()) return;
  if (detachedWindow) return newWindowSession(project);
  return change("new_session", project ? { project } : undefined);
}

// Moving to another chat never waits: a chat that is working goes on in the background.
async function change(method, params) {
  if (["open_session", "new_session", "open_project", "switch_project", "add_project"].includes(method)) {
    const request = ++viewRequest;
    if (!await leaveCurrentView() || request !== viewRequest) return false;
  }
  try {
    await transport.call(method, params);
    return true;
  } catch (e) {
    toast(e.message);
    return false;
  }
}

async function loadEarlier(before) {
  try {
    const turns = await transport.call("transcript", { before, limit: 30 });
    thread.renderStored(turns, { prepend: true, hasMore: turns.length === 30 });
  } catch (e) {
    toast(e.message);
  }
}

function setRunning(on) {
  state.running = on;
  composer.setRunning(on);
  showTitle();
  appEl.dataset.running = String(on);
  places?.show(state.summary, on);
}

// ---- session display -------------------------------------------------------------------------

function applySummary(s) {
  const before = state.sessionId;
  if (state.sessionId && s.session.id !== state.sessionId) saveDraft();
  const changed = s.session.id !== state.sessionId;
  const projectChanged = s.project?.id !== state.summary?.project?.id;
  const runtimeChanged = !!state.summary && s.location?.runtime !== state.summary?.location?.runtime;
  const wasAway = placeAway(state.summary);
  if (projectChanged || runtimeChanged) { viewRequest++; pane?.setWorkspace(null); pane?.setExpanded(false); rememberedConversation = null; }
  state.summary = s;
  if (!isReady && validLocation(s.location)) {
    isReady = true;
    readyResolve();
  }
  state.sessionId = s.session.id;
  primarySurface?.setAttribute("data-session", state.sessionId);
  state.title = s.session.title || (s.session.turns ? "Untitled chat" : "");
  if (s.location) {
    resourceOnline.set(locationKey(s.location), !s.place || s.place.state === "ok");
    resourceNames.set(locationKey(s.location), s.place?.name || "");
  }
  showTitle();
  if (projectChanged || runtimeChanged) {
    for (const [id, entry] of views) {
      const kept = registry.views.get(id);
      if (!kept?.resourceScoped || kept.agentConversation) continue;
      retireResourceView(id, entry);
      views.delete(id);
    }
  }
  if ((projectChanged || runtimeChanged) && state.view) {
    const view = registry.views.get(state.view);
    const held = view?.agentConversation && (!assistant() || views.get(state.view)?.ctl?.holds?.(s.location));
    if (view?.resourceScoped && !held) void (assistant() || going ? showConversation(false) : goBack());
    else if (view?.projectScoped) views.get(state.view)?.ctl?.update?.({ project: s.project });
  }
  composer.setModel(s.model);
  composer.setExecutionMode(s.execution_mode || "auto", s.execution_mode_revision || 0);
  showTitle();
  drawNothing();
  if (nothingShown() && !going && sidebar?.agents) void openLast();
  if (changed) {
    // The pictures wait with the chat they were put in.
    if (before) imageStash.set(before, composer.stashImages());
    applyPrimaryChange(state.sessionId);
    composer.restoreImages(imageStash.get(state.sessionId));
    imageStash.delete(state.sessionId);
    const draft = savedDraft(state.sessionId);
    composer.input.value = draft;
    composer.caret = draft.length;
    composer.input.setSelectionRange(draft.length, draft.length);
    composer.changed();
  }
  places?.show(s, state.running);
  composer.dictation.routeChanged();
  // A chat on a computer that does not answer reads only.
  const away = placeAway(s);
  $("#composer").dataset.away = String(away);
  // Not by keyboard either.
  $("#input").readOnly = away;
  $("#send").disabled = away;
  document.title = s.session.title ? `${s.session.title} · ${s.name}` : s.name;
  // Its computer is back: what was not asked meanwhile is read once.
  if (wasAway && !away && !changed) {
    refreshRing();
    void composer.dictation.check();
  }
  return changed;
}

async function loadSession() {
  pane.reset(state.summary?.project?.id);
  placeAsks();
  thread.clear();
  const turns = await transport.call("transcript", { limit: 30 }).catch(() => []);
  if (turns.length) thread.renderStored(turns, { hasMore: turns.length === 30 });
  // A chat on a computer that does not answer is not empty: its turns are there. The line
  // above the composer says so.
  else if (!placeAway(state.summary)) showWelcome();
  thread.scroll(true);
  sidebar.refresh(state.sessionId);
  refreshRing();
}

function showWelcome() {
  thread.greet(state.sessionId);
}

function setRing(used, budget) {
  const ring = $("#ctx-ring");
  const pct = budget ? Math.min(1, used / budget) : 0;
  ring.textContent = used ? `${Math.round(pct * 100)}% context` : "";
  ring.dataset.level = pct > 0.9 ? "high" : pct > 0.7 ? "mid" : "low";
  ring.title = `${tokens(used)} of ${tokens(budget)} tokens · /context for the breakdown`;
}

async function refreshRing() {
  try {
    const v = await api.windowCall("context");
    setRing(v.total, v.budget);
  } catch {}
}

// ---- host events ------------------------------------------------------------------------------

// Every server event carries a sequence number. `hello` says how far its answer reaches, so
// events at or below it are already shown; events that arrive while the page boots wait in
// `early` and are applied after. A gap means events were lost: reload.
const feed = { seq: 0, booting: false, early: [] };

function receive(msg) {
  if (typeof msg.seq !== "number") return onEvent(msg);
  if (feed.booting) return void feed.early.push(msg);
  // `hello` does not carry the waiting list, so an `attention` it covers is still news.
  if (msg.seq <= feed.seq) return void (msg.kind === "attention" && waiting.refresh());
  if (feed.seq && msg.seq > feed.seq + 1) {
    feed.seq = msg.seq;
    waiting.refresh();
    return void boot(true);
  }
  feed.seq = msg.seq;
  onEvent(msg);
}

function connection(msg) {
  const el = $("#toast");
  state.online = msg.kind === "connected";
  if (msg.kind === "connected") {
    waiting.refresh();
    return toast("Reconnected");
  }
  state.connectionEpoch++;
  sidebar.setOnline(false);
  if (msg.kind === "reconnecting") return toast(`Connection lost; retrying in ${duration(Math.max(1000, msg.delay))}`);
  // Disconnected for good: say so until the person retries.
  clearTimeout(toastTimer);
  clear(el).append(...[h("span", "Disconnected from the agent. "), h("button.link", { onclick: () => { el.dataset.show = "false"; delete el.dataset.persist; msg.retry(); } }, "Retry"),
    // In the window on a runtime elsewhere: this computer's runtime is one click away.
    transport.openLocal ? h("span", " · ") : null,
    transport.openLocal ? h("button.link", { onclick: () => transport.openLocal() }, "Back to this computer") : null].filter(Boolean));
  el.dataset.persist = "";
  el.dataset.show = "true";
}

/// While an agent uses the person's computer: who, and a way to take it back. Nothing shows
/// otherwise.
function showComputer(user = state.computerUser, activity = state.computerActivity) {
  state.computerUser = user;
  state.computerActivity = activity;
  const el = $("#computer-use");
  clear(el);
  const hazard = state.computerHazard;
  const message = hazard ? hazard.error || `Check your message in ${hazard.app}` : activity?.line;
  el.hidden = !user && !hazard;
  if (el.hidden) return;
  const who = user ? h("button.computer-who", { type: "button", title: user.session ? "Open the chat" : "" },
    // On a runtime elsewhere it is not the person's own computer.
    h("span.working-dot"), message || `${user.who} is using ${(window.ark?.isLocal?.() ?? true) ? "your computer" : "the computer ARK runs on"}`)
    : h("span.computer-who", { role: "status", "aria-live": "polite" }, message || "Computer needs attention");
  if (user?.session) who.onclick = () => api.openSession(user.session);
  const stop = h("button.computer-stop", { type: "button", title: "Take the computer back" }, "Stop");
  stop.onclick = () => transport.call("computer_stop").catch((e) => toast(e.message));
  const check = hazard ? h("button.computer-stop", { type: "button", "aria-label": "Check the message app again" }, "Check again") : null;
  if (check) check.onclick = () => transport.call("computer_check").catch((e) => toast(e.message));
  const review = hazard ? h("button.computer-stop", { type: "button" }, "Review…") : null;
  if (review) review.onclick = () => reviewComputerMessage((method, params) => transport.call(method, params), () => {}, review).catch(e => toast(e.message));
  el.append(...[who, check, review, user ? stop : null].filter(Boolean));
}

/// Another chat's turn: it works in the background. Its question waits in the tray; the
/// sidebar marks it while it works.
function elsewhere(msg) {
  if (msg.kind === "approval") {
    state.approvals.set(msg.id, msg);
    ask(msg);
  } else if (msg.kind === "approval_closed") {
    state.approvals.delete(msg.id);
  } else if (msg.kind === "turn_finished" || msg.kind === "post") {
    sidebar.refresh(state.sessionId);
  }
}

function onEvent(msg) {
  // The session ended (signed out from another device, or its time is up): the code field.
  if (msg.kind === "signed_out") return signInScreen();
  if (msg.kind === "reconnecting" || msg.kind === "disconnected" || msg.kind === "connected") {
    dispatchExt(`ark:${msg.kind}`, msg);
    return connection(msg);
  }
  if (msg.kind === "resource_connection" && msg.location) {
    resourceOnline.set(locationKey(msg.location), !!msg.online);
    if (msg.update) resourceUpdate.set(locationKey(msg.location), msg.place);
    else resourceUpdate.delete(locationKey(msg.location));
  }
  if (msg.kind === "approval") {
    state.approvals.set(msg.id, msg);
    sidebar.setAttention([...state.approvals.values()]);
  } else if (msg.kind === "approval_closed") {
    state.approvals.delete(msg.id);
    sidebar.setAttention([...state.approvals.values()]);
  }
  // App scripts can follow the same stream: `ark.on("ark:turn_finished", fn)`.
  // A summary listener must see the new summary through `ark.summary()`, not the previous
  // chat. Summary is dispatched in its case below, after `applySummary`.
  if (msg.kind !== "ext" && msg.kind !== "text" && msg.kind !== "summary") dispatchExt(`ark:${msg.kind}`, msg);
  // A detached window owns its foreground in the page. Runtime-wide summary events belong to
  // another native window; addressed events still update this window's live chat.
  if (detachedWindow && msg.session && secondaryChats.get(msg.session)?.handle(msg)) return;
  if (detachedWindow && msg.kind === "summary") return;
  // A question an orchestrated agent asks belongs to no chat (`session` is empty).
  if (msg.session && msg.session !== state.sessionId) {
    if (secondaryChats.get(msg.session)?.handle(msg)) return;
    return elsewhere(msg);
  }
  switch (msg.kind) {
    case "turn_started":
      if (!thread.live) {
        thread.begin(msg.input);
      }
      asked = msg.input;
      setRunning(true);
      break;
    case "turn_cleanup":
      toast(msg.message);
      break;
    case "text":
      thread.event(msg);
      break;
    case "event": {
      thread.event(msg);
      const ev = msg.event;
      if (ev.type === "context" && !["plan", "critic"].includes(ev.report.role)) setRing(ev.report.total, ev.report.budget);
      else if (ev.type === "steered") composer.delivered(ev.text);
      else if (ev.type === "present" && (!activeSession || activeSession === state.sessionId)) present(ev.directive);
      break;
    }
    case "approval":
      state.approvals.set(msg.id, msg);
      // An orchestrated agent's question is not part of the conversation: it waits in the
      // tray, whatever the main column shows.
      if (msg.request?.agent) ask(msg);
      else thread.approval(msg, decide);
      break;
    case "approval_closed":
      state.approvals.delete(msg.id);
      thread.approvalClosed(msg.id);
      document.querySelector(`#asks .approval[data-id="${msg.id}"]`)?.remove();
      break;
    case "orch":
      if (/^(task_|agent)/.test(msg.event?.type || "")) refreshAgentsSoon();
      break;
    case "working":
      state.working = msg.working || [];
      sidebar.setWorking(state.working);
      break;
    case "computer":
      showComputer(msg.user, state.computerActivity);
      break;
    case "computer_action":
      if (msg.activity) msg.activity.line = msg.line;
      showComputer(state.computerUser, msg.activity);
      break;
    case "computer_hazard":
      state.computerHazard = msg.hazard;
      showComputer();
      break;
    case "post":
      thread.post(msg.post);
      if (msg.session === state.sessionId) waiting.seen(state.sessionId);
      break;
    case "turn_finished": {
      thread.finish(msg);
      setRunning(false);
      if (msg.summary) applySummary(msg.summary);
      sidebar.refresh(state.sessionId);
      refreshRing();
      composer.clearSteering();
      if (msg.model_away) chooseAnother(composer, asked);
      const next = composer.takeNext(msg.undelivered || []);
      if (next) setTimeout(() => submit(next.text, { images: next.images, named: next.named, context: next.context }), 120);
      break;
    }
    case "summary":
      // Another chat: rebuild from the host, which knows whether it is working.
      {
        const changed = applySummary(msg.summary);
        dispatchExt("ark:summary", msg);
        if (changed) boot(true);
        else sidebar.refresh(state.sessionId);
      }
      break;
    case "sessions":
      sidebar.chatsChanged(msg.session);
      break;
    case "attention":
      waiting.refresh();
      // A link came, went, or changed state: the places offered and the agents listed follow.
      if (msg.linked) {
        places.load();
        refreshAgentsSoon();
        dispatchExt("ark:linked", msg);
      }
      break;
    case "place_changes":
      places.changed(msg);
      break;
    case "ext":
      // An event the host tagged with the chat that asked says where it came from, so a job's
      // waiter takes only its own location's events.
      dispatchExt(msg.name, msg.ref && msg.payload && typeof msg.payload === "object" ? { ...msg.payload, location: msg.ref.location } : msg.payload);
      if (msg.name === "ark:group") refreshAgentsSoon();
      break;
    case "resync":
      // Events were lost, a chat change may be one of them.
      sidebar.chatsChanged();
      waiting.refresh();
      boot(true);
      break;
  }
}

// Agents' marks follow their tasks; a burst of events reads them once.
let agentsTimer = 0;
// Once within 250 ms of the first event of a burst: a steady stream of events still refreshes.
function refreshAgentsSoon() {
  if (agentsTimer) return;
  agentsTimer = setTimeout(() => {
    agentsTimer = 0;
    sidebar.refresh();
    dispatchExt("ark:agents");
  }, 250);
}

/// A question an app's conversation shows on screen. The tray does not repeat it.
function inPlace(id) {
  return [...document.querySelectorAll(`.chat-view .approval[data-id="${CSS.escape(String(id))}"]`)].some((card) => card.getClientRects().length > 0);
}

/// The tray holds the agents' questions that no conversation on screen shows, and no other.
function settleTray() {
  for (const msg of state.approvals.values()) {
    if (!msg.request?.agent) continue;
    const there = document.querySelector(`#asks .approval[data-id="${CSS.escape(String(msg.id))}"]`);
    if (inPlace(msg.id)) there?.remove();
    else if (!there) ask(msg);
  }
}
addEventListener(PLACED, settleTray);
// A view hidden, shown, closed or opened (another page, the side pane, the side by side columns)
// hides or shows the cards it holds without drawing them again: settle the tray once a frame.
let settling = false;
new MutationObserver(() => {
  if (settling || ![...state.approvals.values()].some((m) => m.request?.agent)) return;
  settling = true;
  requestAnimationFrame(() => { settling = false; settleTray(); });
}).observe(document.body, { attributes: true, attributeFilter: ["hidden"], childList: true, subtree: true });

function ask(msg) {
  if (document.querySelector(`#asks .approval[data-id="${msg.id}"]`) || inPlace(msg.id)) return;
  const card = approvalCard(msg, decide);
  // Another chat's question says which chat, and opens it.
  if (msg.session && !msg.request?.agent) {
    card.dataset.chat = msg.session;
    card.prepend(h("button.approval-chat", { type: "button", onclick: () => api.openSession(msg.session) },
      `In ${msg.chat || "another chat"}`));
  } else if (msg.project?.id) {
    // An agent's question from another project says which, and opens it: "Always in this
    // project" means that project.
    card.dataset.project = msg.project.id;
    card.prepend(h("button.approval-chat", { type: "button", onclick: () => (assistant() ? api.openProject(msg.project.id) : api.openAgentChat(msg.request.agent, { project: msg.project.id })) },
      `In ${msg.project.name}`));
  }
  $("#asks").append(card);
  placeAsks();
}

/// A question's project shows only while the window is in another one.
function placeAsks() {
  const here = state.summary?.project?.id;
  for (const card of document.querySelectorAll("#asks .approval[data-project]")) {
    card.querySelector(".approval-chat").hidden = card.dataset.project === here;
  }
}

async function decide(id, decision) {
  try {
    await transport.call("approve", { id, decision });
  } catch (e) {
    for (const card of document.querySelectorAll(`.approval[data-id="${id}"]`)) card.restore?.();
    toast(e.message);
  }
}

function openArtifactTab(id, viewerId, params, location = currentLocation()) {
  const v = registry.viewers.find((x) => x.id === viewerId);
  const prm = params === undefined && viewerId ? { viewer: viewerId } : params && { ...params, viewer: viewerId };
  const ark = scopedApi(location);
  const key = resourceKey("art", location, id);
  pane.openTab(key, "Artifact", "file", (el, p) => {
    const ctl = artifactView(el, ark, id, viewerId, p);
    ark.call("artifact", { id, length: 1 }).then((r) => retitle(key, r.artifact.name)).catch(() => {});
    return ctl;
  }, prm, { wide: v ? !!v.wide : registry.viewers.some((x) => x.wide), fill: true, api: ark });
}

function present(d, target = api) {
  if (document.hidden || !document.hasFocus()) return;
  const entry = state.view && views.get(state.view);
  const view = state.view && registry.views.get(state.view);
  if (entry && !view?.workspace && !entry.ctl?.conversation?.()) return;
  if (view?.workspace && entry.ctl?.acceptsPresentation && !entry.ctl.acceptsPresentation(d)) return;
  const by = presenterFor(d.view);
  // A file opens in a tab of its own, unless the app shows files itself.
  if (d.view === "file" && d.path && (!by?.panel || by.panel.builtin)) return target.openFile(d.path, d);
  if (by?.view) return target.openView(by.view.id, d);
  if (by?.panel) return target.openPanel(by.panel.id, d);
  if (by?.viewer && d.artifact) return target.openArtifact(d.artifact, by.viewer.id, d);
  if (d.artifact) return target.openArtifact(d.artifact, undefined, d);
  if (d.view === "evidence" && d.locator) return target.openInvocation(d.locator);
  toast(`The agent asked to show ${d.view === "split" ? "a split view" : `a ${d.view}`}, which this window cannot show.`);
}

// ---- views in the main column ---------------------------------------------------------------

/// Show an app's view in place of the conversation. A view is built once; showing it again
/// passes new params to `update`, or calls `refresh`.
let rememberedConversation = null, viewRequest = 0;
const retainedResourceViews = new Map();
const retainedViewKey = (id, location) => JSON.stringify([id, location.runtime, location.project]);
function retireResourceView(id, entry) {
  const key = retainedViewKey(id, entry.location);
  entry.el.hidden = true; entry.el.inert = true;
  retainedResourceViews.set(key, entry);
  entry.retiring = Promise.resolve().then(() => entry.ctl?.beforeRemove?.() ?? true).then(allowed => {
    if (allowed !== true) return false;
    entry.ctl?.dispose?.(); entry.el.remove(); entry.retired = true;
    if (retainedResourceViews.get(key) === entry) retainedResourceViews.delete(key);
    return true;
  }).catch(error => { toast(`Unfinished work in the previous project: ${error.message}. Return to that project to continue.`); return false; });
  return entry.retiring;
}
async function showView(id, params) {
  const v = id === SETTINGS ? settingsView : registry.views.get(id);
  if (!v) return toast(`No view named ${id}`);
  leaveStart();
  opens++; // a chat still on its way does not cover what was asked for after it
  const request = ++viewRequest;
  const previous = state.view && views.get(state.view);
  if (previous && state.view !== id && previous.ctl?.beforeRemove) {
    try { if (await previous.ctl.beforeRemove() !== true || request !== viewRequest) return; }
    catch (error) { toast(error.message); return; }
  }
  if (v.workspace && !registry.views.get(state.view)?.workspace) rememberedConversation = previous?.ctl?.conversation?.() || null;
  if (!v.workspace) rememberedConversation = null;
  pane?.restoreConversation();
  // The agents' chats come back as they were left.
  const kept = v.agentConversation && views.has(id);
  if ((v.projectScoped || v.resourceScoped) && !kept && params === undefined) params = { project: api.project() };
  const location = { ...currentLocation() };
  let entry = views.get(id);
  if (entry && v.resourceScoped && !v.agentConversation && (entry.location.runtime !== location.runtime || entry.location.project !== location.project)) {
    retireResourceView(id, entry);
    views.delete(id);
    entry = null;
  }
  let restored = false;
  if (!entry && v.resourceScoped) {
    const key = retainedViewKey(id, location), retained = retainedResourceViews.get(key);
    if (retained) {
      await retained.retiring;
      if (request !== viewRequest) return false;
      if (!retained.retired) {
        retainedResourceViews.delete(key); entry = retained; entry.el.inert = false; views.set(id, entry); restored = true;
      }
    }
  }
  if (!entry) {
    const el = h("div.view", { "data-view": id });
    $("#stage").append(el);
    entry = { el, ctl: null, location };
    views.set(id, entry);
    try {
      entry.ctl = (v.agentConversation ? besideViews(v, el, params, besideDeps)
        : v.render(el, params, v.resourceScoped ? scopedApi(location) : window.ark)) || {};
    } catch (e) {
      console.error(e);
      el.append(h("div.insp-empty", String(e)));
      entry.ctl = {};
    }
  } else if (!restored && params !== undefined && entry.ctl.update) {
    entry.ctl.update(params);
  } else if (!restored) {
    entry.ctl.refresh?.();
  }
  if (state.view && state.view !== id) views.get(state.view)?.ctl?.hide?.();
  for (const [k, x] of views) x.el.hidden = k !== id;
  state.view = id;
  state.past = null;
  drawNothing();
  entry.ctl.show?.();
  if (v.agentConversation && params?.name) setAgent({ name: params.name, project: params.project || location.project });
  else if (v.agentConversation && params?.draft) setAgent(null);
  // A group's chat: its tile is the current one.
  if (v.groupConversation && params?.id) { state.agent = null; sidebar?.markAgent(`group:${params.id}`); }
  if (v.agentConversation || v.groupConversation) state.chatView = id;
  appEl.dataset.view = id;
  $("#stage").hidden = false;
  showTitle();
  sidebar.markView(id);
  topbar.mark(id);
  reportFocus();
  entry.ctl.focusInput?.();
  if (pane?.isOpen) pane.reportFocus();
  pane?.syncConversation();
}

async function leaveCurrentView() {
  const entry = state.view && views.get(state.view);
  if (!entry?.ctl?.beforeRemove) return true;
  try { return await entry.ctl.beforeRemove() === true; }
  catch (error) { toast(error.message); return false; }
}

async function showConversation(focusComposer = true, closing = false) {
  const request = ++viewRequest;
  if (state.view && views.get(state.view)?.ctl?.beforeRemove && (!await leaveCurrentView() || request !== viewRequest)) return false;
  state.chatView = null;
  setAgent(null);
  drawNothing();
  const covers = closing && !assistant() && (noneNow || !!first?.holds());
  if (covers) {
    startLeft = false;
    appEl.dataset.noAgents = "true";
  }
  if (!state.view) {
    pane?.syncConversation();
    if (covers) first?.focus();
    return true;
  }
  pane?.restoreConversation();
  views.get(state.view)?.ctl?.hide?.();
  state.view = null;
  drawNothing();
  delete appEl.dataset.view;
  $("#stage").hidden = true;
  showTitle();
  sidebar.markView(null);
  topbar.mark(null);
  reportFocus();
  if (covers) first?.focus();
  else if (focusComposer) composer.focus();
  pane?.syncConversation();
  return true;
}

/// An agent's face and name from its sidebar row, for the title bar while its chat has not read
/// the agent yet (another folder or computer answers later). The chip does not wait for that.
function arrivingIdentity() {
  const agent = state.agent;
  if (!agent || !registry.views.get(state.view)?.agentConversation) return null;
  const row = (sidebar?.agents || []).find(a => a.name === agent.name && a.project === agent.project);
  const name = row?.title || agent.name;
  return { name, description: row?.description || "", avatar: size => agentFace(agent.name, size, typeof row?.look === "string" ? row.look : "") };
}

/// The chat's title over the conversation; over a view of the project (whose tab says which),
/// the project's name; else the view's title (Settings).
/// Who this chat is with. An app view supplies its own; a plain chat is with ARK itself.
function chatIdentity() {
  if (state.view) {
    const identity = views.get(state.view)?.ctl?.identity?.() || arrivingIdentity();
    // An agent's chat works in the agent's folder: the app's folder actions only.
    if (identity?.agent && !identity.folder) {
      const project = activeSummary()?.project;
      if (project) identity.folder = { name: project.name, path: project.workspace || "", open: projectActions(project).length ? (anchor) => folderMenu(anchor, { agent: true }) : null };
    }
    // Read only when the details pane draws: opening an agent asks nothing more.
    return identity;
  }
  const summary = activeSummary();
  if (!summary?.session || nothingShown()) return null;
  if (readsPast()) return { name: state.title, description: summary.project?.name || "", avatar: () => icon("chat"), chats: false };
  const active = secondaryChats.get(activeSession)?.composer || composer;
  const picker = registry.modelPicker;
  const spec = summary.model;
  const sessionId = summary.session.id;
  return {
    name: summary.name || "ARK",
    title: secondaryChats.get(activeSession)?.summary?.session?.title || state.title || "New chat",
    description: summary.tagline || "",
    avatar: arkFace,
    model: {
      label: active.model.textContent,
      mark: () => picker?.mark?.(spec) || null,
      disabled: secondaryChats.get(activeSession)?.running ?? state.running,
      open: (anchor) => active.modelMenu(anchor),
    },
    rename: async (title) => {
      await transport.call("rename_session", { id: sessionId, title });
      if (sessionId === state.sessionId) state.title = title;
      showTitle();
    },
    folder: summary.project ? { name: summary.project.name, path: summary.project.workspace || "", open: (anchor) => folderMenu(anchor) } : null,
  };
}

function currentChat() {
  const surface = state.view ? views.get(state.view)?.ctl?.conversation?.()?.surface : primarySurface;
  return surface?.querySelector("form.composer")?.chatKey?.() || null;
}

let chatSaid = null;
function sayChat() {
  const id = currentChat()?.id || null;
  if (id === chatSaid) return;
  chatSaid = id;
  dispatchExt("ark:chat", { kind: "chat" });
}

function showTitle() {
  sidebar?.paintCurrent();
  const v = state.view && (state.view === SETTINGS ? settingsView : registry.views.get(state.view));
  const el = $("#session-title");
  const controller = v && views.get(state.view)?.ctl;
  el.textContent = !v ? state.title || "" : controller?.title?.() || (v.nav === true ? state.summary?.project?.name || "" : v.title);
  let options = $("#view-options");
  if (!options) {
    options = h("button.icon-btn", { id: "view-options", type: "button", "aria-label": "Conversation options", "aria-haspopup": "menu", onclick: () => {
      const entries = views.get(state.view)?.ctl?.menu?.();
      if (entries?.length) popover(options, entries);
    } }, icon("more"));
    $(".top-actions").prepend(options);
  }
  // Only when the view has something there: New chat and Details have their own controls.
  options.hidden = !(controller?.menu?.() || []).length;
  // The face and name of who the chat is with replace the plain title and open its details.
  const chip = identity?.draw(chatIdentity());
  if (chip) el.replaceChildren(chip);
  const workspace = state.view && registry.views.get(state.view)?.workspace && views.get(state.view);
  pane?.setWorkspace(workspace ? workspace.el : null, workspace ? () => workspace.ctl?.focus?.() || null : null);
  pane?.syncConversation();
  sayChat();
}

/// What the person looks at: the view's focus, else the side pane's.
function reportFocus() {
  if (pane?.workspace || pane?.expanded || (pane?.isOpen && document.activeElement?.closest("#pane"))) return pane.reportFocus();
  const entry = state.view && views.get(state.view);
  if (entry) {
    let focus = null;
    try { focus = entry.ctl?.focus?.() || null; } catch {}
    if (focus) return api.setFocus(focus);
  }
  pane.reportFocus();
}

// ---- command palette (⌘K) ------------------------------------------------------------------

/// An action's `when` decides whether it is offered now (a throwing `when` hides it).
function shown(a) {
  try {
    return !a.when || !!a.when({});
  } catch {
    return false;
  }
}

function panelShown(panel, project = api.project()) {
  try {
    return !panel.when || !!panel.when({ project });
  } catch {
    return false;
  }
}

/// What the window can do, as rows of the search: `{ label, hint?, run }`.
function commands() {
  // A keyboard hint where there is a keyboard.
  const keys = (chord) => (matchMedia("(pointer: coarse)").matches ? "" : label(chord));
  return [
    { label: "New chat", hint: keys("⌘N"), run: () => api.newSession() },
    ...((api.canPickFolder || api.isLocal()) ? [{ label: "Open folder…", run: () => void openFolder() }] : []),
    ...(!api.canPickFolder ? [{ label: "Upload a folder…", run: () => uploadFolder({
      ...api,
      openProject: async (id) => { if (await api.openProject(id)) await newChatIn(id); },
    }) }] : []),
    ...sidebar.hiddenList().map(([id, name]) => ({ label: `Show ${name} again`, run: () => sidebar.restore(id) })),
    ...[...registry.views.values()]
      // A view of one chat, group or file is found by that, not by its kind.
      .filter((v) => !v.resourceScoped && !v.groupConversation && (!v.when || v.when({ project: api.project() })))
      .map((v) => ({ label: v.title, run: () => showView(v.id) })),
    ...(registry.settings.size ? [{ label: "Settings", hint: keys("⌘,"), run: () => api.openSettings() }] : []),
    ...[...registry.panels.values()]
      .filter((p) => panelShown(p))
      .map((p) => ({ label: p.title, run: () => api.openPanel(p.id) })),
    ...registry.actions.filter((a) => (!a.where || a.where === "palette") && shown(a)).map((a) => ({ label: a.label, run: () => a.run({}, window.ark) })),
    ...(state.commands || [])
      .filter((c) => composer.commandAvailable(`/${c.name}`))
      .map((c) => ({ label: `/${c.name}${c.usage ? " " + c.usage : ""}`, hint: c.summary, run: () => (c.usage && !c.usage.startsWith("[") ? composer.set(`/${c.name} `) : runCommand(`/${c.name}`)) })),
  ];
}

function closePalette() {
  const overlay = $("#overlay");
  overlay.hidden = true;
  composer.focus();
}

/// The agents, tasks and notes this window shows, as rows of the search.
function known() {
  if (!work) return [];
  const people = (sidebar?.entries() || []).filter((entry) => !entry.ark && !entry.group && !entry.program);
  return [
    ...people.map((entry) => ({ title: entry.label, description: entry.place || entry.role || "", face: (size) => sidebar.face(entry, size),
      open: () => api.openAgentChat(entry.name, { project: entry.project, ...(entry.place ? { session: entry.session } : {}) }) })),
    ...work.items().filter((w) => w.state !== "done").map((w) => ({ title: w.title, description: dueWords(w.due), icon: "check", kind: "Task", words: w.note, open: () => showView("plan", { task: w.id }) })),
    ...work.notes().map((n) => ({ title: n.goal, description: work.projectName(n.project), icon: "file", kind: "Note", words: n.body, open: () => showView("notes", { note: n.id }) })),
  ];
}

/// Text as the search compares it: `-` and `_` are spaces.
const searched = (text) => plain(text || "").replace(/[-_]+/g, " ");

/// The finished work Now holds, as rows of the search.
function finished() {
  const agents = sidebar?.agents || [], hidden = hiddenProjects(), withArk = assistant();
  return (waiting?.done || []).filter((n) => !hidden.has(n.project) && (n.agent || withArk)).map((n) => {
    const at = new Date(n.at_ms), day = dueWords(dayFrom(0, at));
    return {
      title: n.title, at: n.at_ms, day, chat: n.done?.chat || n.chat, files: n.done?.files || [],
      words: [n.done ? n.done.said : n.line, day, at.toLocaleDateString("en-US", { weekday: "long" })].join("\n"),
      description: [...new Set([n.kind === "failed" && "Did not finish", nameIn(agents, n), whereOf(n)].filter(Boolean))].join(" · "),
      face: (size) => (n.agent ? agentFace(n.agent, size, agents.find((a) => a.name === n.agent)?.look || "") : arkFace(size)),
      open: () => openItemChat(window.ark, waiting, agents, n),
    };
  });
}

/// The words of the search as a task to add, with the day, time and agent they name; or null.
function taskOf(words) {
  if (!work || !hasAgentView()) return null;
  const people = work.mine(), found = quickAdd(words, people), at = found.agent || work.target();
  if (!found.title || !at) return null;
  return {
    title: found.title, icon: "plus", kind: "Add task", task: true,
    description: [dueWords(found.due), found.agent && (found.agent.title || found.agent.name)].filter(Boolean).join(" · "),
    open: async () => {
      const made = await work.add(at, found.title, { owner: found.agent?.name || PERSON, ...(found.due ? { due: found.due } : {}) });
      if (found.agent && !found.due) await work.give(made, found.agent);
      toast(found.agent && !found.due ? `${found.agent.title || found.agent.name} has it` : "Task added", { action: { label: "Open", run: () => showView("plan", { task: made.id }) } });
    },
  };
}

/// The chats found last, shown at once the next time.
let lastFound = null;
let searchGeneration = 0;
/// ⌘K and ⇧⌘F: one field to find an agent, a chat, a task, a note or an action, or to add a task. With `scope` (an agent, or ARK), only that
/// agent's chats (`/history`, All chats), filtered by `words`.
async function searchChats({ scope = null, words = "" } = {}) {
  const overlay = $("#overlay");
  if (!overlay.hidden && !scope) return closePalette();
  const restore = document.activeElement;
  const generation = ++searchGeneration;
  const location = { ...currentLocation() };
  const searchRuntime = state.runtime;
  const placeholder = scope ? `Search chats with ${scope.label || scope.name}` : hasAgentView() ? "Search or add a task" : "Search chats and agents";
  const input = h("input.palette-input", { placeholder, "aria-label": placeholder, role: "combobox", "aria-autocomplete": "list", "aria-controls": "chat-search-results", "aria-expanded": "true" });
  input.value = words;
  const list = h("div.palette-list", { id: "chat-search-results", role: "listbox", "aria-busy": "true" }, h("div.palette-empty", "Searching…"));
  // One live region for the whole search, changed in place: a fresh node per keystroke is announced again each time.
  const said = h("div.sr-only", { role: "status" });
  const say = (text) => { if (said.textContent !== text) said.textContent = text; };
  const local = scope ? [] : [...known(), ...commands().map((c) => ({ title: c.label, kind: c.hint, command: true, open: c.run }))];
  let items = !scope && lastFound?.runtime === searchRuntime ? lastFound.items : [];
  const past = scope ? [] : finished();
  const answered = new Set(past.map((item) => item.chat).filter(Boolean));
  let failedProjects = 0;
  let loadState = "loading";
  let loadError = "";
  let selected = 0;
  // The rows of the person's lists that hold what is typed, asked for as it changes.
  let rows = [], asking = 0, chosen = null, moved = false;
  const askRows = (words) => {
    clearTimeout(asking);
    if (scope || !lists || words.length < 2) { rows = []; return; }
    asking = setTimeout(() => lists.search(words, (at, found, names) => {
      if (generation !== searchGeneration || input.value.trim() !== words) return;
      rows = [...rows.filter((item) => item.asked === words), ...found.map((row) => {
        const [first, ...rest] = shownFields(at.section).map((f) => show(f, row.values[f.id], { names, decimals: at.decimals }));
        return { title: first, description: rest.filter(Boolean).slice(0, 2).join(" · "), words: rest.join("\n"), asked: words, icon: "sheet", kind: at.section.title, open: () => showView(`${SECTION}${at.section.id}`, { row: row.id }) };
      })];
      // What is chosen stays chosen while rows arrive; a new task only when the person went to it.
      const on = moved || !chosen?.task ? chosen : null;
      selected = Math.max(0, on ? paint().findIndex((item) => item === on || (item.task && on.task)) : 0);
      paint();
    }), 120);
  };
  const close = () => {
    clearTimeout(asking);
    searchGeneration++;
    overlay.hidden = true;
    if (restore?.isConnected) restore.focus();
    else composer.focus();
  };
  const open = async (item) => {
    close();
    if (item.open) {
      try { await item.open(); } catch (error) { api.toast(error.message || "Could not open the chat"); }
      return;
    }
    try {
      if (state.runtime !== searchRuntime || currentLocation()?.runtime !== location.runtime) throw new Error("The computer changed. Search again.");
      if (currentLocation()?.project !== item.project.id || currentLocation()?.runtime !== searchRuntime) {
        let off, timer;
        const observed = new Promise((resolve, reject) => {
          const inspect = () => {
            const now = currentLocation();
            if (now?.runtime !== location.runtime && now?.runtime !== searchRuntime) reject(new Error("The computer changed. Search again."));
            else if (now?.project === item.project.id && now?.runtime === searchRuntime) resolve();
          };
          off = onExt("ark:summary", inspect);
          timer = setTimeout(() => reject(new Error("The project did not open. Try again.")), 4000);
          inspect();
        });
        try {
          await Promise.all([observed, api.openProject(item.project.id).then(ok => {
            if (!ok) throw new Error("Could not open the project");
          })]);
        } finally { off?.(); clearTimeout(timer); }
      }
      const now = currentLocation();
      if (now?.runtime !== searchRuntime || now?.project !== item.project.id) throw new Error("The project changed. Search again.");
      if (item.source) await item.source.open(item.entry, api.at(now));
      else await api.openSession(item.session.id);
    } catch (error) {
      api.toast(error.message || "Could not open the result");
    }
  };
  const paint = () => {
    const typed = searched(input.value).split(/\s+/).filter(Boolean), query = typed.join(" ");
    const all = (text) => typed.every((word) => text.includes(word));
    // A chat with a result is that row, still found by what the chat was found by.
    const chats = new Map(items.filter((item) => answered.has(item.chat)).map((item) => [item.chat, item]));
    const has = (item) => {
      const chat = item.at && chats.get(item.chat);
      return all(searched([item.title, item.description, item.project?.name, item.words, ...(item.files || []), chat?.title, chat?.description, chat?.project?.name].join("\n")));
    };
    // What starts with the words, then what was asked with them, then the rest; newest first in each.
    const rank = (item) => { const title = searched(item.title); return title.startsWith(query) ? 0 : all(title) ? 1 : 2; };
    const when = (item) => item.at ?? (item.updated_at ? Date.parse(item.updated_at) : Number.MAX_SAFE_INTEGER);
    const order = (a, b) => rank(a) - rank(b) || when(b) - when(a);
    const seen = new Set();
    const once = (item) => !item.chat || !seen.has(item.chat) && !!seen.add(item.chat);
    const shown = scope ? items.filter(has).slice(0, 100)
      : !query ? [...items.slice(0, 20), ...local.filter((item) => item.command)]
      : [...[...[...local, ...past, ...items.filter((item) => !answered.has(item.chat))].filter(has).sort(order).filter(once).slice(0, 60), ...rows.filter((item) => item.asked === input.value.trim() || has(item))].sort(order), taskOf(input.value)].filter(Boolean);
    selected = Math.min(selected, Math.max(0, shown.length - 1));
    chosen = shown[selected] || null;
    clear(list);
    list.setAttribute("aria-busy", String(loadState === "loading"));
    if (loadState === "loading" && !shown.length) {
      say("");
      list.append(h("div.palette-empty", "Searching…"));
      input.removeAttribute("aria-activedescendant");
      return [];
    }
    if (loadState === "error" && !shown.length) {
      say("");
      list.append(h("div.palette-empty", { role: "status" }, loadError || "Search is not available", h("button.btn", { type: "button", onclick: () => void loadResults() }, "Try again")));
      input.removeAttribute("aria-activedescendant");
      return [];
    }
    if (failedProjects) list.append(h("div.palette-note", "Some results are not available", h("button.btn.ghost", { type: "button", onclick: () => void loadResults() }, "Try again")));
    let message = "";
    if (!shown.length) {
      const noun = scope ? "chats" : "chats or agents";
      message = items.length || past.length ? `No match for ${echo(input.value)}`
        : failedProjects ? "Some results could not be searched"
        : `No ${noun}`;
      list.append(h("div.palette-empty", message));
    }
    say(message);
    shown.forEach((item, index) => {
      const face = item.icon ? icon(item.icon) : item.kind || item.command ? null : item.face ? item.face(28) : item.source ? item.source.face?.(item.entry, 28) || null : arkFace(28);
      const file = (item.files?.find((path) => typed.some((word) => searched(path).includes(word))) || item.files?.[0])?.split("/").pop();
      const row = h("div.palette-item", { id: `chat-search-${index}`, class: item.at ? "palette-result" : null, role: "option", "aria-selected": String(index === selected) },
        face ? h("span.palette-face", { "aria-hidden": "true" }, face) : null,
        h("span.palette-item-main", h("span", item.title || "Untitled"), h("span.palette-hint", [item.project?.name, item.description, file].filter(Boolean).join(" · "))),
        item.mark === "asking" ? h("span.palette-hint.palette-mark", "Needs you")
          : item.mark === "working" ? h("span.palette-hint.palette-mark", h("span.working-dot", { "aria-hidden": "true" }), "Working")
            : h("span.palette-hint", item.day ? item.day : item.kind ? item.kind : item.source ? (item.source.label || "") : item.updated_at ? ago(item.updated_at) : ""));
      row.addEventListener("mousedown", (event) => { event.preventDefault(); void open(item); });
      list.append(row);
    });
    const active = shown.length ? `chat-search-${selected}` : "";
    if (active) {
      input.setAttribute("aria-activedescendant", active);
      list.querySelector(`#${active}`)?.scrollIntoView({ block: "nearest" });
    } else input.removeAttribute("aria-activedescendant");
    return shown;
  };
  input.addEventListener("input", () => { selected = 0; moved = false; askRows(input.value.trim()); paint(); });
  input.addEventListener("keydown", (event) => {
    const shown = paint();
    if (event.key.startsWith("Arrow")) moved = true;
    if (event.key === "ArrowDown" && shown.length) { selected = (selected + 1) % shown.length; paint(); event.preventDefault(); }
    if (event.key === "ArrowUp" && shown.length) { selected = (selected + shown.length - 1) % shown.length; paint(); event.preventDefault(); }
    if (event.key === "Enter" && shown[selected]) { event.preventDefault(); void open(shown[selected]); }
    if (event.key === "Escape") { event.stopPropagation(); close(); }
  });
  clear(overlay).append(h("div.palette-box", input, list, said));
  overlay.hidden = false;
  overlay.onmousedown = (event) => event.target === overlay && close();
  input.focus();
  const loadResults = async () => {
    loadState = "loading";
    loadError = "";
    failedProjects = 0;
    paint();
    try {
      if (scope) {
        const rows = scope.ark ? await arkChats() : await agentChats(scope);
        if (generation !== searchGeneration) return;
        items = rows.map(row => ({
          title: row.title, updated_at: row.updated_at, mark: row.mark,
          project: scope.ark ? { id: row.project, name: row.folder } : null,
          open: () => scope.ark ? api.openSession(row.id) : openAgentRow(scope, row),
        }));
        loadState = "ready";
        paint();
        return;
      }
      // What the sidebar can reach: no hidden folder, ARK's chats only while ARK has a tile.
      const hidden = hiddenProjects();
      const projects = (await api.call("projects")).filter(project => !hidden.has(project.id));
      const withArk = assistant();
      const olds = withArk ? [] : await transport.call("sessions", { general: true });
      const sources = [...registry.searchSources.values()];
      const groups = await Promise.all(projects.map(async (project) => {
        const results = await Promise.allSettled([
          withArk ? api.call("sessions", { project: project.id }) : olds.filter((row) => row.project === project.id),
          ...sources.map(source => Promise.resolve().then(() => source.load(project, api))),
        ]);
        const rows = [];
        results.forEach((result, index) => {
          if (result.status === "rejected") { failedProjects++; return; }
          if (!Array.isArray(result.value)) { failedProjects++; return; }
          for (const entry of result.value) {
            if (index === 0) {
              if (entry.turns > 0) rows.push({ project, session: entry, chat: entry.id, title: entry.title, updated_at: entry.updated_at, ...(withArk ? {} : { icon: "chat", open: () => api.openSession(entry.id) }) });
            } else if (typeof entry?.id === "string" && typeof entry.title === "string") {
              rows.push({ project, entry, chat: entry.id, source: sources[index - 1], title: entry.title, description: entry.description, updated_at: entry.updated_at });
            }
          }
        });
        return rows;
      }));
      // Each agent the sidebar shows, with its chats; one whose first turn runs counts.
      const agents = hasAgentView() ? (sidebar?.entries() || []).filter(entry => !entry.ark && !entry.group && entry.online !== false) : [];
      const chatsOf = async (entry) => {
        let chats;
        try { chats = await agentChats(entry); } catch { failedProjects++; return []; }
        return chats.filter(row => row.turns > 0 || row.mark).map(row => ({
          title: row.title, description: entry.twin && entry.project_name ? `${entry.label} · ${entry.project_name}` : entry.label, chat: row.id, agentIn: entry.project, updated_at: row.updated_at, mark: row.mark, face: (size) => sidebar.face(entry, size),
          open: () => entry.program ? api.openAgentChat(entry.name, { project: entry.project }) : openAgentRow(entry, row),
        }));
      };
      // Four at a time: an agent on another computer answers over the network.
      for (let i = 0; i < agents.length; i += 4) groups.push(...await Promise.all(agents.slice(i, i + 4).map(chatsOf)));
      if (generation !== searchGeneration) return;
      // An agent's chat is also one of its folder's chats: only the agent's row opens it as its own.
      const found = groups.flat(), agentsOwn = new Set(found.filter(item => item.agentIn).map(item => `${item.agentIn}/${item.chat}`));
      items = found.filter(item => !item.session || !agentsOwn.has(`${item.project.id}/${item.chat}`)).sort((a, b) => new Date(b.updated_at || 0) - new Date(a.updated_at || 0));
      lastFound = { runtime: searchRuntime, items };
      loadState = "ready";
      paint();
    } catch (error) {
      if (generation !== searchGeneration) return;
      loadState = "error";
      loadError = error.message || "Search is not available";
      paint();
    }
  };
  await loadResults();
}

// The desktop window is an app, not a browser: no reload or print keys, and no browser menu
// except on text, a link or a selection, where it copies and pastes.
function appLike() {
  addEventListener("keydown", (e) => {
    const k = e.key.toLowerCase();
    if (e.key === "F5" || ((e.metaKey || e.ctrlKey) && (k === "r" || k === "p"))) e.preventDefault();
  }, true);
  const contextual = e => {
    if (e.defaultPrevented) return;
    const file = e.target.closest(".file-item");
    const turn = e.target.closest(".turn .user,.turn .agent");
    const viewer = e.target.closest(".fv");
    const scope = file || viewer;
    const by = turn?.matches(".agent") && turn.parentElement.dataset.model;
    const actions = scope ? controlActions(scope.querySelectorAll(file ? "button" : ".fv-tools button:not([hidden]),.wb-bar button:not([hidden])")) : turn ? [by && { heading: by }, { label: "Copy message", run: () => navigator.clipboard.writeText(turn.innerText).catch(error => toast(error.message)) }] : [];
    if (actions.length) contextMenu(e, scope?.querySelector("button") || turn, actions);
  };
  document.addEventListener("keydown", e => { if (e.key === "ContextMenu" || e.shiftKey && e.key === "F10") contextual(e); });
  document.addEventListener("contextmenu", (e) => {
    contextual(e);
    const onText = e.target.closest("input, textarea, [contenteditable], a, .xterm");
    if (!onText && !String(window.getSelection() || "")) e.preventDefault();
  });
}

// ⌘K and ⌘N are also items of the window's menu (`desktop.rs`), so they work while the Browser
// panel's own view has the keyboard (ADR 0044). When the page had the keyboard it acted on the
// key already: a menu key right after the page's own press of it, with no key between, is not
// acted on twice.
const MENU_KEYS = { k: () => void searchChats(), n: () => api.newSession() };
const pressed = { key: "", at: 0 };
addEventListener("keydown", (e) => {
  Object.assign(pressed, e.metaKey || e.ctrlKey ? { key: e.key.toLowerCase(), at: performance.now() } : { key: "", at: 0 });
}, true);

function menuKey(e) {
  const run = Object.hasOwn(MENU_KEYS, e.detail) && MENU_KEYS[e.detail];
  if (!run || (pressed.key === e.detail && performance.now() - pressed.at < 500)) return;
  run();
}

function keys(e) {
  if (e.defaultPrevented) return;
  const mod = e.metaKey || e.ctrlKey;
  const key = e.key.toLowerCase();
  if (mod && Object.hasOwn(MENU_KEYS, key)) {
    e.preventDefault();
    return MENU_KEYS[key]();
  }
  // ⌘1 to ⌘9: the nth agent of the sidebar. In a browser these keys are the browser's tabs.
  if (mod && !e.shiftKey && !e.altKey && /^[1-9]$/.test(e.key) && transport.shell === "desktop") {
    e.preventDefault();
    return sidebar.openNth(Number(e.key) - 1);
  }
  if (mod && e.shiftKey && e.key.toLowerCase() === "f") { e.preventDefault(); return searchChats(); }
  if (mod && e.key === "," && registry.settings.size) { e.preventDefault(); return api.openSettings(); }
  // The built-in panels' keys, unless an app replaced the panel.
  for (const b of BUILTINS) {
    if (b.key(e) && registry.panels.get(b.id)?.builtin) { e.preventDefault(); return api.openPanel(b.id); }
  }
  if (state.view) {
    if (mod && key === "\\") { e.preventDefault(); return pane.toggle(); }
    if (e.key === "Escape") {
      if (pane.isOpen && !document.activeElement?.closest("#pane")) return pane.close();
      return views.get(state.view)?.ctl?.cancel?.();
    }
    if (!mod && typed(e)) views.get(state.view)?.ctl?.focusInput?.();
    if (mod && key === "b") { e.preventDefault(); toggleSidebar(); }
    return;
  }
  if (mod && e.key.toLowerCase() === "b") { e.preventDefault(); return toggleSidebar(); }
  if (mod && e.key.toLowerCase() === "\\") { e.preventDefault(); return pane.toggle(); }
  if (e.key === "Escape") {
    if (!$("#overlay").hidden) return closePalette();
    const pending = [...state.approvals.values()].filter((m) => !m.request?.agent && (!m.session || m.session === state.sessionId)).map((m) => m.id).pop();
    if (pending != null) {
      e.preventDefault();
      document.querySelector(`.approval[data-id="${pending}"]`)?.decide?.("deny");
      return;
    }
    if (state.running) { e.preventDefault(); return api.cancel(); }
    if (pane.isOpen && !document.activeElement?.closest("#pane")) return pane.close();
  }
  // Typing anywhere goes to the composer.
  if (!mod && typed(e)) composer.focus();
}

/// A character typed outside any field. Space on a button or a fold presses it instead.
function typed(e) {
  return e.key.length === 1 && !e.target.closest(e.key === " " ? "button, summary, input, textarea, [contenteditable], .pane, .popover" : "input, textarea, [contenteditable], .pane, .popover");
}

function toggleSidebar() {
  if (appEl.dataset.compact === "true") {
    appEl.dataset.drawer = appEl.dataset.drawer === "open" ? "closed" : "open";
    return;
  }
  appEl.dataset.sidebar = appEl.dataset.sidebar === "open" ? "closed" : "open";
  try { localStorage.setItem("ark-sidebar", appEl.dataset.sidebar); } catch {}
}

/// Too narrow for the sidebar beside the conversation (or, with the pane open, beside both):
/// the sidebar folds into a drawer. The person's own open/closed choice is kept for wider sizes.
function fit() {
  const w = innerWidth;
  const compact = w <= 760 || (w <= 1050 && appEl.dataset.pane === "open" && !pane?.expanded);
  appEl.dataset.compact = String(compact);
  const styles = getComputedStyle(appEl);
  const px = (name) => Number.parseFloat(styles.getPropertyValue(name)) || 0;
  const chrome = compact ? 0 : px("--rail") + (appEl.dataset.sidebar === "closed" ? 0 : px("--project-width"));
  const room = Math.max(320, w - chrome - px("--chat-min"));
  appEl.style.setProperty("--pw-room", `${room}px`);
  let paneWidth = 0;
  if (appEl.dataset.pane === "open" && !pane?.expanded) {
    if (w <= 760) paneWidth = w;
    else {
      const preferred = appEl.hasAttribute("data-sized") ? px("--pw-user") : appEl.dataset.wide === "true" ? 760 : 470;
      paneWidth = Math.min(Math.max(320, preferred), room);
    }
  }
  appEl.style.setProperty("--pw", `${paneWidth}px`);
  if (!compact) delete appEl.dataset.drawer;
}

// ---- boot -------------------------------------------------------------------------------------

async function boot(again = false) {
  feed.booting = true;
  feed.early = [];
  try {
    await bootOnce(again);
  } finally {
    feed.booting = false;
    const early = feed.early;
    feed.early = [];
    for (const m of early) receive(m);
  }
}

/// A device with no session, on a runtime with saved tokens: the code another, signed-in device
/// shows in Settings › Devices signs it in (a phone's Home Screen app cannot open a link).
function signInScreen() {
  appEl.dataset.signedOut = "true";
  fetch("/session", { cache: "no-store" }).then((r) => r.json()).then((s) => {
    if (s?.accent) window.arkTheme.accent(s.accent);
  }, () => {});
  const input = h("input.pair-input", {
    type: "text", inputmode: "text", autocomplete: "one-time-code", autocapitalize: "characters",
    spellcheck: "false", placeholder: "XXXX-XXXX", "aria-label": "Code", maxlength: "12",
  });
  const why = h("p.pair-why", { role: "status" });
  const go = h("button.btn.primary", { type: "submit" }, "Sign in");
  const form = h("form.pair-form", { onsubmit: async (e) => {
    e.preventDefault();
    go.disabled = true;
    why.textContent = "";
    if (await transport.signIn(input.value, deviceName())) return location.reload();
    why.textContent = "That code did not work. Make a new one on the other device.";
    go.disabled = false;
    input.select();
  } }, input, go);
  clear($("#thread")).append(emptyState({ pose: "friendly", title: "Sign in", detail: "Type the code from Settings\u00a0›\u00a0Devices.", children: [form, why] }));
  input.focus();
}

async function bootOnce(again) {
  const connectionEpoch = state.connectionEpoch;
  let hello;
  let detachedRead = null;
  try {
    // The person's time zone: what they schedule "at 9" runs at their 9, wherever ARK runs.
    let tz;
    try { tz = Intl.DateTimeFormat().resolvedOptions().timeZone; } catch {}
    hello = await transport.call("hello", tz ? { tz } : undefined);
    if (detachedWindow) {
      detachedRead = await transport.call("chat_read", { session: detachedSession, model: hello.summary?.model, limit: 30 });
    }
  } catch (e) {
    if (e.signIn) return signInScreen();
    clear($("#thread")).append(emptyState({ line: "Not connected", detail: e.message, status: true, action: { label: "Try again", run: () => location.reload() } }));
    return;
  }
  feed.seq = Math.max(hello.seq || 0, detachedRead?.seq || 0);
  state.ui = hello.ui || {};
  state.runtime = hello.runtime;
  state.fileSnapshots = !!hello.file_snapshots;
  state.taskImages = !!hello.images;
  state.agentChatFiles = !!hello.agent_chat_files;
  state.modelAuto = !!hello.model_auto;
  state.agentCommands = hello.agent_commands || [];
  setFileKinds(hello.file_kinds, hello.kind_nouns);
  state.commands = hello.commands || [];
  composer.commands = state.commands;
  if (state.ui.accent) window.arkTheme.accent(state.ui.accent);
  else window.arkTheme.fitAccent();
  const was = state.summary?.location, summary = detachedRead?.summary || hello.summary;
  applySummary(summary);
  // The host may have moved to another chat since: its own message is older than this read, so
  // it is dropped, and this is where the app hears of it.
  if (again && was && locationKey(was) !== locationKey(summary.location)) dispatchExt("ark:summary", { kind: "summary", summary });
  places.load();
  composer.placeholder = `Ask ${hello.summary.name} anything`;
  if (!again) {
    sidebar.renderExtensions();
    topbar.render();
    // ARK's own Settings sections.
    registerAppearance(window.ark);
    registerUpdates(window.ark);
    registerInstructions(window.ark);
    if (hello.vault) registerVault(window.ark);
    registerGrants(window.ark);
    registerMarketplace(window.ark);
    window.ark.panel({ id: DETAILS, title: "Details", icon: "chat", follows: true, render: (el) => identity.panel(el) });
    registerPlugins(window.ark);
    registerSkills(window.ark);
    registerDevices(window.ark);
    registerComputers(window.ark);
    keepInStep(window.ark);
    // A notification tapped: the item it is about (ADR 0047).
    openItems((id) => {
      const chat = id.startsWith("chat:") ? id.split(":")[1] : null;
      if (chat) return api.openSession(chat);
      waiting.openById(id);
    });
    // The project's board, when the app runs agents.
    registerCalendar(window.ark);
    registerWork();
    registerBoard(window.ark, work);
    boardWaiting((count) => sidebar.setBoardWaiting(count));
  }
  if (detachedWindow) {
    secondaryChats.get(detachedSession)?.dispose();
    secondaryChats.delete(detachedSession);
    await loadSecondary(detachedSession, detachedRead);
    chatLayout = chatLeaf(detachedSession);
    renderWorkspace();
    focusChat(detachedSession, false);
  } else await loadSession();
  state.working = hello.working || [];
  sidebar.setWorking(state.working);
  sidebar.setOnline(state.online && connectionEpoch === state.connectionEpoch);
  state.computerHazard = hello.computer_hazard || null;
  showComputer(hello.computer);
  // Questions are placed again below: the current chat's in the thread, others' in the tray.
  for (const el of document.querySelectorAll("#asks .approval[data-chat]")) el.remove();
  state.approvals.clear();
  if (detachedWindow) for (const approval of hello.approvals || []) {
    if (approval.session !== detachedSession) state.approvals.set(approval.id, approval);
  }
  if (detachedWindow) for (const approval of detachedRead?.approvals || []) {
    state.approvals.set(approval.id, { ...approval, session: detachedSession });
  }
  sidebar.setAttention([...state.approvals.values()]);
  if (!detachedWindow && hello.running) {
    thread.begin(hello.running);
    setRunning(true);
    // Rebuild the running turn from its events so far. Open questions come from
    // `approvals` below, so the replay skips them.
    for (const m of hello.live || []) {
      if (m.kind === "text" || m.kind === "event") onEvent(m);
    }
  } else if (!detachedWindow) setRunning(false);
  if (!detachedWindow) for (const a of hello.approvals || []) onEvent({ kind: "approval", ...a });
  // Another chat changes nothing that waits: `attention` says when something does.
  if (again) waiting.draw();
  else waiting.refresh();
}

/// Every project's agents. `shared` takes the list asked for a moment ago, so that a window that
/// opens asks its runtime once.
let listing = null;
function listAgents(shared = false) {
  if (!shared || !listing || Date.now() - listing.at > 2000) {
    const asked = listing = { at: Date.now(), rows: transport.call("agents", { all: true }) };
    asked.rows.catch(() => { if (listing === asked) listing = null; });
  }
  return listing.rows;
}

/// The person's work across projects, when the app runs agents: Now, Tasks and Notes, over one
/// store. Each is read ahead, so opening one shows it at once.
let work = null;
let lists = null;
let openSection = () => {}, openPlugin = () => {};
let keptRows = () => [];
function registerWork() {
  const loadAgents = () => listAgents(true);
  const scopeFilter = () => sidebar.scopeFilter();
  const store = work = new PlanStore({
    call: (method, params) => transport.call(method, params), runtime: () => state.runtime, loadAgents,
    hidden: () => window.ark.hiddenFolders(), scopeFilter, picked: () => sidebar.picked(), toast,
  });
  const kept = new Kept({ runtime: () => state.runtime, standing: () => {
    // One offered a change shows until that is answered, a plugin's list too.
    const owned = new Set(plugins.store.list().flatMap((p) => Object.values(p.links).map((link) => link.section)));
    return [...sections.list().filter((s) => s.offer || !owned.has(s.section.id)).map((s) => ({ kind: "section", id: s.section.id })), ...plugins.store.list().map((p) => ({ kind: "plugin", id: keyOf(p) }))];
  }, failed: () => toast("Could not save the sidebar preference") });
  const shared = { store, kept, side: new Side(window.ark), hasAgents: hasAgentView };
  registerNow(window.ark, { ...shared, waiting, approvals: () => [...state.approvals.values()], decide });
  registerPlan(window.ark, { ...shared, runtime: () => state.runtime, loadAgents, scopeFilter, agentAt: (element) => sidebar.agentAt(element),
    folder: (project, op, input, place) => transport.call("folder_schedule", { project, op, input, ...(place ? { place } : {}) }) });
  registerNotes(window.ark, shared);
  /// A file is read through the agent's chat that can open its folder (ADR 0124).
  const openDocument = async (row) => {
    let location = { ...currentLocation(), runtime: state.runtime, project: row.project };
    if (row.place) {
      const agent = (await loadAgents().catch(() => [])).find((a) => a.place === row.place && a.project === row.project && a.location);
      if (!agent || agent.online === false) return toast("Its computer does not answer now.");
      location = agent.location;
    }
    api.at({ ...location, session: row.session }).openFile(row.path);
  };
  registerDocuments(window.ark, { ...shared, call: (method, params) => transport.call(method, params), loadAgents, hidden: () => window.ark.hiddenFolders(), open: openDocument });
  const sections = lists = new SectionStore({ call: (method, params) => transport.call(method, params), loadAgents, runtime: () => state.runtime, hidden: () => window.ark.hiddenFolders() });
  registerSections(window.ark, sections, kept);
  const plugins = registerPluginViews(window.ark, { sections, kept, call: (method, params) => transport.call(method, params), agents: () => listAgents(true) });
  openPlugin = plugins.open;
  window.ark.addPlugin = plugins.add;
  window.ark.keepsView = (id) => kept.shown({ kind: "view", id });
  window.ark.keepView = (id) => { if (!window.ark.keepsView(id) && !kept.show({ kind: "view", id }, true)) kept.failed(); };
  keptRows = () => keptItems(kept, {
    sections: () => sections.list(), plugin: (key) => { const p = plugins.store.find(key); return p && { name: p.name, icon: glyph(p) }; }, note: (id) => store.notes().find((n) => n.id === id),
    view: (id) => registry.views.get(id),
    open: { view: ({ id }) => fromSidebar(id), section: ({ id }) => fromSidebar(`${SECTION}${id}`), plugin: ({ id }) => fromSidebar(`${PLUGIN}${id}`), note: ({ id }) => fromSidebar("notes", { note: id }), file: (row) => void openDocument(row) },
  });
  for (const from of [kept, store, sections, plugins.store]) from.on(() => sidebar.drawKept());
  openSection = async (id) => {
    if (!sections.find(id)) await sections.refresh();
    if (sections.find(id)) void showView(`${SECTION}${id}`); else toast("That list is not here any more.");
  };
  waiting.inNow = hasAgentView;
  const count = () => {
    const asked = state.approvals.size + waiting.questions.length + store.items(true).filter((w) => w.status === "ask" && !w.question).length;
    sidebar.countRow("now", asked + waiting.items.length, asked > 0);
  };
  store.on(count);
  waiting.on(count);
  waiting.on(() => sidebar.draw());
  for (const name of ["ark:approval", "ark:approval_closed"]) window.ark.on(name, () => queueMicrotask(count));
  document.addEventListener("ark:scope", count);
  window.ark.on("ark:orch", (m) => { sections.heard(m); if (m.ref) return; if (hasAgentView()) store.heard(m); });
  for (const name of ["ark:orch_lagged", "ark:connected", "ark:linked"]) window.ark.on(name, () => { void sections.refresh(); if (hasAgentView()) void store.refresh(); });
  store.recall();
  sections.recall();
  count();
  (window.requestIdleCallback || ((run) => setTimeout(run, 400)))(() => { void sections.refresh(); if (hasAgentView()) void store.refresh(); });
}

/// The rail's Chats: the list comes back, with the chat that was last on screen beside it.
function showChats() {
  if (appEl.dataset.compact !== "true" && appEl.dataset.sidebar === "closed") toggleSidebar();
  if (state.chatView && registry.views.has(state.chatView)) void showView(state.chatView);
  else void goBack();
}

/// Opens a view from the sidebar, which a small window draws over it.
function fromSidebar(id, params) {
  if (appEl.dataset.compact === "true") appEl.dataset.drawer = "closed";
  void showView(id, params);
}

async function start() {
  await extensionsReady();
  drawNothing();
  hydrateIcons();
  for (const [id, name] of [["reveal-sidebar", "sidebar"], ["toggle-pane", "pane"], ["close-pane", "x"]]) $(`#${id}`).append(icon(name));
  appEl.dataset.tabs = "0";
  try {
    const s = localStorage.getItem("ark-sidebar");
    if (s) appEl.dataset.sidebar = s;
  } catch {}
  appEl.dataset.shell = transport.shell;
  appEl.dataset.os = os;
  appEl.dataset.window = detachedWindow ? "detached" : "main";
  relabel(document.body);
  if (transport.shell === "desktop") appLike();
  // Open chats and splits saved before ADR 0150.
  try {
    for (const key of Object.keys(localStorage)) if (/^ark-(open-chats|chat-layout)(:|$)/.test(key)) localStorage.removeItem(key);
  } catch (error) { console.error(error); }
  const primaryElements = createChatSurface({ kind: "primary" });
  primarySurface = primaryElements.surface;
  const workspace = h("div.chat-workspace", { id: "chat-workspace" }, primarySurface);
  $("#stage").before(workspace);
  thread = new Thread($("#thread"), $("#scroller"), api);
  composer = new Composer(api, { ...primaryElements, captureDraft, chat: () => {
    const at = state.summary?.location;
    return at?.session ? { id: locationKey(at), runtime: at.runtime, project: at.project } : null;
  } });
  places = new Places(api);
  acceptDrops(api, captureDraft, $(".main"), {
    accepts: () => !state.view || !!views.get(state.view)?.ctl?.captureUploadOrigin,
    captureOrigin: () => {
      if (firstShows()) return first.captureOrigin();
      if (state.view) return views.get(state.view)?.ctl?.captureUploadOrigin?.();
      const target = api.at(currentLocation());
      return { uploadApi: target, appendDraft: captureDraft(target.location), attachImages: true };
    },
  });
  sidebar = new Sidebar(api, {
    runtime: () => state.runtime,
    hasAgents: hasAgentView,
    loadAgents: () => listAgents(),
    loadGroups: () => groupView() ? transport.call("groups") : Promise.resolve([]),
    assistant: () => registry.newAgent?.assistant !== false,
    arkName,
    arkFace,
    arkFaceKey: () => state.ui.logo || "",
    open: (entry) => underway(() => openEntry(entry)),
    chats: (entry) => entry.ark ? arkChats() : agentChats(entry),
    chatInView: () => state.agent ? chatIdentity()?.agent?.conversation : state.sessionId,
    newChat: () => api.newSession(),
    newAgent: () => newAgent(),
    newProject: async (anchor) => {
      const path = await askFolder(anchor, "New project");
      if (!path || !await api.addProject({ path })) return null;
      const made = (await transport.call("projects").catch(() => [])).find(project => project.current);
      // A project is its folder; a new agent there goes into this top folder.
      return made ? { id: made.workspace || made.id, name: made.name, project: made.id, fresh: true } : null;
    },
    unread: () => { if (!going) nothingCame(true); },
    settled: (entries) => { besideHost()?.prune(besideDeps.rows()); void agentsSettled(entries); },
    toast,
    newChatWith,
    history: (entry) => openHistory(entry),
    openView: fromSidebar,
    showChats,
    unseen: () => waiting?.items || [],
    kept: () => keptRows(),
  });
  sidebarGrip(appEl, $("#sidebar-grip"), toggleSidebar, toast);
  besideDrag($(".main"), besideDeps.rows, agentKey, () => (registry.views.get(state.view)?.agentConversation ? views.get(state.view)?.ctl : null));
  waiting = new Waiting(api, transport, () => state.sessionId, popover);
  topbar = new Topbar(api, sidebar);
  identity = new Identity(api, chatIdentity, recentMenu);
  pane = new Pane(appEl, api, { conversation: () => {
    const entry = state.view && views.get(state.view);
    const liveConversation = entry?.ctl?.conversation?.();
    const location = currentLocation();
    if (rememberedConversation && (rememberedConversation.location?.runtime !== location.runtime || rememberedConversation.location?.project !== location.project || !rememberedConversation.surface?.isConnected)) rememberedConversation = null;
    const supplied = liveConversation || (registry.views.get(state.view)?.workspace ? rememberedConversation : null);
    const surface = supplied?.surface || secondaryChats.get(activeSession)?.elements.surface || primarySurface;
    return {
      surface, title: supplied?.title || activeSummary()?.session?.title || "Chat",
      location: supplied?.location || activeSummary()?.location, focus: supplied?.focus, attention: supplied?.attention || document.getElementById("asks"),
      mount: root => acceptDrops(api, captureDraft, root, {
        accepts: () => !state.view || !!views.get(state.view)?.ctl?.captureUploadOrigin,
        captureOrigin: () => state.view ? views.get(state.view)?.ctl?.captureUploadOrigin?.()
          : { uploadApi: api.at(currentLocation()), appendDraft: captureDraft(currentLocation()), attachImages: true },
      }),
    };
  } });
  fit();
  addEventListener("resize", fit);
  new MutationObserver(fit).observe(appEl, { attributes: true, attributeFilter: ["data-pane"] });
  // The drawer closes once something in it is picked, or on a click outside it.
  document.addEventListener("click", (e) => {
    if (appEl.dataset.drawer !== "open") return;
    const inside = e.target.closest(".sidebar");
    if (e.target.closest("#reveal-sidebar")) return;
    // These change what the drawer lists, so it stays open.
    if (e.target.closest(".agents-retry, #rail-chats, #rail-more")) return;
    if (!inside || e.target.closest("button, a")) appEl.dataset.drawer = "closed";
  });
  $("#search-chats").addEventListener("click", () => searchChats());
  $("#reveal-sidebar").addEventListener("click", toggleSidebar);
  $("#toggle-pane").addEventListener("click", () => pane.toggle());
  $("#ctx-ring").addEventListener("click", () => runCommand("/context"));
  document.addEventListener("keydown", keys);
  addEventListener("ark:menu-key", menuKey);
  transport.subscribe(receive);
  // Prove the page graph and first usable shell before waiting on runtime or store data. A slow
  // runtime is not evidence that a downloaded interface is broken.
  requestAnimationFrame(() => {
    void transport.pageUpdates?.ready(document.documentElement.dataset.arkAssets || "embedded").then((outcome) => {
      if (["applied", "rolled_back"].includes(outcome?.state)) {
        const key = `ark-page-update-outcome:${outcome.state}:${outcome.failed || outcome.current}`;
        if (sessionStorage.getItem(key) !== "shown") {
          sessionStorage.setItem(key, "shown");
          toast(outcome.state === "applied" ? "Interface update applied" : "The previous interface was restored");
        }
      }
    }).catch(() => {});
  });
  await boot();
  activeSession = state.sessionId;
  for (const surface of document.querySelectorAll(".chat-surface")) surface.dataset.active = String(surface.dataset.session === state.sessionId);
  try {
    const path = fileRecovery(currentLocation());
    if (path) api.openFile(path, { recover: true });
  } catch {}
  composer.input.addEventListener("input", () => saveDraft());
  (secondaryChats.get(activeSession)?.composer || composer).focus();
  requestAnimationFrame(() => appEl.classList.add("ready"));
}

// App scripts are modules too and run after this one; start once they have registered.
if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start);
else start();
