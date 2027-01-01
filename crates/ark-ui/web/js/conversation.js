// The conversation: user messages, what the agent is doing, and its answers.
//
// Activity comes from ark-interact already described (`activity.label` etc.); this file only
// decides layout. Consecutive activity forms a work block that stays open while the agent
// works and folds into one line when the turn ends. A tool row opens on click to show the
// call: arguments, result, duration, approval, and what it added to the model's context.

import { h, icon, clear, clip, duration, tokens, esc, touch, agentFace } from "./dom.js";
import { turnStart, turnNext, turnPhase, isAnswered } from "./turn-state.js";
import { vaultCard } from "./vault.js";
import { markdown } from "./md.js";
import { keepNodes, patchHtml, patchNodes } from "./patch.js";
import { renderReport } from "./report.js";
import { registry } from "./ext.js";
import { kindOf, kindNoun, KIND_ICON, shownName } from "./file.js";
import { greetingFor } from "./greeting.js";
import { plainFailure } from "./failure.js";
import { thumb, baseName } from "./thumbs.js";
import { changesView, deliverable, leftAt, restorer } from "./turn-changes.js";
import { Reader, readable } from "./reader.js";
import { setFileLinkMark } from "./md.js";

// A link to a document the reader opens carries the document mark before its words.
setFileLinkMark((path) => (readable(path) ? icon("doc").outerHTML : ""));

const GREETING_DELAY = 1000;
/// Up to this many files, images aside, a turn shows links in place of cards.
const FEW_FILES = 3;
/// Chats whose line was already typed in this window.
const greeted = new Set();


const TOOLISH = new Set(["tool", "retrieval", "reuse", "capability", "present", "plan", "state", "note", "steered", "warning", "stopped"]);

/// A block's one line: the first step that failed, was denied or was refused, else a step an app
/// shows for the person to review (its `toolRenderer`), at once while the turn runs and after
/// it. Work that went right has no line, and a turn that ended with an answer got past what
/// failed: only what was denied or refused keeps a line then.
function problemLine(block, answered = false) {
  if (!block) return;
  const failed = answered ? "" : '.act[data-status="failed"], ';
  // An interruption is never only a step; a stop the person pressed is, once answered.
  const problem = block.querySelector(`${failed}.act[data-status="denied"], .act[data-status="refused"], .act[data-kind="stopped"]:not([data-label="Stopped."])`)
    || block.querySelector(".act[data-review]");
  block.querySelector(".work-summary").textContent = problem ? clip(problem.dataset.label || "", 60) : "";
  if (problem) block.dataset.summary = "";
  else delete block.dataset.summary;
}

export class Thread {
  /// `inspect: false` for turns with no call to open: their tool rows do not open. A function
  /// `(turn, row)` loads a row's call instead of the chat's `call` (an app's own run).
  constructor(root, scroller, api, { inspect = true } = {}) {
    this.root = root;
    this.scroller = scroller;
    this.api = api;
    this.inspect = inspect;
    this.live = null;
    this.stick = true;
    this.queued = false;
    this.top = scroller.scrollTop;
    this.height = scroller.scrollHeight;
    // The person's hand on the scroller lets go of the end at once: a snap already queued
    // would otherwise land after the scroll event that says they moved.
    const release = () => { this.stick = false; };
    // A code block or table that scrolls takes its own wheel: the thread does not move.
    const inner = (el) => {
      for (let n = el; n && n !== scroller; n = n.parentElement) {
        if (n.scrollHeight > n.clientHeight + 1 && n.scrollTop > 0 && /auto|scroll/.test(getComputedStyle(n).overflowY)) return true;
      }
      return false;
    };
    scroller.addEventListener("wheel", (e) => {
      if (e.deltaY < 0 && Math.abs(e.deltaY) >= Math.abs(e.deltaX) && scroller.scrollTop > 0 && !inner(e.target)) release();
    }, { passive: true });
    scroller.addEventListener("touchmove", () => {
      if (scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight > 4) release();
    }, { passive: true });
    // A press on the scrollbar (the margins beside the thread are the scroller too).
    scroller.addEventListener("pointerdown", (e) => { if (e.target === scroller && e.offsetX >= scroller.clientWidth) release(); });
    // A key that goes up counts as the person even while an answer grows.
    this.keyed = (e) => {
      const up = ["ArrowUp", "PageUp", "Home"].includes(e.key) || (e.key === " " && e.shiftKey);
      if (up && !e.target.closest?.("input, textarea, [contenteditable]")) this.keyAt = performance.now();
    };
    this.keyAt = -Infinity;
    // Set from a drawing to the end of the next frame, whose scroll event comes before its callbacks.
    this.drawn = false;
    this.redrawn = new MutationObserver(() => {
      if (this.drawn) return;
      this.drawn = true;
      requestAnimationFrame(() => { this.drawn = false; });
    });
    this.redrawn.observe(root, { childList: true, subtree: true });
    document.addEventListener("keydown", this.keyed, { passive: true, capture: true });
    // Up lets go; back to the bottom (or down to near it) follows again.
    scroller.addEventListener("scroll", () => {
      const s = scroller;
      const up = s.scrollTop < this.top;
      const gap = s.scrollHeight - s.scrollTop - s.clientHeight;
      // Content that changed height, or was just drawn again (short for a moment), moved the thread
      // by itself; the person did not go up.
      const resized = (s.scrollHeight !== this.height || this.drawn) && performance.now() - this.keyAt > 500;
      if (gap < 4 || (s.scrollTop > this.top && gap < 80)) this.stick = true;
      else if (resized && !this.closed) this.scroll();
      else if (s.scrollTop < this.top) this.stick = false;
      this.top = s.scrollTop;
      this.height = s.scrollHeight;
      this.showEnd();
      // Only the person's way up: a drawing or a jump to the end keeps `stick`.
      if (up && !this.stick) this.reachEarlier();
    }, { passive: true });
    // Away from the newest message, a round arrow above the composer goes back to it.
    this.end = h("button.jump-end", { type: "button", "aria-label": "Scroll to latest", tabindex: "-1", "data-show": "false", "aria-hidden": "true", onclick: () => this.toEnd() }, icon("arrow-down"));
    scroller.after(h("div.jump-end-dock", this.end));
    this.reader = new Reader(scroller.parentElement, api, [scroller, this.end.parentElement]);
    // Content that grows on its own (an image loads, a block opens) and a window that changes
    // size keep the end in view.
    const resized = this.resized = new ResizeObserver(() => {
      this.height = this.scroller.scrollHeight;
      if (this.stick) this.scroller.scrollTop = this.scroller.scrollHeight;
      this.showEnd();
    });
    resized.observe(root);
    resized.observe(scroller);
    root.addEventListener("click", (e) => {
      const a = e.target.closest("a.cite");
      if (a) {
        e.preventDefault();
        api.openInvocation(a.dataset.inv);
      }
      const file = e.target.closest("a.file-link");
      if (file) {
        e.preventDefault();
        this.openFile(file.dataset.path, file, file.textContent);
      }
    });
  }

  /// A file the chat names: a document opens in the reader over the thread, anything else in
  /// the side pane.
  openFile(path, opener, title) {
    if (readable(path) && this.api.mountFile) return this.reader.open(path, { opener, title });
    this.api.openFile(path);
  }

  /// A closed chat stops watching its size.
  dispose() {
    this.reader.close();
    this.closed = true;
    this.resized.disconnect();
    this.redrawn.disconnect();
    document.removeEventListener("keydown", this.keyed, { capture: true });
  }

  clear() {
    clear(this.root);
    this.live = null;
    this.firstIndex = null;
  }

  scroll(force) {
    if (force) this.stick = true;
    if (!this.stick || this.queued) return;
    this.queued = true;
    requestAnimationFrame(() => {
      this.queued = false;
      if (this.stick && !this.closed) this.scroller.scrollTop = this.scroller.scrollHeight;
    });
  }

  /// Back where the person was after the scroller was put in the page again (a moved element
  /// starts at the top and says nothing).
  restore() {
    requestAnimationFrame(() => {
      this.scroller.scrollTop = this.stick ? this.scroller.scrollHeight : this.top;
      this.showEnd();
    });
  }

  /// The arrow shows while the newest message is more than a little out of view.
  showEnd() {
    const s = this.scroller;
    const away = s.clientHeight > 0 && s.scrollHeight - s.scrollTop - s.clientHeight > 160;
    if (this.end.dataset.show === String(away)) return;
    this.end.dataset.show = String(away);
    this.end.tabIndex = away ? 0 : -1;
    this.end.setAttribute("aria-hidden", String(!away));
  }

  toEnd() {
    this.stick = true;
    const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
    this.scroller.scrollTo({ top: this.scroller.scrollHeight, behavior: still ? "auto" : "smooth" });
  }

  isEmpty() {
    return !this.root.querySelector(".turn, .sysmsg");
  }

  /// An empty chat says nothing, then a typing mark for a second, then one line of its own. A
  /// chat already greeted in this window shows its line at once.
  greet(key) {
    this.clear();
    const typing = h("div.greeting-typing", { role: "status", "aria-label": "Typing" }, h("span"), h("span"), h("span"));
    const el = h("div.welcome.greeting", { "data-key": String(key) }, h("div.agent", typing));
    this.root.append(el);
    const say = () => el.firstChild.replaceChildren(h("div.prose.answer", greetingFor()));
    if (greeted.has(key)) return say();
    greeted.add(key);
    setTimeout(() => { if (el.isConnected) say(); }, GREETING_DELAY);
  }

  dropWelcome() {
    this.root.querySelector(".welcome")?.remove();
  }

  // ---- stored turns --------------------------------------------------------------------------

  /// Render stored turns. `prepend` puts them above what is shown (loading earlier pages).
  renderStored(turns, { prepend = false, hasMore = false } = {}) {
    this.dropWelcome();
    const frag = document.createDocumentFragment();
    for (const t of turns) frag.append(this.storedTurn(t));
    // What is read keeps its place, the button above it coming or going.
    const mark = prepend ? this.root.querySelector(":scope > .turn") : null;
    const was = mark?.getBoundingClientRect().top;
    this.offerEarlier(null);
    if (prepend) this.root.prepend(frag);
    else this.root.append(frag);
    if (turns.length) this.firstIndex = Math.min(this.firstIndex ?? Infinity, turns[0].index);
    if (hasMore && this.firstIndex > 0) this.offerEarlier(() => this.api.loadEarlier(this.firstIndex));
    if (mark) this.scroller.scrollTop += mark.getBoundingClientRect().top - was;
  }

  /// Near the top, the older turns load by themselves, through the button: once for a first turn
  /// shown, so a read that fails is left to the button. A focused button is left to be pressed.
  reachEarlier() {
    if (this.scroller.scrollTop > this.scroller.clientHeight * 1.5) return;
    const button = this.root.querySelector(":scope > .load-earlier");
    const first = this.root.querySelector(":scope > .turn");
    if (!button || !first || first === this.reached || button === document.activeElement) return;
    this.reached = first;
    button.click();
  }

  /// The turns `read` gives, put above those shown: one read at a time, and none are put in if
  /// the ones shown have left (another chat).
  async readEarlier(read) {
    const first = this.root.querySelector(":scope > .turn");
    if (!first || first === this.readingAbove) return;
    this.readingAbove = first;
    try {
      const turns = await read();
      if (first.isConnected) this.renderStored(turns, { prepend: true, hasMore: turns.length === 30 });
    } finally {
      if (this.readingAbove === first) this.readingAbove = null;
    }
  }

  /// The button above the first turn shown that reads the ones before it; none without `load`.
  offerEarlier(load) {
    let button = this.root.querySelector(":scope > .load-earlier");
    if (!load) return button?.remove();
    button ||= h("button.load-earlier", "Show earlier turns");
    // A press is the read for these turns: the scroll beside it asks for no other.
    button.onclick = () => { this.reached = this.root.querySelector(":scope > .turn"); return load(); };
    if (this.root.firstChild !== button) this.root.prepend(button);
  }

  storedTurn(t) {
    return this.storedTurnView(t).el;
  }

  /// A stored turn. An app's turn (`ark.chatView`) may add `note`, `working`, `status`, `after`,
  /// and `from` (`{ name, avatar(size) }`) when another agent wrote its message, not the person.
  storedTurnView(t) {
    const turn = new TurnView(this, t.input, t.index, t.note, (t.images || []).map((path) => ({ path })), t.from);
    // Set before the steps replay: a row's `inspect` reads it while the turn is drawn.
    turn.key = t.key;
    turn.el.classList.add("stored");
    if (t.author) turn.agent.prepend(h("div.turn-author", t.author.avatar?.(20) || null, h("span", t.author.name)));
    // Turns stored before traces were kept only have the steered list.
    const acts = t.activity || [];
    if (!acts.some((a) => a.kind === "steered")) for (const s of t.steered || []) turn.userLine(s, true);
    turn.play(acts);
    // Work still going keeps its block open, as a live turn does.
    if (t.working) {
      turn.since(t.working);
      turn.under(t.after);
    } else turn.settle(t);
    return turn;
  }

  /// Something work this chat set up posted here (a scheduled run's result), as it arrives.
  post(p) {
    this.dropWelcome();
    this.root.append(p.kind === "message" ? h("article.turn.message", messageView(p)) : postView(p));
    this.scroll(false);
  }

  // ---- the live turn -------------------------------------------------------------------------

  begin(input, { images = [] } = {}) {
    this.dropWelcome();
    for (const b of this.root.querySelectorAll(".resume, .notice.limit-wait")) b.remove();
    // A message that waited behind a usage limit runs now: it shows once.
    for (const t of this.root.querySelectorAll("[data-held]")) if (t.dataset.held === input) t.remove();
    this.live = new TurnView(this, input, null, undefined, images);
    this.live.live = true;
    this.live.paintLive();
    this.root.append(this.live.el);
    this.scroll(true);
    return this.live;
  }

  event(msg) {
    const t = this.live;
    if (!t) return;
    if (msg.kind === "text") {
      t.stream(msg.text);
    } else if (msg.kind === "event") {
      const ev = msg.event;
      if (ev.type === "answer") {
        if (!ev.streamed) t.text(ev.text, true);
        else t.markAnswer();
      } else if (ev.type === "text_withdrawn") {
        t.withdraw(ev.text);
      } else if (ev.type === "steered") {
        t.userLine(ev.text, true);
      } else if (ev.type === "model_call" && ev.role === "reason") {
        t.el.dataset.model = ev.model; // the answer's menu names it
      } else if (msg.activity) {
        // `at` is when the host saw it: a step read back after a reload keeps its start.
        t.activity(msg.at ? { ...msg.activity, at: msg.at } : msg.activity, ev);
      }
    }
    this.scroll();
  }

  approval(msg, onDecide) {
    // `hello` and the event that follows it may both carry a question asked while it answered.
    if (this.root.querySelector(`.approval[data-id="${msg.id}"]`)) return;
    (this.live || this.lastTurn())?.approval(msg, onDecide);
    this.scroll(true);
  }

  /// Answered anywhere: every card of the question goes (it may show in a conversation and in
  /// the tray at once).
  approvalClosed(id) {
    this.live?.apply({ type: "answered", id });
    for (const card of document.querySelectorAll(`.approval[data-id="${id}"]`)) {
      // A card that saved to the Vault stays, with Replace.
      if (card.dataset.saved != null) continue;
      card.classList.add("leaving");
      setTimeout(() => card.remove(), 180);
    }
  }

  lastTurn() {
    return this.live;
  }

  finish(msg) {
    const t = this.live;
    if (!t) return;
    t.index = msg.index ?? null;
    t.done(msg);
    this.live = null;
    this.scroll();
  }

  /// A command and its structured result, shown in the conversation.
  report(line, reply) {
    this.dropWelcome();
    const r = reply.report || {};
    if (!r.title && !(r.blocks || []).length) return;
    const el = h("div.sysmsg", h("div.sysmsg-cmd", line), renderReport(r, { onCommand: (c) => this.api.command(c) }));
    this.root.append(el);
    this.scroll(true);
  }

}

/// A message shorter than this many characters and lines is never folded.
const SHORT_CHARS = 280;
const SHORT_LINES = 8;
/// Tells each folded message whether it holds more than it shows, at the width it has now.
const folds = typeof ResizeObserver === "undefined" ? null : new ResizeObserver((seen) => {
  for (const { target } of seen) {
    const more = target.scrollHeight > target.clientHeight + 1;
    if (target.parentElement.dataset.open == null) target.parentElement.toggleAttribute("data-more", more);
  }
});

/// What was written to the agent. A long one shows its first lines (`app.css`) and one control
/// that opens it.
function bubble(text, thread) {
  if (!folds || (text.length < SHORT_CHARS && text.split("\n").length <= SHORT_LINES)) return h("div.bubble", text);
  const words = h("div.bubble-words", text);
  const fold = h("button.bubble-fold", { type: "button", "aria-label": "Whole message", "aria-expanded": "false", onclick: () => {
    const open = box.toggleAttribute("data-open");
    fold.setAttribute("aria-expanded", String(open));
    // The person reads the message now, not the end of the chat.
    if (open) thread.stick = false;
    else box.scrollIntoView({ block: "nearest" });
  } }, icon("chevron-down"));
  const box = h("div.bubble.long", words, fold);
  folds.observe(words);
  return box;
}

/// A post: who sent it, what about, and what it said.
function postView(p) {
  return h(`div.post${p.ok ? "" : ".failed"}`,
    h("div.post-head", h("span.post-from", p.from), h("span.post-title", p.title),
      p.ok ? null : h("span.post-failed", "did not finish")),
    h("div.prose", { html: markdown(p.text || "") }));
}

/// An answer the agent gave later: its next message, drawn as a reply (no card, no caption). One
/// that failed says why as a notice.
function messageView(p) {
  return h("div.agent", p.ok
    ? h("div.prose.answer", { html: markdown(p.text || "") })
    : h("div.notice.tone-error", p.text || "Did not finish."));
}

/// Whether two nodes are the same step of a turn, saying the same.
const sameStep = (was, now) => was.matches(".act") && now.matches(".act") && ["call", "kind", "label", "status", "count"].every((key) => was.dataset[key] === now.dataset[key])
  && was.querySelector(":scope > .act-detail")?.textContent === now.querySelector(":scope > .act-detail")?.textContent;

/// Whether two nodes of a turn are one piece of it: the same words, the answer, or a block that
/// shares a step. What a turn says about its steps and files is drawn again.
function samePiece(was, now) {
  if (was.matches(".work")) return now.matches(".work") && [...now.querySelectorAll(".act")].some((row) => row.dataset.call && was.querySelector(`.act[data-call="${CSS.escape(row.dataset.call)}"]`));
  if (was.matches(".turn-result")) return now.matches(".turn-result") && was.dataset.call === now.dataset.call;
  if (was.matches(".prose") && now.matches(".prose")) {
    return was.textContent === now.textContent || ["answer", "streaming"].some((kind) => was.classList.contains(kind) && now.classList.contains(kind));
  }
  return !was.matches(".worked, .turn-files, .turn-changes, .working-line, .approval, .vault-card") && was.isEqualNode(now);
}

/// While a turn runs, its last steps stay in sight; a step this far back is folded.
const SHOWN_STEPS = 4;
/// A step says its own time from here on.
const STEP_TIMED_MS = 3000;

class TurnView {
  /// `images`: what the person attached, `{ path, url? }`, drawn above the message.
  /// `from`: the agent that wrote the message, drawn on its side with its face, not as the person's.
  constructor(thread, input, index, note, images = [], from = null) {
    this.thread = thread;
    this.api = thread.api;
    const location = this.api.location || this.api.summary?.()?.location;
    this.location = location ? { ...location } : null;
    this.index = index;
    this.calls = 0;
    this.block = null;
    this.textEl = null;
    this.textBuf = "";
    this.rows = new Map();
    /// Files of the project the turn wrote, in the order it first wrote them.
    this.files = new Set();
    /// Links to what the turn left for the person to look at (a section it offered).
    this.links = new Set();
    /// Files the turn changed or removed: the version from before its first change (ADR 0034).
    this.before = new Map();
    this.changes = [];
    this.state = turnStart();
    this.started = performance.now();
    // A picture sent alone has its file name for text: the pictures say it already.
    const said = input === images.map((i) => baseName(i.path)).join(", ") ? null : input;
    // A turn nobody wrote (the agent going on, ADR 0126) has no person's line.
    const silent = !said && !note && !images.length;
    this.el = h("article.turn",
      from && said ? h("div.peer", h("div.turn-author", from.avatar?.(20) || null, h("span", from.name)), bubble(said, thread))
      : silent ? null : h(`div.user${note || images.length ? ".noted" : ""}`,
        images.length ? h("div.user-images", images.map((image) => {
          const open = h("button.user-image", { type: "button", title: baseName(image.path), "aria-label": `Open ${baseName(image.path)}`, onclick: () => this.api.openFile?.(image.path) }, thumb(this.api, image));
          return open;
        })) : null,
        said === null ? null : bubble(said, thread), note ? h("div.user-note", note) : null),
      (this.agent = h("div.agent")),
    );
  }

  userLine(text, steered, note) {
    const b = h("div.user.steered", bubble(text, this.thread), note ? h("div.user-note", note) : null);
    this.agent.append(b);
    this.block = null;
    this.textEl = null;
  }

  apply(event) {
    this.state = turnNext(this.state, event);
    this.paintLive();
  }

  /// The live line and the running steps, from the state: "Thinking" and "Writing" say the
  /// turn's time; a running step says its own, in its row; a question says itself.
  paintLive() {
    if (!this.live) return;
    if (!this.workEl) {
      this.workEl = h("div.working-line", h("span.shimmer"), h("span.elapsed"));
      this.agent.append(this.workEl);
      this.timer = setInterval(() => this.tick(), 500);
    }
    const phase = turnPhase(this.state);
    this.workEl.hidden = phase !== "thinking" && phase !== "writing";
    // An app's own words ("Signing in…") stand until the turn takes its first step.
    const words = phase === "writing" ? "Writing" : ((this.waits || !this.calls) && this.note) || "Thinking";
    const line = this.workEl.querySelector(".shimmer");
    if (line.textContent !== words) line.textContent = words;
    this.tick();
  }

  tick() {
    const s = Math.floor((performance.now() - this.started) / 1000);
    const stop = touch() || this.unstoppable ? "" : " · esc to stop";
    const time = s >= 1 && !this.waits ? `${duration(s * 1000)}${stop}` : "";
    const elapsed = this.workEl?.querySelector(".elapsed");
    if (elapsed && elapsed.textContent !== time) elapsed.textContent = time;
    for (const row of this.agent.querySelectorAll('.act[data-status="running"][data-since]')) {
      const ms = Date.now() - Number(row.dataset.since);
      row.querySelector(".act-meta").textContent = ms >= STEP_TIMED_MS ? duration(ms) : "";
    }
  }

  /// Work an app runs, going since `since` (ms since the epoch). Esc does not stop it. `waits`: it
  /// does nothing now, and `label` says what for.
  since({ label, since, waits = false }) {
    this.live = true;
    this.unstoppable = true;
    this.note = label;
    this.waits = waits;
    if (Number.isFinite(since)) this.started = performance.now() - Math.max(0, Date.now() - since);
    for (const block of this.agent.querySelectorAll(".work")) block.dataset.live = "";
    this.foldSteps();
    this.paintLive();
  }

  /// Activity replays in order: narration where it was written, steering where it was read.
  play(acts) {
    for (const a of acts) {
      if (a.kind === "narration") this.text(a.label, false);
      else if (a.kind === "steered") this.userLine(a.detail || a.label, true);
      else this.activity(a, null);
    }
  }

  /// The end of a turn drawn from its record.
  settle(t) {
    const acts = t.activity || [];
    this.rest();
    this.state = turnNext(this.state, { type: "done", answered: isAnswered(t) });
    this.closeBlocks();
    this.worked(t.elapsed_ms);
    if (t.status) this.notice(t.status, "muted");
    // A replayed "stopped" activity already said so, as it did live.
    const stopped = acts.some((a) => a.kind === "stopped");
    if (t.cancelled && !stopped) this.notice("Stopped.", "muted");
    else if (t.waiting) this.waitsFor(t.unfinished);
    else if (t.unfinished && !(t.interrupted && stopped)) this.notice(t.unfinished, t.interrupted ? "muted" : "error");
    else if (t.answer) this.text(t.answer, true);
    // The chat's last turn did not finish: one way on. It is the person's next message.
    if (t.resume) this.resume();
    this.fileCards();
    this.placeLinks();
    this.under(t.after);
    this.footer(t.footer, t.index);
    if (t.model) this.el.dataset.model = t.model;
    for (const p of t.posts || []) this.el.append(p.kind === "message" ? messageView(p) : postView(p));
  }

  /// The same turn further on: draws only what came to it. False when `t` is not the drawn turn
  /// `was` and more.
  goOn(was, t) {
    const had = was.activity || [];
    const acts = t.activity || [];
    const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
    const rest = ({ activity, working, streaming, approvals, after, answer, status, elapsed_ms, model, footer, cancelled, unfinished, interrupted, resume, posts, key, was: before, at, ...head }) => head;
    if (!was.working || had.length > acts.length || !same(rest(was), rest(t)) || had.some((a, i) => !same(a, acts[i]))) return false;
    this.key = t.key;
    this.play(acts.slice(had.length));
    if (t.working) {
      this.since(t.working);
      this.under(t.after);
    } else this.settle(t);
    return true;
  }

  /// What an app shows under the reply.
  under(after) {
    if (after ? this.after?.isEqualNode(after) : !this.after) return;
    this.after?.remove();
    this.after = after;
    if (after) this.agent.append(after);
    this.keepWorkingLast();
  }

  /// Takes the place of `old`, the same turn from other data. What says the same stays the node
  /// it was, with what the person opened, selected or typed in it.
  replace(old) {
    old.stop();
    const { el, agent } = old;
    const kept = (was, now) => {
      if (was.matches(".act")) this.rows.set(was.dataset.call, was);
      else if (was.matches(".prose")) {
        if (now.pending) now.innerHTML = markdown(now._md);
        patchNodes(was, now);
        was.className = now.className;
        if (this.lastStream === now) this.lastStream = was;
        if (this.textEl === now) { this.textEl = was; was._md = now._md; }
      } else if (this.after === now) this.after = was;
      else if (was.matches(".work")) {
        keepNodes(was.querySelector(".work-rows"), now.querySelector(".work-rows"), { same: sameStep, kept });
        if (this.block?.el === now) this.block = { el: was, rows: was.querySelector(".work-rows") };
        problemLine(was, this.state.ended === "answered");
        if (this.live) was.dataset.live = "";
        else delete was.dataset.live;
      }
    };
    for (const row of old.agent.querySelectorAll('.act[data-expanded="true"]')) {
      const now = this.rows.get(row.dataset.call);
      if (!now || sameStep(row, now)) continue;
      now.append(row.querySelector(":scope > .act-more"));
      now.dataset.expanded = "true";
    }
    const open = agent.querySelector('.worked[aria-expanded="true"]');
    const stays = (node) => node.matches(".approval, .vault-card");
    keepNodes(agent, this.agent, { same: samePiece, kept, stays });
    const drawn = this.agent;
    keepNodes(el, this.el, { same: (was, now) => (was === agent ? now === drawn : was.className === now.className && was.textContent === now.textContent), kept() {}, stays: (node) => node.matches(".xline, .xparts") });
    this.agent = agent;
    this.el = el;
    for (const card of agent.querySelectorAll(":scope > .approval")) this.apply({ type: "ask", id: card.dataset.id });
    if (this.live) return this.foldSteps();
    this.worked(this.workedMs);
    if (open) agent.querySelector(".worked")?.click();
  }

  stop() {
    clearInterval(this.timer);
  }

  /// Nothing runs any more: the live line goes.
  rest() {
    this.live = false;
    this.stop();
    this.workEl?.remove();
    this.workEl = null;
  }

  /// While a turn runs, its messages are the story and its steps the detail (ADR 0131): the
  /// steps before a message fold into one line under the one that started them, and the latest
  /// stay in sight.
  foldSteps() {
    let shown = SHOWN_STEPS;
    for (const el of [...this.agent.children].reverse()) {
      if (el.matches(".prose")) shown = 0;
      else if (el.matches(".work")) shown = Math.max(0, shown - this.foldBlock(el, shown));
    }
  }

  /// One block's steps before its last `shown` fold into one line that opens them. A step that
  /// went wrong or waits for a review stays. Answers how many steps the block has.
  foldBlock(block, shown) {
    const rows = [...block.querySelectorAll(".act")];
    const old = this.live && rows.length > shown + 1
      ? rows.slice(0, rows.length - shown).filter((row) => !/^(running|failed|denied|refused|cut)$/.test(row.dataset.status) && row.dataset.review == null)
      : [];
    const unfolded = block.dataset.unfolded != null;
    for (const row of rows) row.hidden = !unfolded && old.length > 1 && old.includes(row);
    let line = block.querySelector(".work-earlier");
    if (old.length < 2) line?.remove();
    else {
      line ||= h("button.work-earlier", { type: "button", onclick: () => {
        block.toggleAttribute("data-unfolded");
        this.foldSteps();
      } }, h("span"), icon("chevron-right", "chev"));
      const words = `${old.length} ${shown ? "earlier steps" : "steps"}`;
      if (line.firstChild.textContent !== words) line.firstChild.textContent = words;
      line.setAttribute("aria-expanded", String(unfolded));
      if (line.nextSibling !== old[0]) old[0].before(line);
    }
    return rows.length;
  }

  keepWorkingLast() {
    if (this.workEl && this.agent.lastChild !== this.workEl) this.agent.append(this.workEl);
  }

  // ---- work blocks -------------------------------------------------------------------------

  currentBlock() {
    if (this.block) return this.block;
    const rows = h("div.work-rows");
    const head = h("button.work-head", { type: "button" }, icon("chevron-right", "chev"), h("span.work-summary"));
    const b = h("div.work", { "data-open": "false", "data-live": this.live ? "" : null }, head, h("div.disclose", h("div.disclose-inner", rows)));
    head.addEventListener("click", () => (b.dataset.open = b.dataset.open === "true" ? "false" : "true"));
    this.block = { el: b, rows };
    this.agent.append(b);
    this.textEl = null;
    this.keepWorkingLast();
    return this.block;
  }

  /// A finished turn that took steps says how long it worked, one quiet line that opens them
  /// (ADR 0131 amendment, 2026-12-15). A turn with no step says nothing.
  worked(ms) {
    this.workedMs = ms;
    this.agent.querySelector(":scope > .worked")?.remove();
    // A block with a step to review stays open by itself (ADR 0131): it needs no line.
    const blocks = [...this.agent.querySelectorAll(".work")].filter((b) => b.querySelector(".act") && !b.querySelector(".act[data-review]"));
    if (!blocks.length) return;
    const words = Number.isFinite(ms) && ms >= 1000 ? `Worked for ${duration(ms)}` : "Steps";
    const line = h("button.worked", { type: "button", "aria-expanded": "false" }, h("span", words), icon("chevron-right", "chev"));
    line.addEventListener("click", () => {
      const open = line.getAttribute("aria-expanded") !== "true";
      line.setAttribute("aria-expanded", String(open));
      for (const b of blocks) b.dataset.open = String(open);
    });
    blocks[0].before(line);
  }

  /// A finished turn shows its answer, not its steps. A block keeps one line only when a step
  /// went wrong: that step's words open the rows. How the turn ended is in `state`: with an
  /// answer, a stop it went on after stays a step; without one, it is the turn's notice.
  closeBlocks() {
    const answered = this.state.ended === "answered";
    for (const row of answered ? [] : this.agent.querySelectorAll('.act[data-kind="stopped"]')) {
      const block = row.closest(".work");
      this.notice(row.dataset.label, "muted");
      row.remove();
      if (!block.querySelector(".act")) block.remove();
    }
    for (const line of this.agent.querySelectorAll(".work-earlier")) line.remove();
    for (const row of this.agent.querySelectorAll(".work .act[hidden]")) row.hidden = false;
    for (const b of this.agent.querySelectorAll(".work")) {
      delete b.dataset.live;
      problemLine(b, answered);
      // A step the person reviews stays open: its review is there to act on.
      b.dataset.open = b.querySelector(".act[data-review]") ? "true" : "false";
    }
    this.block = null;
  }

  activity(a, ev) {
    if (!a) return;
    const kind = a.kind;
    if (kind === "result") return this.result(a, ev);
    if (kind === "approval") return this.attach(a, ev, (row) => {
      row.dataset.status = a.label === "denied" ? "denied" : row.dataset.status;
    });
    if (kind === "reuse") return this.attach(a, ev, (row) => (row.dataset.status = "reused"), "reused an earlier result");
    if (kind === "warning" && /needs approval/.test(a.label)) return this.attach(a, ev, (row) => (row.dataset.status = "refused"), "needs approval; not run");
    if (kind === "stopped") {
      this.apply({ type: "stopped" });
      for (const row of this.agent.querySelectorAll('.act[data-status="running"]')) row.dataset.status = "cut";
      a = { ...a, label: a.label || "Stopped." };
    }
    const blk = this.currentBlock();
    if (!TOOLISH.has(kind)) return;
    // The same activity again: count it on the last row.
    const last = blk.rows.lastElementChild;
    if (kind !== "tool" && last && last.dataset.label === a.label && last.dataset.kind === kind) {
      const n = Number(last.dataset.count || 1) + 1;
      last.dataset.count = n;
      last.querySelector(".act-count").textContent = `×${n}`;
      return;
    }
    const row = h("div.act", { "data-kind": kind, "data-label": a.label, "data-status": kind === "tool" ? "running" : kind === "stopped" ? "cut" : "done" },
      h("div.act-line", h("span.act-glyph"), h("span.act-label", a.label), h("span.act-count"), h("span.act-meta")),
      a.detail && kind !== "retrieval" ? h("div.act-detail", clip(a.detail, 240)) : null,
      a.items?.length ? h("ol.act-items", a.items.map((i) => h("li", i))) : null,
    );
    if (a.tone && a.tone !== "normal") row.classList.add(`tone-${a.tone}`);
    if (kind === "tool") {
      const n = ++this.calls;
      row.dataset.n = n;
      row.dataset.action = a.action || "";
      row.dataset.call = a.call || "";
      this.rows.set(a.call, row);
      if (this.thread.inspect) {
        row.classList.add("inspectable");
        row.querySelector(".act-line").addEventListener("click", () => this.toggleCall(row));
      }
      if (registry.toolRenderers.some((t) => { try { return typeof t.render === "function" && t.match(a.action, a); } catch { return false; } })) {
        row.dataset.review = "";
        blk.el.dataset.open = "true";
      }
      // Unknown for a step read back without its start: it shows no time.
      const since = Number(a.at);
      if (since > 0) row.dataset.since = since;
    }
    blk.rows.append(row);
    if (kind === "tool") this.apply({ type: "step", call: a.call });
    this.foldSteps();
    if (row.dataset.review != null) problemLine(blk.el);
  }

  /// Put an outcome (approval, reuse, refusal) on the most recent running row for that action.
  attach(a, ev, mark, text) {
    const rows = [...this.agent.querySelectorAll(`.act[data-kind="tool"]`)].reverse();
    const row = rows.find((r) => r.dataset.action === a.action || (ev && ev.action === r.dataset.action)) || rows[0];
    if (!row) return;
    mark(row);
    this.detail(row, text || a.label, a.tone);
    problemLine(row.closest(".work"));
  }

  detail(row, text, tone) {
    let d = row.querySelector(".act-detail");
    if (!d) {
      d = h("div.act-detail");
      row.querySelector(".act-line").after(d);
    }
    d.textContent = clip(text, 240);
    d.className = "act-detail" + (tone && tone !== "normal" && tone !== "muted" ? ` tone-${tone}` : "");
  }

  result(a, ev) {
    for (const f of a.files || []) this.files.add(f);
    if (a.link) this.links.add(a.link);
    // Not `notice()`: these words carry the person's task and are never a provider failure.
    if (a.notice) {
      this.agent.append(h("div.notice.tone-error.not-handed", a.notice));
      this.keepWorkingLast();
    }
    for (const b of a.before || []) if (!this.before.has(b.path)) this.before.set(b.path, b.artifact);
    const row = this.rows.get(a.call);
    if (row && (a.files?.length || a.before?.length)) this.changes.push({ row, files: a.files || [], before: a.before || [] });
    if (!row) return;
    const ok = ev ? ev.ok : !a.failed && a.tone !== "error";
    // Replayed from records: "warning" is a call cut short by the stop, or never run.
    if (row.dataset.status === "running") row.dataset.status = !ev && a.tone === "warning" ? "cut" : a.tone === "error" ? "failed" : ok ? "ok" : "tried";
    if (a.label) this.detail(row, a.label, a.tone);
    problemLine(row.closest(".work"));
    row.querySelector(".act-meta").textContent = ev?.duration_ms != null ? duration(ev.duration_ms) : "";
    this.apply({ type: "end", call: a.call });
    this.foldSteps();
    const opened = row.querySelector(".act-more");
    if (opened) void this.loadCall(row, opened);
    const renderer = ok && registry.toolRenderers.find(renderer => typeof renderer.renderInline === "function" && renderer.match(row.dataset.action, a));
    if (renderer && !row.dataset.inlineResult) {
      row.dataset.inlineResult = "loading";
      const box = h("div.turn-result", { "data-call": a.call }); this.agent.append(box); this.keepWorkingLast();
      const load = async () => {
        try {
          const scoped = this.location && this.api.at ? this.api.at({...this.location}) : this.api;
          const detail = typeof this.thread.inspect === "function" ? await this.thread.inspect(this, row) : await scoped.call("call", {index: this.index, n: Number(row.dataset.n)});
          if (!box.isConnected) return;
          clear(box); await renderer.renderInline(box, detail, scoped); row.dataset.inlineResult = "ready";
        } catch (error) {
          console.error("ark: could not draw", row.dataset.action, error);
          clear(box).append(h("span", "Could not show this."), h("button.link", {onclick: load}, "Retry"));
        }
      };
      void load();
    }
    // A picture the agent took of a window: what it saw, under its folded steps. Click to enlarge.
    if (ok && ev?.invocation && /^computer\.(see|point)$/.test(row.dataset.action)) {
      this.api.call("picture", { invocation: ev.invocation }).then((p) => {
        if (!p?.data) return;
        const img = h("img", { alt: "", src: `data:${p.media_type};base64,${p.data}` });
        const shot = h("button.act-shot", { type: "button", onclick: () => shot.classList.toggle("open") }, img);
        (row.closest(".work") || row).after(shot);
        this.keepWorkingLast();
      }).catch(() => {});
    }
  }

  async toggleCall(row) {
    let more = row.querySelector(".act-more");
    // A detail that did not load is asked for again.
    if (more?.dataset.failed != null) {
      more.remove();
      more = null;
    }
    if (more) {
      row.dataset.expanded = row.dataset.expanded === "true" ? "false" : "true";
      return;
    }
    more = h("div.disclose.act-more", h("div.disclose-inner", h("div.call", h("div.call-loading", "Loading…"))));
    row.append(more);
    requestAnimationFrame(() => (row.dataset.expanded = "true"));
    await this.loadCall(row, more);
  }

  /// Draws a call's record into its opened step, again when its result arrives: an open fold
  /// stays open, and an older read that answers late is dropped.
  async loadCall(row, more) {
    const box = more.querySelector(".call");
    const load = (more.loads = (more.loads || 0) + 1);
    try {
      const detailApi = this.location && this.api.at ? this.api.at({ ...this.location }) : this.api;
      const inspect = this.thread.inspect;
      const r = typeof inspect === "function"
        ? await inspect(this, row)
        : await detailApi.call("call", { index: this.index, n: Number(row.dataset.n) });
      if (load !== more.loads) return;
      const body = callDetail(r, detailApi, this.index);
      const fold = body.querySelector(":scope > .call-more");
      if (fold) fold.open = !!box.querySelector(".call-more")?.open;
      delete more.dataset.failed;
      clear(box).append(body);
    } catch (e) {
      if (load !== more.loads) return;
      more.dataset.failed = "";
      clear(box).append(h("div.call-err", e.message));
    }
  }

  // ---- text ----------------------------------------------------------------------------------

  stream(text) {
    if (!this.textEl) {
      this.block = null;
      this.textEl = h("div.prose.streaming");
      this.agent.append(this.textEl);
      this.textBuf = "";
      this.keepWorkingLast();
      this.foldSteps();
    }
    this.textBuf += text;
    this.apply({ type: "write" });
    // Draw on the next frame, into the element this text belongs to: a tool row may close
    // the element before the frame, and its last chunk must still land.
    const el = (this.lastStream = this.textEl);
    el._md = this.textBuf;
    if (!el.pending) {
      el.pending = true;
      requestAnimationFrame(() => {
        el.pending = false;
        patchHtml(el, markdown(el._md));
      });
    }
  }

  /// The text being written, whole. Text that does not go on from what is drawn is drawn in its
  /// place.
  write(text) {
    this.goOnWriting();
    const had = this.textEl ? this.textBuf : "";
    if (text === had) return;
    if (text.startsWith(had)) return this.stream(text.slice(had.length));
    this.textBuf = this.textEl._md = text;
    patchHtml(this.textEl, markdown(text));
    if (text.trim()) return;
    this.textEl.remove();
    this.textEl = null;
  }

  /// A row that came while the text was written closed its element. The words had not ended, so
  /// they go on there, not again under the row.
  goOnWriting() {
    if (this.textEl || !this.unstoppable || !this.lastStream?.isConnected || !this.lastStream.matches(".streaming")) return;
    this.textEl = this.lastStream;
    this.textBuf = this.textEl._md;
  }

  /// Text of a model call that failed and is tried again: it leaves the element it streamed
  /// into, which goes when nothing is left. The retry streams its own text.
  withdraw(text) {
    const el = this.textEl;
    if (!el || !text) return;
    const end = this.textBuf.trimEnd().length;
    if (!this.textBuf.slice(0, end).endsWith(text)) return;
    // Final answers are stored trimmed, while providers can stream trailing whitespace.
    // Remove that whitespace with the withdrawn suffix so guarded replacement cannot leave
    // an optimistic external-effect claim on screen.
    this.textBuf = this.textBuf.slice(0, end - text.length);
    el._md = this.textBuf;
    if (this.textBuf.trim()) {
      patchHtml(el, markdown(this.textBuf));
      return;
    }
    el.remove();
    this.textEl = null;
    if (this.lastStream === el) this.lastStream = null;
    // Its message is gone: the steps it had folded come back into sight.
    this.foldSteps();
  }

  /// The streamed text was the answer. A row (a failed self-check, say) may have closed the
  /// element since, so mark the last streamed one rather than only an open one.
  markAnswer() {
    const el = this.textEl || this.lastStream;
    if (el) {
      patchHtml(el, markdown(el._md ?? this.textBuf));
      el.classList.remove("streaming");
      el.classList.add("answer");
    }
  }

  text(md, answer) {
    this.block = null;
    this.goOnWriting();
    // The words were already on the page as they were written: they stay there.
    const written = this.unstoppable || md.trim().startsWith(this.textBuf.trim()) ? this.textEl : null;
    const el = written || h("div.prose");
    el._md = md;
    patchHtml(el, markdown(md));
    el.classList.remove("streaming");
    el.classList.toggle("answer", !!answer);
    if (!written) this.agent.append(el);
    this.textEl = null;
    this.keepWorkingLast();
  }

  notice(text, tone) {
    const plain = tone === "error" ? plainFailure(text) : null;
    const pick = plain && plain.action === "model" && h("button.link.notice-action", { type: "button", onclick: () => (this.api.openModels ? this.api.openModels() : document.querySelector("#model-chip")?.click()) }, "Choose model");
    this.agent.append(h(`div.notice.tone-${plain?.calm ? "muted" : tone || "muted"}`, plain ? plain.text : text, pick ? [" ", pick] : null));
    this.keepWorkingLast();
  }

  /// What the turn made for the person, each a card that opens it beside the conversation, then
  /// one line for what it changed in the project.
  fileCards() {
    this.agent.querySelector(".turn-files")?.remove();
    this.agent.querySelector(".turn-changes")?.remove();
    const all = [...new Set([...this.files, ...this.before.keys()])];
    // Where there is no side pane to show a diff, every file is a card that opens it.
    const made = this.api.openSide ? all.filter((path) => deliverable(path, !this.before.has(path))) : all;
    // A few files are links, as in the answer; one the answer links to already is not repeated.
    const few = made.filter((path) => kindOf(path) !== "image").length <= FEW_FILES;
    const said = few ? this.linkFiles(all) : new Set();
    const paths = made.filter((path) => !said.has(path) || kindOf(path) === "image" || this.before.has(path));
    if (paths.length) this.agent.append(h(`div.turn-files${few ? ".few" : ""}`, paths.map((path) => fileCard(this.api, path, this.files.has(path), this.before.get(path), (card) => this.thread.openFile(path, card), () => leftAt(this.api, path, this.changesOf([path]), this.details())))));
    const changed = all.filter((path) => !made.includes(path));
    if (!changed.length) return;
    this.agent.append(h("button.link.turn-changes", { type: "button", onclick: () => this.openChanges(changed) },
      `${changed.length} file${changed.length > 1 ? "s" : ""} changed`, icon("chevron-right")));
  }

  /// The calls that wrote or removed any of `paths`, each with only those.
  changesOf(paths) {
    return this.changes.map((c) => ({ ...c, files: c.files.filter((p) => paths.includes(p)), before: c.before.filter((b) => paths.includes(b.path)) }))
      .filter((c) => c.files.length || c.before.length);
  }

  /// Reads a call's record, from where this turn is.
  details() {
    const location = this.location && { ...this.location };
    return (c) => (typeof this.thread.inspect === "function" ? this.thread.inspect(this, c.row)
      : (location && this.api.at ? this.api.at(location) : this.api).call("call", { index: this.index, n: Number(c.row.dataset.n) }));
  }

  openChanges(paths) {
    const calls = this.changesOf(paths);
    const turn = {
      key: this.key ?? `${this.index}:${calls.map((c) => c.row.dataset.n).join(",")}:${paths.join("\n")}`,
      files: paths.map((path) => ({ path, before: this.before.get(path), removed: !this.files.has(path) })),
      calls,
      detail: this.details(),
    };
    this.api.openSide("turn-changes", "Changed files", changesView, turn);
  }

  /// The way to what the turn left to look at, when the answer does not give it.
  placeLinks() {
    this.agent.querySelector(".turn-links")?.remove();
    const box = h("div.prose.turn-links", { html: markdown([...this.links].join("\n\n")) });
    const said = new Set([...this.agent.querySelectorAll(".prose.answer a.app-link")].map((a) => a.dataset.place));
    for (const a of box.querySelectorAll("a.app-link")) if (said.has(a.dataset.place)) (a.closest("p") || a).remove();
    if (box.querySelector("a.app-link")) this.agent.append(box);
  }

  /// Makes a file's name in the answer's code marks a link to it, when it is one file of the
  /// turn. Returns the files the answer links to.
  linkFiles(paths) {
    const answer = this.agent.querySelector(".prose.answer");
    if (!answer) return new Set();
    for (const code of answer.querySelectorAll(":not(pre):not(a) > code")) {
      const name = code.textContent.replace(/^\.\//, "");
      const named = paths.filter((path) => this.files.has(path) && (path === name || path.endsWith(`/${name}`)));
      if (!name || named.length !== 1) continue;
      const link = h("a.file-link", { href: "#", "data-path": named[0] });
      code.replaceWith(link);
      link.append(code);
    }
    const linked = [...answer.querySelectorAll("a.file-link")].map((a) => a.dataset.path.replace(/^\.\//, ""));
    return new Set(paths.filter((path) => linked.includes(path)));
  }

  footer(parts, index) {
    if (!parts || !parts.length) return;
    this.agent.append(h("div.turn-foot", parts.join(" · ")));
  }

  approval(msg, onDecide, { focus = true } = {}) {
    const card = approvalCard(msg, onDecide, this.api);
    this.block = null;
    this.textEl = null;
    this.agent.append(card);
    this.keepWorkingLast();
    this.apply({ type: "ask", id: msg.id });
    if (focus) requestAnimationFrame(() => takeKeys(card));
    return card;
  }

  done(msg) {
    this.state = turnNext(this.state, { type: "done", answered: isAnswered(msg) });
    this.index = msg.index ?? this.index;
    this.rest();
    // Text still streaming is the answer only if the turn finished; a stopped turn has none.
    if (this.textEl && !msg.cancelled && !msg.error && !msg.waiting) this.markAnswer();
    else this.textEl?.classList.remove("streaming");
    this.closeBlocks();
    this.worked(msg.elapsed_ms);
    if (msg.waiting) this.waitsFor(msg.waiting);
    else if (msg.error) {
      this.notice(msg.error, "error");
      // Out of credit: the provider's words, then what to do (the host words it).
      if (msg.out_of_credit) this.notice(msg.out_of_credit.hint, "muted");
    } else if (msg.cancelled && !this.agent.querySelector(".notice:not(.not-handed)")) this.notice("Stopped.", "muted");
    if (msg.ok && !msg.cancelled && msg.answer && !this.agent.querySelector(".prose.answer")) this.text(msg.answer, true);
    this.fileCards();
    this.placeLinks();
    this.footer(msg.footer, msg.index);
    for (const card of this.agent.querySelectorAll(".approval:not(.decided):not([data-saved])")) {
      if (card.dataset.items != null) card.replaceWith(notChanged());
      else card.remove();
    }
    if (msg.resume) this.resume();
  }

  /// A message accepted while the chat waits for a usage limit: it waits too.
  hold(input, line) {
    this.done({ waiting: line });
    if (this.thread.live === this) this.thread.live = null;
    this.el.dataset.held = input;
  }

  /// A usage limit: the chat goes on by itself at the reset. Stop is the way not to.
  waitsFor(line) {
    for (const n of this.thread.root.querySelectorAll(".notice.limit-wait")) n.remove();
    const stop = () => {
      this.api.cancel();
      note.replaceWith(h("div.notice.tone-muted", "Stopped."));
    };
    const note = h("div.notice.tone-muted.limit-wait", line, " ", h("button.link.notice-action", { type: "button", onclick: stop }, "Stop"));
    this.agent.append(note);
    this.keepWorkingLast();
  }

  /// One way on for a turn that did not finish: it sends what a person would type.
  resume() {
    this.agent.append(h("button.btn.primary.resume", { type: "button", onclick: () => this.api.send("Continue") }, "Continue"));
  }
}

/// A file of the turn. `here`: the turn left the file in the folder (else it removed it).
/// `before`: the artifact with the file as it was before the turn, which Restore puts back; the
/// file as it was then is kept in turn, so Undo puts the turn's version back. `show(card)`
/// opens the file, through the thread the turn is in.
function fileCard(api, path, here, before, show, left) {
  const kind = kindOf(path);
  const name = path.split("/").pop();
  const sub = h("span.file-card-sub", here ? kindNoun(kind, path) : "Removed");
  const open = h("span.file-card-open", { "aria-hidden": "true", hidden: !here }, icon("chevron-right"));
  const preview = kind === "image" && here ? h("img.file-card-image", { alt: "", hidden: true }) : null;
  const card = h("button.file-card", { type: "button", "data-kind": kind, title: path, "aria-label": here ? `Open ${name}` : `${name}, removed`, disabled: !here, onclick: (e) => show(e.currentTarget) },
    preview, h("span.file-card-ico", icon(KIND_ICON[kind])),
    h("span.file-card-text", h("span.file-card-name", shownName(path)), sub),
    open);
  if (preview) {
    api.call("file_media", { path }).then((m) => {
      if (!card.isConnected) return;
      const bytes = Uint8Array.from(atob(m.data), (c) => c.charCodeAt(0));
      const url = URL.createObjectURL(new Blob([bytes], { type: m.media_type }));
      preview.onload = () => {
        URL.revokeObjectURL(url);
        if (!card.isConnected) return;
        preview.hidden = false;
        card.classList.add("image-preview");
      };
      preview.onerror = () => URL.revokeObjectURL(url);
      preview.src = url;
    }).catch(() => {});
  }
  if (!before) return card;
  const { btn, note } = restorer(api, { name, before, left, after: () => {
    card.disabled = false;
    card.setAttribute("aria-label", `Open ${name}`);
    open.hidden = false;
    sub.textContent = kindNoun(kind, path);
  } });
  return h("div.file-item", card, btn, note);
}

/// The agent's newest picture of the app, with a ring where it wants to click. Nothing when
/// there is no picture to show.
function spotPicture(input, api) {
  const box = h("div.approval-shot");
  const img = h("img", { alt: "" });
  const ring = h("span.approval-spot");
  box.append(img, ring);
  box.hidden = true;
  api?.call("computer_picture", { app: input.app }).then((p) => {
    const x = Number(input.x), y = Number(input.y);
    if (!p?.data || !(x >= 0 && y >= 0 && x <= p.width && y <= p.height)) return box.remove();
    ring.style.left = `${(x / p.width) * 100}%`;
    ring.style.top = `${(y / p.height) * 100}%`;
    img.width = p.width;
    img.height = p.height;
    img.src = `data:${p.media_type};base64,${p.data}`;
    box.hidden = false;
  }).catch(() => box.remove());
  return box;
}

/// The quiet line a card that listed what it would change leaves when it is not allowed.
function notChanged() {
  return h("div.notice.tone-muted.not-changed", "Not changed");
}

/// One row of a card that lists what it changes (`request.items`): the face, the name (and the
/// computer, when it is another), and each change as "before → after". A row that cannot change
/// says why in place of the change and is dimmed.
function itemRow(item) {
  const changes = item.chats || [];
  const at = item.place ? ` · ${item.place}` : "";
  const arrow = (c) => (c.before ? `${c.before} → ${c.after}` : `→ ${c.after}`);
  const spoken = changes.map((c) => [c.title, c.before ? `${c.before} to ${c.after}` : `to ${c.after}`].filter(Boolean).join(", "));
  const one = changes.length === 1 && !changes[0].title ? changes[0] : null;
  const many = changes.length > (one ? 1 : 0);
  const name = item.title || item.agent;
  const head = h("div.approval-item-head",
    h("span.approval-item-name", name, at ? h("span.approval-item-place", at) : null),
    one ? h("span.approval-item-change", arrow(one)) : null,
    item.note ? h("span.approval-item-note", item.note) : null);
  return h("div.approval-item", {
    role: "listitem",
    title: `${name}${at}`,
    "aria-label": [`${name}${at}`, ...spoken, item.note].filter(Boolean).join(", "),
    "data-unsendable": changes.length ? null : "",
  },
    agentFace(item.agent, 24, item.look || ""),
    h("div.approval-item-body", head,
      many ? h("div.approval-item-lines", changes.map((c) => h("div.approval-item-line", c.title ? h("span.approval-item-chat", c.title) : null, h("span.approval-item-change", arrow(c))))) : null,
      item.more ? h("div.approval-item-line.approval-item-more", `and ${item.more} more chats`) : null));
}

/// The rows of a card that lists what it changes. It takes the keys that scroll it, and a soft
/// fade at its bottom edge says there is more below.
function itemList(items) {
  const list = h("div.approval-list", { role: "list", tabindex: "0", "aria-label": "What changes" }, items.map(itemRow));
  const edges = () => {
    list.toggleAttribute("data-more", list.scrollHeight > list.clientHeight + 1);
    list.toggleAttribute("data-end", list.scrollTop + list.clientHeight >= list.scrollHeight - 1);
  };
  list.addEventListener("scroll", edges, { passive: true });
  if (typeof ResizeObserver !== "undefined") new ResizeObserver(edges).observe(list);
  return list;
}

/// The question card for a pending approval. An orchestrated agent's question names the
/// agent and its task; the conversation's own has the keyboard hints. A request that lists what
/// it changes (`items`) shows them as rows; one whose answers mark a `safe_default` has no key
/// default but that answer. Escape inside a card that offers "no" answers it.
/// A new question takes the keys on its safe answer (Not now) when it has one, else on Allow,
/// but never from an open card that has them: a key meant for it would answer the new one.
export function takeKeys(card) {
  // A password field never takes the keys on its own: what is being typed would land in it.
  if (card.classList.contains("vault-card") || document.activeElement?.closest(".approval:not(.decided)")) return;
  card.querySelector(card.dataset.safe != null ? '.btn[data-decision="deny"]' : ".btn.primary")?.focus({ preventScroll: true });
}

/// A yes that started an install says so where it was pressed, then how it ended.
export async function followInstall(call, toast, reply, runtime) {
  if (!reply?.installing) return;
  toast(reply.installing);
  let end;
  try {
    do end = await call("install_outcome", { watch: reply.watch, runtime });
    while (end.running);
  } catch (e) {
    toast(e.message);
    return;
  }
  toast(end.said);
}

export function approvalCard(msg, onDecide, api = window.ark) {
  const req = msg.request;
  if (req.action === "vault.ask") return vaultCard(msg, onDecide);
  const own = !req.agent;
  const items = req.items || [];
  const answers = msg.choices || [
    { label: "Allow", decision: "allow_once" },
    { label: "Not now", decision: "deny" },
  ];
  const safe = answers.some((c) => c.safe_default);
  const refusal = answers.find((c) => c.decision === "deny");
  let quiet = null;
  const decide = (d) => {
    const focused = document.activeElement;
    const keys = !focused || focused === document.body || card.contains(focused);
    card.classList.add("decided");
    card.querySelector(".approval-unsent")?.remove();
    for (const b of card.querySelectorAll("button")) b.disabled = true;
    if (items.length && d === "deny" && card.parentElement?.classList.contains("agent")) card.after((quiet = notChanged()));
    // The card leaves and the keys go back to where the person types.
    if (keys) card.closest(".chat-surface")?.querySelector("form.composer textarea")?.focus({ preventScroll: true });
    onDecide(msg.id, d);
  };
  // The answer did not reach the runtime: the card takes an answer again, and says so.
  const restore = () => {
    card.classList.remove("decided");
    for (const b of card.querySelectorAll("button")) b.disabled = false;
    quiet?.remove();
    quiet = null;
    if (items.length && !card.querySelector(".approval-unsent")) card.append(h("div.approval-unsent", { role: "status" }, "Not sent. Try again."));
  };
  // The line's first row says what; the rest, if any, is what it would write (a preview).
  const [what, ...more] = String(msg.line || "").split("\n");
  const indent = Math.min(...more.filter((l) => l.trim()).map((l) => l.match(/^ */)[0].length));
  const preview = more.map((l) => l.slice(Number.isFinite(indent) ? indent : 0)).join("\n").trim();
  const card = h("div.approval", { "data-id": msg.id, "data-action": req.action || null, "data-items": items.length ? "" : null, "data-safe": safe ? "" : null, tabindex: "-1", ...(items.length ? { role: "group", "aria-label": what } : {}) },
    // The headline comes from ark-interact, as the terminal's does.
    h("div.approval-title", msg.title || (own ? "ARK wants to:" : `${req.agent} wants to:`)),
    h("div.approval-line", what),
    items.length ? itemList(items) : null,
    preview && !items.length ? h("pre.approval-preview", preview) : null,
    // A click in a picture shows the picture with the spot: the person judges the spot, not
    // the agent's words for it.
    req.action === "computer.point" ? spotPicture(req.input || {}, api) : null,
    // What the action does in general, unless the preview already shows what this call does.
    req.summary && !preview && !items.length && req.action !== "computer.point" ? h("div.approval-summary", req.summary) : null,
    // The answers come from ark-interact, as the terminal's do: the first is the default. A
    // lasting yes ("Always allow this") is a small choice under them, not a third button.
    h("div.approval-actions", ...answers.filter((c) => c.decision !== "allow_always").map((c, i) => h(i === 0 ? "button.btn.primary" : c.decision === "deny" ? "button.btn.ghost" : "button.btn",
      { onclick: () => decide(c.decision), "data-decision": c.decision },
      c.label,
      own && !safe && i === 0 ? h("kbd", "↩") : null,
      own && c.decision === "deny" ? h("kbd", "esc") : null))),
    ...answers.filter((c) => c.decision === "allow_always").map((c) =>
      h("button.approval-always", { type: "button", onclick: () => decide(c.decision), "data-decision": c.decision }, c.label)),
  );
  // Only while focus is inside this card: Escape already closes the reader, menus and dialogs,
  // so no listener on the document answers a question.
  if (refusal) {
    card.addEventListener("keydown", (e) => {
      if (e.key !== "Escape" || e.isComposing || card.classList.contains("decided")) return;
      e.preventDefault();
      e.stopPropagation();
      decide(refusal.decision);
    });
  }
  card.decide = decide;
  card.restore = restore;
  return card;
}

/// One tool call: what it did and what came back; everything else is in its "Details" fold.
export function callDetail(r, api, index) {
  const c = r.call;
  const inv = r.invocation;
  const status = {
    running: "running", ok: "ok", failed: "failed", denied: "denied by you",
    refused: "not run: needed approval", reused: "reused an earlier result", not_run: "not run",
  }[c.status] || c.status;
  const input = c.input || {};
  const command = input.command ?? (c.action === "program.execute" ? input.title : null);
  const place = input.path ?? input.url;
  const out = h("div.call-body",
    command ? h("pre.code-block", command) : place ? h("div.call-summary.mono", place) : null);
  if (c.summary) out.append(h("div.call-summary", c.summary));
  if (c.error) out.append(h("div.call-err", c.error));
  const fields = h("dl.kv",
    h("dt", "Action"), h("dd.mono", c.action),
    h("dt", "Status"), h(`dd.status-${c.status}`, status),
    c.duration_ms != null ? [h("dt", "Duration"), h("dd", duration(c.duration_ms))] : null,
    c.approval ? [h("dt", "Approval"), h("dd", `${c.approval.decision.replace(/_/g, " ")}${c.approval.remembered ? " (remembered)" : ""} · ${c.approval.class}`)] : null,
    c.context_tokens != null
      ? [h("dt", "Context"), h("dd", `+${tokens(c.context_tokens)} tokens (distilled) · carried by ${c.seen_by_requests} later request${c.seen_by_requests === 1 ? "" : "s"}${c.left_window_at ? ` · left the window at step ${c.left_window_at}` : ""}`)]
      : null,
    inv ? [h("dt", "Evidence"), h("dd.mono", `inv:${inv.id.slice(0, 8)}`)] : null,
  );
  const more = h("details.call-more", h("summary", "Details"), fields,
    h("div.call-label", "Arguments"), h("pre.code-block", JSON.stringify(c.input, null, 2)));
  if (inv) {
    const custom = registry.toolRenderers.find((t) => {
      try { return t.match(c.action, c); } catch { return false; }
    });
    if (custom) {
      const host = h("div.call-custom");
      out.append(host);
      try { Promise.resolve(custom.render(host, { call: c, invocation: inv }, api)).catch(error => { if (host.isConnected) host.textContent = error.message; }); } catch (e) { host.textContent = String(e); }
    } else {
      const body = JSON.stringify(inv.output, null, 2) || "";
      const lines = body.split("\n");
      const pre = h("pre.code-block.output", lines.slice(0, 80).join("\n"));
      more.append(h("div.call-label", "Full output (not sent to the model)"), pre);
      if (lines.length > 80) {
        more.append(h("button.link", { onclick: (e) => { pre.textContent = body; e.target.remove(); } }, `Show all ${lines.length} lines`));
      }
    }
  }
  if (!["running", "ok", "reused"].includes(c.status)) out.append(h(`div.status-${c.status}`, status));
  if (c.status !== "running") out.append(more);
  return out;
}

export { esc };
