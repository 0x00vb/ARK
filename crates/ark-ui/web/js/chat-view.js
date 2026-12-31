// A conversation an app draws from its own records, with the chat's own view: the same turns,
// work blocks, prose and composer as a chat, so the two cannot look different (ADR 0076).
//
// `turns` take the shape of `chat_read`'s transcript, plus what a run that is not this chat's
// own may need: `key` (stable per turn, so only a changed turn redraws), `note` (a line under
// the person's message), `working: { label, since }` (still going, since a time in ms),
// `status` (a muted line for a run that waits), `after` (an app's node under the reply) and
// `author` (`{ name, avatar(size) }`: who wrote the reply, when several write in one view).
// Two fields change in place, without drawing the turn again: `streaming` (the text being
// written now) and `approvals` (questions the run waits on, as `ark:approval` brought them). A
// question drawn here is not also in the page's tray over the composer.
// `call(key, id)` loads a tool call's detail so its row opens; `stop()` is the chat's Stop.
// `agent()` is `{ name, chat, program?, model? }` for a chat with an agent, or null: `chat` is
// `"first"`, `"new"` or `{ id }`, and `model()` opens the app's model picker. It gives the
// composer the `/` commands of an agent's chat. A report they answer with is drawn in the thread.
// `exchanges` (ADR 0119) is `{ project, agent, session?, name?, look? }`, or a function returning
// it, or null, read at each use: a view that switches agent and chat gives the new one and calls
// `refreshExchanges()`. The turns whose key is `task:<id>` get a quiet line when that task reached
// other agents, and the line opens what they said over this surface. The lines come from the
// window call `exchange_lines`. Null: no lines and no calls.

import { Thread, takeKeys } from "./conversation.js";
import { Composer } from "./composer.js";
import { createChatSurface } from "./chat-surface.js";
import { exchangeLine, exchangeView } from "./exchange.js";
import { copyLine } from "./agent-copy.js";
import { h } from "./dom.js";

const NEAR_END = 80;
const PART_SAID = { working: "Working", needs_you: "Needs you", done: "Done", failed: "Failed", stopped: "Stopped" };

/// Sent on the window when a view drew or took away a question's card. A question a view shows
/// has no second card in the tray over the composer: one question, one card.
export const PLACED = "ark:questions-placed";

/// Chat views that are on screen, each with its composer's box. The page's tray of questions
/// and failures is drawn over the view; it sits above the tallest composer, never over it.
const docks = new Set();
/// How to write in the composer of a chat, by its element.
const writers = new WeakMap();
/// What writes in the chat that `node` is in, unsent. Null outside a chat view.
export function writerAt(node) {
  for (let at = node; at; at = at.parentElement) if (writers.has(at)) return writers.get(at);
  return null;
}
function reserveDocks() {
  let top = 0;
  for (const dock of docks) {
    if (!dock.isConnected) { docks.delete(dock); continue; }
    const box = dock.getBoundingClientRect();
    if (box.height > 0) top = Math.max(top, innerHeight - box.top + 8);
  }
  document.documentElement.style.setProperty("--view-dock", `${Math.round(top)}px`);
}
addEventListener("resize", reserveDocks);

export function chatView(el, base, { submit, stop, call, placeholder = "", model = null, files = null, location = null, fileLocation = null, exchanges = null, chat = null, agent = null } = {}) {
  if (typeof submit !== "function") throw new Error("ark.chatView needs `submit`");
  const api = Object.create(base);
  // A location of this chat's own: same computer and project as the window, its own session.
  const own = (get) => {
    const next = get(), origin = base.location || base.summary?.()?.location;
    if (!next || next.runtime !== origin?.runtime || next.project !== origin?.project) throw Error("The conversation belongs to another project or computer");
    return {...next};
  };
  if (location) Object.defineProperty(api, "location", {get: () => own(location)});
  // Where this chat's files are (an agent's chat names its folder): they are read, listed,
  // uploaded and opened there, not at the window's location. Other calls keep the window's.
  const fileCall = (method) => method === "files" || method === "artifact" || method.startsWith("file_") || method.startsWith("upload_");
  if (fileLocation) {
    api.call = (method, params) => (fileCall(method) ? base.at(own(fileLocation)) : base).call(method, params);
    api.openFile = (path, params) => base.at(own(fileLocation)).openFile(path, params);
    if (base.openSide) api.openSide = (...tab) => base.at(own(fileLocation)).openSide(...tab);
    // A base without it (an older page) leaves the chat's documents to the side pane.
    if (base.mountFile) api.mountFile = (el, path, params) => base.at(own(fileLocation)).mountFile(el, path, params);
  }
  let submitDisabled = false;
  let unavailable = false;
  // `/new` and `/history [words]` mean the same in every conversation: the window acts on them.
  const shared = (text) => {
    const line = String(text || "").trim();
    if (line === "/new" && base.newSession) { void base.newSession(); return true; }
    const history = /^\/history(?:\s+([\s\S]*))?$/.exec(line);
    if (history && base.history) { void base.history((history[1] || "").trim()); return true; }
    return false;
  };
  /// The `/` list now: what means something for this agent's chat as it is.
  const commands = () => {
    const of = agent?.();
    if (!of) return [];
    return (base.agentCommands?.() || []).filter((c) => (!of.program || c.program)
      && (c.name !== "stop" || running) && (c.name !== "model" || of.model));
  };
  /// Runs `text` when it is a command of this chat; anything else is a message for the agent.
  const command = (text) => {
    const found = /^\/(\S+)(?:\s+([\s\S]*))?$/.exec(String(text || "").trim());
    const word = found?.[1].toLowerCase();
    const row = found && commands().find((c) => c.name === word || c.aliases.includes(word));
    // Only the search of earlier chats takes words.
    if (!row || (found[2] && row.name !== "resume")) return false;
    if (row.run) void run(text, row.run);
    else if (row.name === "new") void base.newSession();
    else if (row.name === "resume") void base.history(found[2]?.trim() || "");
    else if (row.name === "model") agent().model();
    else if (row.name === "stop") void stop();
    return true;
  };
  /// Another conversation is in the view since a command was sent: its reply is not drawn there.
  let shown = 0;
  async function run(line, name) {
    const of = agent(), asked = shown;
    const at = location ? base.at({ ...location() }) : base;
    try {
      const reply = await at.call("agent_command", { agent: of.name, chat: of.chat, command: name });
      if (!disposed && asked === shown) thread.report(line, reply);
    } catch (error) {
      base.toast(error.message);
    }
  }
  // `{ images, named }` is the composer's: the pictures sent with the text (`files.captureOrigin`
  // with `attachImages`), and whether the text is only their file names. A message that is not
  // taken now puts them back.
  const keep = (text, options) => {
    options?.context?.kept();
    if (!options?.named) composer.set(text);
    if (options?.images?.length) composer.addImages(options.images);
  };
  api.submit = (text, options) => {
    if (command(text) || (!agent?.() && shared(text))) return options?.context?.kept();
    if (submitDisabled) return keep(text, options);
    // The person's own message is always in sight, wherever they were reading.
    thread.scroll(true);
    return submit(text, options);
  };
  api.send = api.submit;
  api.steer = (text) => api.submit(text);
  api.cancel = () => {};
  // A report's command is offered in the composer, never run on the window's own chat.
  api.command = (line) => composer.set(line.trim());
  let running = false;

  const elements = createChatSurface({ kind: "chat-view", capabilities: { model: !!model, files: !!files } });
  const { surface, scroller, threadEl: root, input, send, form, queue, actions } = elements;
  api.openModels = () => elements.model?.click();
  docks.add(elements.dock);
  writers.set(el, (text) => {
    const now = input.value.trimEnd();
    composer.set(now ? `${now}\n\n${text}` : text);
    composer.focus();
  });
  const dockWatch = new ResizeObserver(reserveDocks);
  dockWatch.observe(elements.dock);
  input.placeholder = placeholder;
  el.append(surface);

  const inspect = typeof call === "function" ? (turn, row) => call(turn.key, row.dataset.call, Number(row.dataset.n)) : false;
  const thread = new Thread(root, scroller, api, { inspect });
  const composer = new Composer(api, { ...elements, modelOpen: model?.open, captureOrigin: files?.captureOrigin, chat, runsPicked: true });
  Object.defineProperty(composer, "commands", { get: commands });
  composer.placeholder = placeholder;
  let views = new Map();
  let drawn = false;
  /// A question was drawn or taken away since the page was told: the tray draws only the
  /// questions no view shows.
  let placed = false;
  const tellTray = () => {
    if (!placed) return;
    placed = false;
    dispatchEvent(new Event(PLACED));
  };
  /// Questions this view has drawn, and those answered here (they stay answered when drawn again).
  const seen = new Set();
  const decided = new Set();
  /// Questions that take the keys: "first" until the frame after they come, "held" while their card
  /// has them, "carry" when a turn drawn again took away the card that had them. The keys follow to
  /// the new card, until the question is answered or the person puts them somewhere else.
  const keys = new Map();

  // The chat's Stop: the send button while the run goes on and nothing is typed. Typed text
  // still goes to `submit`; there is no queue.
  const label = () => {
    const stopping = running && !input.value.trim() && !composer.hasChips();
    send.setAttribute("aria-label", stopping ? "Stop" : "Send");
    send.disabled = unavailable || (!stopping && (submitDisabled || form.dataset.empty !== "false"));
  };
  new MutationObserver(label).observe(form, { attributes: true, attributeFilter: ["data-empty"] });
  send.addEventListener("click", (e) => {
    if (!running || input.value.trim() || composer.hasChips()) return;
    e.preventDefault();
    stop();
  });

  function signature(turn) {
    const { after, streaming, approvals, ...rest } = turn;
    return JSON.stringify(rest) + (after ? after.outerHTML : "");
  }

  function decide(id, decision) {
    decided.add(String(id));
    keys.delete(String(id));
    Promise.resolve(base.call("approve", { id, decision })).catch((e) => {
      // Not answered: the card takes an answer again.
      decided.delete(String(id));
      for (const card of surface.querySelectorAll(`.approval[data-id="${CSS.escape(String(id))}"]`)) card.restore?.();
      base.toast(e.message);
    });
  }

  /// The text being written grows where it is; the questions the run waits on come and go.
  function sync(entry, turn) {
    const text = turn.streaming || "";
    if (text.length > entry.streamed.length) entry.view.stream(text.slice(entry.streamed.length));
    entry.streamed = text;
    const want = new Map((turn.approvals || []).map((m) => [String(m.id), m]));
    for (const card of entry.view.agent.querySelectorAll(":scope > .approval")) {
      if (want.has(card.dataset.id) || card.dataset.saved != null) continue;
      card.remove();
      keys.delete(card.dataset.id);
      placed = true;
    }
    for (const [id, msg] of want) {
      if (entry.view.agent.querySelector(`:scope > .approval[data-id="${CSS.escape(id)}"]`)) continue;
      // A new question takes the focus only from inside this view, as the chat's own does, and
      // not from a message being typed, so a key meant for it cannot answer.
      if (!seen.has(id) && waitsForKeys()) keys.set(id, "first");
      seen.add(id);
      const card = entry.view.approval(msg, decide, { focus: false });
      placed = true;
      if (decided.has(id)) {
        card.classList.add("decided");
        for (const b of card.querySelectorAll("button")) b.disabled = true;
      }
    }
  }

  /// A turn drawn again keeps the tool rows the person opened.
  function carry(from, to) {
    if (from.unfolded) {
      to.unfolded = true;
      to.foldSteps();
    }
    // A Vault card moves with its turn: what is typed in it stays, and so does "Saved".
    for (const card of from.agent.querySelectorAll(":scope > .vault-card")) {
      const at = document.activeElement;
      if (card.contains(at)) requestAnimationFrame(() => at.focus({ preventScroll: true }));
      to.agent.append(card);
    }
    for (const row of from.el.querySelectorAll('.act[data-expanded="true"]')) {
      const more = row.querySelector(":scope > .act-more");
      const same = [...to.el.querySelectorAll(".act[data-call]")].find((r) => r.dataset.call && r.dataset.call === row.dataset.call);
      if (!more || !same || same.querySelector(".act-more")) continue;
      same.append(more);
      same.dataset.expanded = "true";
      const block = same.closest(".work");
      if (block) block.dataset.open = "true";
    }
  }

  function drop(entry) {
    entry.view.stop();
    entry.view.el.remove();
    placed = true;
  }

  function render(turns, { greet = "" } = {}) {
    const stick = thread.stick;
    // The turn in view, by key: it may be drawn again below, and must keep its place.
    const anchor = [...views].find(([, entry]) => entry.view.el.offsetTop + entry.view.el.offsetHeight >= scroller.scrollTop);
    const anchorOffset = anchor ? anchor[1].view.el.offsetTop - scroller.scrollTop : 0;
    if (!turns.length) {
      for (const entry of views.values()) drop(entry);
      views = new Map();
      // A command's report stays in a chat that has no message yet.
      if (!root.querySelector(":scope > .sysmsg") && root.querySelector(".greeting")?.dataset.key !== String(greet)) thread.greet(greet);
      drawn = true;
      tellTray();
      return;
    }
    thread.dropWelcome();
    const next = new Map();
    let before = null;
    for (const [i, turn] of turns.entries()) {
      const key = turn.key ?? String(i);
      const sig = signature(turn);
      let entry = views.get(key);
      // Text that is not the drawn text continued (taken back, say) draws the turn again.
      if (!entry || entry.sig !== sig || !(turn.streaming || "").startsWith(entry.streamed)) {
        const view = thread.storedTurnView({ ...turn, key });
        // A turn that arrives after the first draw comes in the way a chat's new turn does.
        if (drawn && !entry) view.el.classList.remove("stored");
        if (entry) {
          const holder = document.activeElement?.closest?.(".approval[data-id]");
          if (holder && entry.view.el.contains(holder) && keys.has(holder.dataset.id)) keys.set(holder.dataset.id, "carry");
          carry(entry.view, view);
          entry.view.stop();
          entry.view.el.replaceWith(view.el);
        }
        entry = { sig, view, streamed: "" };
      }
      sync(entry, turn);
      const node = entry.view.el;
      // A command's report stays after the turn it followed.
      let at = before ? before.nextSibling : root.firstChild;
      while (at?.classList.contains("sysmsg")) at = at.nextSibling;
      if (at !== node) root.insertBefore(node, at);
      before = node;
      next.set(key, entry);
    }
    for (const [key, entry] of views) if (!next.has(key)) drop(entry);
    views = next;
    drawn = true;
    decorate();
    settleKeys();
    tellTray();
    const kept = anchor && views.get(anchor[0])?.view.el;
    if (stick) thread.scroll(true);
    else if (kept) scroller.scrollTop = kept.offsetTop - anchorOffset;
  }

  /// Nothing else has the keys: the page, the thread or an empty composer (not the reader, a menu
  /// or text being typed).
  function waitsForKeys() {
    const at = document.activeElement;
    if (input.value.trim()) return false;
    return !at || at === document.body || at === input || root.contains(at);
  }

  /// After a draw, each question that takes the keys has them on its card on screen. One whose card
  /// was made again while it had them gets them back at once, in the same draw, so nothing the
  /// person does can come between. A new one takes them in the frame after it came (on the card
  /// drawn last, if its turn was drawn again meanwhile), only if nothing else has them then.
  function settleKeys() {
    for (const [id, state] of keys) {
      if (state !== "carry") continue;
      const card = root.querySelector(`.approval[data-id="${CSS.escape(id)}"]`);
      if (card) takeKeys(card);
      if (card?.contains(document.activeElement)) keys.set(id, "held");
      else keys.delete(id);
    }
    if (![...keys.values()].includes("first")) return;
    requestAnimationFrame(() => {
      for (const [id, state] of keys) {
        if (state !== "first") continue;
        const card = root.querySelector(`.approval[data-id="${CSS.escape(id)}"]`);
        if (card && !card.contains(document.activeElement) && waitsForKeys()) takeKeys(card);
        if (card?.contains(document.activeElement)) keys.set(id, "held");
        else keys.delete(id);
      }
    });
  }

  /// Another conversation in the same view: nothing carries over, and its turns do not rise in.
  function reset() {
    shown++;
    for (const entry of views.values()) drop(entry);
    views = new Map();
    keys.clear();
    thread.clear();
    thread.stick = true;
    drawn = false;
    tellTray();
  }

  // ---- what agents said to each other ------------------------------------------------------
  const LINES_EVERY = 1000;
  let lines = new Map();
  // The parts this chat last split its work into.
  let parts = [];
  let drawnLines = new Map();
  let reads = 0;
  let open = null;
  let timer = 0;
  let disposed = false;

  const target = () => (typeof exchanges === "function" ? exchanges() : exchanges) || null;

  function decorate() {
    if (!exchanges) return;
    for (const [turnKey, entry] of views) {
      const turn = String(turnKey).startsWith("task:") ? String(turnKey).slice(5) : null;
      const line = turn && lines.get(turn);
      drawParts(entry.view.el, parts.filter((part) => part.turn === turn));
      const there = entry.view.el.querySelector(":scope > .xline");
      const sig = line ? JSON.stringify([line.label, line.count, line.failed]) : "";
      if (!line) { there?.remove(); continue; }
      if (there && there.dataset.sig === sig) continue;
      there?.remove();
      // The first read draws without motion; a line that comes with a later read fades in.
      const button = exchangeLine(line, (row, opener) => show(row, opener), { fresh: reads > 1 && !drawnLines.has(turn) });
      button.dataset.sig = sig;
      entry.view.el.append(button);
      drawnLines.set(turn, sig);
      if (thread.stick) thread.scroll();
    }
  }

  /// One line per part under the turn that made them; a click opens the part's chat.
  function drawParts(el, list) {
    const there = el.querySelector(":scope > .xparts");
    const sig = list.length ? JSON.stringify(list.map((part) => [part.id, part.title, part.state])) : "";
    if ((there?.dataset.sig || "") === sig) return;
    // A line in use keeps the focus when its state changes.
    const focused = there?.contains(document.activeElement) ? document.activeElement.dataset.part : null;
    there?.remove();
    if (!list.length) return;
    const box = h("div.xparts", list.map((part) => {
      const line = { turn: part.turn, label: `${part.title} · ${PART_SAID[part.state]}` };
      const button = exchangeLine(line, () => {
        const t = target();
        // On another computer the project's id is that computer's, and the window is on it.
        if (t) base.openAgentChat?.(t.agent, { ...(base.remoteResource ? {} : { project: t.project }), conversation: part.id });
      });
      button.classList.add("xpart");
      button.dataset.part = part.id;
      return button;
    }));
    box.dataset.sig = sig;
    el.append(box);
    if (focused) box.querySelector(`[data-part="${CSS.escape(focused)}"]`)?.focus({ preventScroll: true });
    if (thread.stick) thread.scroll();
  }

  async function loadLines() {
    const t = target();
    if (!exchanges || disposed || !t) return;
    let rows, chats;
    try {
      [rows, chats] = await Promise.all([
        // A chat on another computer: its agents' exchanges are kept there, out of this call's reach.
        base.remoteResource ? [] : base.call("exchange_lines", { project: t.project, agent: t.agent, session: t.session || "" }),
        // A new chat has no parts yet.
        // This call goes where the chat is, so its parts are read on that computer.
        t.session ? base.call("agent_conversations", { project: t.project, agent: t.agent }) : [],
      ]);
    } catch (error) {
      console.warn("ark: could not read what agents said to each other", error);
      return;
    }
    // The app switched to another chat while this was read: that chat reads for itself.
    const now = target();
    if (disposed || !now || now.project !== t.project || now.agent !== t.agent || (now.session || "") !== (t.session || "")) return;
    reads++;
    lines = new Map(rows.map((row) => [row.turn, row]));
    parts = (Array.isArray(chats) && chats.find((chat) => chat.id === t.session)?.parts) || [];
    decorate();
  }

  // The agent's own copy of the folder, over the composer.
  // The copy is asked of the project, so its view is the window's own, not the folder's.
  const copy = exchanges && base.openSide ? copyLine(base, { target, write: (text) => writers.get(el)(text) }) : null;
  if (copy) elements.dock.prepend(copy.el);

  function scheduleLines() {
    if (!exchanges || document.hidden) return;
    copy?.later();
    if (timer) return;
    timer = setTimeout(() => {
      timer = 0;
      const t = target();
      if (open?.open && (!t || t.agent !== open.agent || t.project !== open.project)) open.close();
      void loadLines();
      open?.refresh();
    }, LINES_EVERY);
  }
  const stopListening = exchanges ? base.on?.("ark:orch", scheduleLines) : null;

  /// The app switched agent or chat (or has none now): the lines of the one before go, the new
  /// one's are read, and an open view of the old one closes.
  function refreshExchanges() {
    open?.close();
    lines = new Map();
    parts = [];
    drawnLines = new Map();
    reads = 0;
    decorate();
    void copy?.reset();
    return loadLines();
  }

  function show(line, opener) {
    const d = target();
    if (open?.open || !d) return;
    const self = { agent: d.agent, name: d.name || d.agent, look: d.look || "" };
    const others = line.with;
    const people = { first: self, others };
    const read = async () => {
      const t = target();
      if (!t || t.agent !== d.agent || t.project !== d.project) return { first: people.first, messages: [] };
      const talks = await Promise.all(others.map((o) => base.call("exchange_talk", { project: t.project, a: t.agent, b: o.agent })));
      return { first: talks[0].with[0], messages: talks.flatMap((t, i) => t.messages.map((m) => ({ ...m, peer: others[i].agent }))).sort((a, b) => a.at_ms - b.at_ms) };
    };
    open = exchangeView({
      surface,
      people,
      agent: d.agent,
      project: d.project,
      read,
      sink: (error) => console.warn("ark: could not read an exchange", error),
      onClose: () => {
        open = null;
        const again = surface.querySelector(`.xline:not(.xpart)[data-turn="${CSS.escape(line.turn)}"]`) || opener;
        if (again?.isConnected) again.focus({ preventScroll: true });
      },
    });
  }

  if (exchanges) void loadLines();
  void copy?.refresh();

  return {
    render,
    reset,
    input,
    actions,
    uploads: elements.uploads,
    /// The pictures of the composer: `{ path, name, url? }` in, out as `stashImages` takes them.
    addImages: (items) => composer.addImages(items),
    stashImages: () => composer.stashImages(),
    restoreImages: (kept) => composer.restoreImages(kept),
    addLine: (text, options) => {
      composer.addLine(text, options);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    },
    refreshExchanges,
    focus: () => composer.focus(),
    set: (text) => composer.set(text),
    /// What the composer says while empty, whether it takes a message now, and whether the
    /// run goes on (with `stop`, the send button is Stop while nothing is typed).
    setComposer({ placeholder: words, disabled, running: on, modelLabel, modelDisabled, modelMissing, submitDisabled: blocked } = {}) {
      if (elements.model) {
        if (modelLabel != null) elements.model.textContent = modelLabel;
        if (modelDisabled != null) elements.model.disabled = !!modelDisabled;
        if (modelMissing != null) elements.model.dataset.missing = String(!!modelMissing);
      }
      if (on != null) {
        running = !!on && typeof stop === "function";
        form.dataset.running = String(running);
        label();
      }
      if (words != null) {
        composer.placeholder = words;
        input.placeholder = words;
      }
      composer.paintChips();
      if (blocked != null) submitDisabled = !!blocked;
      if (disabled != null) unavailable = !!disabled;
      label();
      if (disabled != null) {
        input.disabled = !!disabled;
        if (elements.attach) elements.attach.disabled = !!disabled;
        form.dataset.unavailable = String(!!disabled);
      }
    },
    dispose() {
      disposed = true;
      clearTimeout(timer);
      copy?.dispose();
      stopListening?.();
      open?.close();
      for (const entry of views.values()) entry.view.stop();
      views = new Map();
      thread.dispose();
      composer.dispose();
      dockWatch.disconnect();
      elements.release();
      surface.remove();
      reserveDocks();
      placed = true;
      tellTray();
    },
  };
}
