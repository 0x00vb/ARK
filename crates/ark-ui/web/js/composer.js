// The composer. Idle: ↩ sends, ⇧↩ adds a line, `/` completes commands. While the agent works:
// ↩ sends the message into the running turn (it reaches the model at its next step), ⌘↩ queues
// it for after the turn, esc stops. Queued messages wait above the composer and can be sent
// in early or removed. Images the person drops, pastes or chooses wait as small pictures above
// the text and go with the message; one sent while the agent works is queued (steering carries
// text only).

import { h, icon, clear, clip, $, touch } from "./dom.js";
import { label } from "./keys.js";
import { registry, viewForCommand } from "./ext.js";
import { addFiles, chooseFiles } from "./drop.js";
import { thumb, baseName } from "./thumbs.js";
import { programSheet } from "./places.js";
import { DictationController } from "./dictation.js";
import { chipsOf, takeChips, removeChip, onChips } from "./context-chips.js";

let composerNumber = 0;

/// The most images one message carries (the host refuses more).
const MAX_IMAGES = 8;

/// The models of a backend a person can chat with. The runtime marks them (`chat`, ADR 0144);
/// a runtime from before the mark lists plain ids, and embedding models are left out by name.
export function chatOptions(b) {
  const rich = (b.model_options || []).filter((m) => m.chat ?? !/embed/i.test(m.id));
  return rich.length ? rich : (b.models || []).filter((m) => !/embed/i.test(m)).map((id) => ({ id, label: id, efforts: [] }));
}

export class Composer {
  constructor(api, elements = {}) {
    this.api = api;
    this.input = elements.input || $("#input");
    this.form = elements.form || $("#composer");
    this.send = elements.send || $("#send");
    this.queueEl = elements.queue || $("#queue");
    this.slash = elements.slash || $("#slash");
    // `null` leaves a control out (an app's conversation has no model or files).
    this.model = "model" in elements ? elements.model : $("#model-chip");
    this.attach = "attach" in elements ? elements.attach : $("#attach");
    const dictationId = `dictation-status-${++composerNumber}`;
    this.mic = elements.mic || this.form.querySelector(".dictate") || h("button.icon-btn.dictate", { type: "button", "aria-label": "Start dictation" });
    this.dictationStatus = elements.dictationStatus || this.form.querySelector(".dictation-status") || h("div.dictation-status", { role: "status", "aria-live": "polite", hidden: true });
    if (!this.dictationStatus.id) this.dictationStatus.id = dictationId;
    this.mic.setAttribute("aria-describedby", this.dictationStatus.id);
    if (!this.mic.isConnected) this.attach ? this.attach.after(this.mic) : this.form.querySelector(".composer-bar").prepend(this.mic);
    if (!this.dictationStatus.isConnected) this.input.after(this.dictationStatus);
    this.queue = [];
    /// Images waiting for the next message: `{ path, name, url, el }`.
    this.images = [];
    this.strip = h("div.composer-images", { hidden: true });
    this.form.prepend(this.strip);
    /// Attached context (context-chips.js). `elements.chat()` names the chat this composer writes to.
    this.chat = elements.chat || null;
    this.form.chatKey = () => this.chat?.() || null;
    this.chips = h("div.composer-chips", { hidden: true });
    this.form.prepend(this.chips);
    this.offChips = onChips(() => this.changed());
    this.running = false;
    this.commands = [];
    this.slashIndex = 0;
    /// An agent's chat: its list is already what works there, and picking one runs it.
    this.runsPicked = !!elements.runsPicked;
    this.caret = this.input.selectionEnd || 0;

    this.send.append(h("span.send-icon.go", icon("arrow-up")), h("span.send-icon.stop", icon("stop")));
    this.input.addEventListener("input", () => this.changed());
    for (const event of ["input", "select", "keyup", "pointerup", "focus"]) this.input.addEventListener(event, () => { this.caret = this.input.selectionEnd ?? this.input.value.length; });
    this.input.addEventListener("keydown", (e) => this.key(e));
    this.fileOptions = { captureOrigin: elements.captureOrigin, progressTarget: elements.uploads };
    this.input.addEventListener("paste", (e) => {
      const files = [...(e.clipboardData?.files || [])].filter((f) => f.type.startsWith("image/"));
      // A clipboard with words as well (copied from a document) is a paste of words.
      if (!files.length || e.clipboardData.getData("text/plain") || !(elements.captureDraft || elements.captureOrigin) || !this.attach) return;
      e.preventDefault();
      addFiles(api, elements.captureDraft, files, this.fileOptions);
    });
    this.form.addEventListener("submit", (e) => {
      e.preventDefault();
      if (this.dictation.beforeSubmit()) return;
      if (this.running && !this.input.value.trim() && !this.images.length && !this.hasChips()) api.cancel();
      else this.submit(false);
    });
    this.model?.addEventListener("click", () => elements.modelOpen ? elements.modelOpen(this.model, () => this.focus()) : this.modelMenu());
    this.attach?.addEventListener("click", () => chooseFiles(api, elements.captureDraft, this.fileOptions));
    this.dictation = new DictationController({
      api,
      button: this.mic,
      status: this.dictationStatus,
      insert: (text) => this.insertDictation(text),
      beginLive: () => this.beginLive(),
      live: (text) => this.showLive(text),
      endLive: () => this.endLive(),
      origin: elements.draftOrigin,
    });
    this.changed();
  }

  /// Words heard so far stand in the draft where the transcript will land. Typing waits until
  /// Stop, so nothing the person types is overwritten by the next preview.
  beginLive() {
    this.live = { at: Math.max(0, Math.min(this.caret ?? this.input.value.length, this.input.value.length)), text: "" };
    this.input.readOnly = true;
  }

  /// Where the interim words are now, or -1 when the draft no longer holds them.
  liveAt() {
    const live = this.live;
    if (!live?.text) return live ? live.at : -1;
    const value = this.input.value;
    if (value.startsWith(live.text, live.at)) return live.at;
    return value.indexOf(live.text);
  }

  /// Replace the interim words, or the empty spot where they will go, with `text`.
  writeLive(text) {
    const live = this.live;
    const at = this.liveAt();
    if (at < 0) { live.text = ""; return false; }
    const value = this.input.value;
    const before = value.slice(0, at);
    const after = value.slice(at + live.text.length);
    const left = text && before && !/\s$/.test(before) ? " " : "";
    const right = text && after && !/^\s/.test(after) ? " " : "";
    const written = text ? `${left}${text}${right}` : "";
    this.input.value = before + written + after;
    live.at = at;
    live.text = written;
    this.caret = at + written.length;
    this.changed();
    return true;
  }

  /// The draft without the words still being heard: what may be saved or added to.
  written() {
    const value = this.input.value;
    const at = this.live?.text ? this.liveAt() : -1;
    return at < 0 ? value : value.slice(0, at) + value.slice(at + this.live.text.length);
  }

  showLive(text) {
    if (this.live) this.writeLive(String(text).trim());
  }

  endLive() {
    if (!this.live) return;
    const heard = this.live.text;
    this.writeLive("");
    this.unlock();
    if (!heard) return;
    // The chat may have saved the box while the words were in it: it saves it again.
    const caret = this.caret;
    this.input.dispatchEvent(new Event("input"));
    this.caret = caret;
  }

  /// Typing works again, unless the chat reads only while its computer is away.
  unlock() {
    this.live = null;
    this.input.readOnly = this.form.dataset.away === "true";
  }

  insertDictation(text) {
    const returnToInput = document.activeElement === this.mic || document.activeElement === document.body;
    const words = String(text).trim();
    if (this.live && this.writeLive(words)) {
      this.unlock();
    } else {
      this.unlock();
      const at = Math.max(0, Math.min(this.caret ?? this.input.value.length, this.input.value.length));
      const before = this.input.value.slice(0, at);
      const after = this.input.value.slice(at);
      const left = before && !/\s$/.test(before) ? " " : "";
      const right = after && !/^\s/.test(after) ? " " : "";
      const inserted = `${left}${words}${right}`;
      this.input.value = before + inserted + after;
      this.caret = at + inserted.length;
      this.changed();
    }
    if (returnToInput) this.input.focus();
    if (document.activeElement === this.input) this.input.setSelectionRange(this.caret, this.caret);
    this.input.dispatchEvent(new Event("input", { bubbles: true }));
  }

  dispose() {
    this.offChips();
    this.dictation.dispose();
  }

  /// Call before saving or changing the draft on screen (another chat, another view).
  leaveDraft() {
    this.dictation.leave();
  }

  focus() {
    this.input.focus();
  }

  set(text) {
    // A recording under way goes on: its words land after what is written here.
    this.input.value = text;
    this.caret = text.length;
    if (this.live) this.live = { at: text.length, text: "" };
    // Saved as a draft, as typing would be: text put back after a failed send survives a reload.
    this.input.dispatchEvent(new Event("input"));
    this.focus();
    this.input.setSelectionRange(text.length, text.length);
  }

  /// Put `text` under the message being written, on a line of its own, and leave the cursor
  /// at the end of the person's words: what they ask stays first (and names the chat).
  addLine(text, { focus = true, words = false } = {}) {
    const selection = [this.input.selectionStart, this.input.selectionEnd, this.input.selectionDirection];
    const v = this.input.value.replace(/\s+$/, "");
    // Dictated words start an empty box; any other line stays under the cursor.
    this.input.value = v || !words ? `${v}\n${text}` : text;
    this.changed();
    if (focus) {
      this.focus();
      this.input.setSelectionRange(v.length, v.length);
    } else this.input.setSelectionRange(...selection);
  }

  changed() {
    const i = this.input;
    i.style.height = "auto";
    i.style.height = `${Math.min(i.scrollHeight, 240)}px`;
    this.paintChips();
    this.form.dataset.empty = String(!i.value.trim() && !this.images?.length && !this.hasChips());
    this.paintSend();
    this.updateSlash();
  }

  chatId() {
    return this.chat?.()?.id || "";
  }

  /// Send is off with nothing to send; while a turn runs the empty box's button is Stop.
  paintSend() {
    this.send.disabled = this.form.dataset.empty !== "false" && this.form.dataset.running !== "true";
  }

  hasChips() {
    return !!this.chips && !this.chips.hidden;
  }

  paintChips() {
    if (!this.chips) return;
    const chat = this.chatId();
    const chips = chat ? chipsOf(chat) : [];
    const signature = JSON.stringify([chat, chips.map(([id, chip]) => [id, chip.label])]);
    if (signature === this.chips.dataset.signature) return;
    this.chips.dataset.signature = signature;
    this.chips.replaceChildren(...chips.map(([id, chip]) => h("span.composer-chip", h("span", chip.label),
      h("button", { type: "button", title: "Remove", "aria-label": `Remove ${chip.label}`, onclick: () => { removeChip(chat, id); this.focus(); } }, icon("x")))));
    this.chips.hidden = !chips.length;
    this.form.dataset.empty = String(!this.input.value.trim() && !this.images.length && !chips.length);
    this.paintSend();
  }

  // ---- images --------------------------------------------------------------------------------

  /// Pictures above the text, each with a remove button. `url` shows the picture at once; an
  /// image put back after a failed send has none and is read from the project.
  addImages(items) {
    for (const item of items) {
      if (this.images.length >= MAX_IMAGES) {
        if (item.url) URL.revokeObjectURL(item.url);
        this.api.toast(`At most ${MAX_IMAGES} images go with one message.`);
        continue;
      }
      const image = { ...item };
      const remove = h("button.thumb-x", { type: "button", title: "Remove", "aria-label": `Remove ${item.name || baseName(item.path)}`, onclick: () => this.removeImage(image) }, icon("x"));
      image.el = h("div.thumb-chip", { title: item.name || baseName(item.path) }, thumb(this.api, item, { keep: true }), remove);
      this.images.push(image);
      this.strip.append(image.el);
    }
    this.strip.hidden = !this.images.length;
    this.changed();
  }

  removeImage(image) {
    this.images = this.images.filter((i) => i !== image);
    if (image.url) URL.revokeObjectURL(image.url);
    image.el.remove();
    this.strip.hidden = !this.images.length;
    this.changed();
    this.focus();
  }

  /// The pictures leave with the chat they were put in, and come back with it.
  stashImages() {
    const kept = this.images;
    for (const image of kept) image.el.remove();
    this.images = [];
    this.strip.hidden = true;
    this.changed();
    return kept;
  }

  restoreImages(kept = []) {
    for (const image of kept) {
      this.images.push(image);
      this.strip.append(image.el);
    }
    this.strip.hidden = !this.images.length;
    this.changed();
  }

  /// The images go with the message: their pictures move to it, and the composer is clear.
  takeImages() {
    const taken = this.images.map(({ path, name, url }) => ({ path, name, url }));
    for (const image of this.images) image.el.remove();
    this.images = [];
    this.strip.hidden = true;
    this.changed();
    return taken;
  }

  setRunning(on) {
    this.running = on;
    this.form.dataset.running = String(on);
    this.paintSend();
    this.send.setAttribute("aria-label", on ? "Stop" : "Send");
    // A screen without a keyboard, or a narrow window, has no room or use for the shortcut.
    const short = touch() || this.form.closest("[data-compact=true]");
    this.input.placeholder = !on ? this.placeholder || "Ask anything" : short ? "Add to this job" : label("Add to this job, or ⌘↩ to do it next");
  }

  /// Name the model on its button: the app's words when it draws the picker. With nothing
  /// chosen yet the button asks for a choice, and sending opens the menu.
  setModel(desc) {
    this.modelDescription = desc;
    let label = desc || "model";
    let missing = false;
    const p = registry.modelPicker;
    if (p) {
      try {
        const l = p.label(desc);
        label = typeof l === "string" ? l : l?.text || "";
        missing = typeof l === "object" && !!l?.missing;
      } catch (e) {
        console.error(e);
      }
    }
    this.model.textContent = label;
    this.model.dataset.missing = String(missing);
    this.missing = missing;
  }

  placeChanged(place) {
    this.backends = null;
    this.backendsFor = null;
    this.pendingModel = "";
    if (place) {
      this.setModel(`${place} default`);
    } else {
      this.setModel(this.api.summary()?.model);
    }
    this.updateSlash();
  }

  /// The chat's authority as its summary says it. Not drawn: the person changes it in words.
  setExecutionMode(mode, revision = 0) {
    this.executionMode = ["plan", "manual", "auto"].includes(mode) ? mode : "auto";
    this.executionModeRevision = revision;
  }

  key(e) {
    if (!this.slash.hidden) {
      const items = [...this.slash.querySelectorAll(".slash-item")];
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        this.slashIndex = (this.slashIndex + (e.key === "ArrowDown" ? 1 : items.length - 1)) % items.length;
        this.paintSlash();
        return;
      }
      if ((e.key === "Tab" || e.key === "Enter") && items.length && !e.shiftKey) {
        const pick = items[this.slashIndex]?.dataset.name;
        const typed = this.input.value.trim();
        if (pick && this.runsPicked && e.key === "Enter") {
          e.preventDefault();
          this.pick(pick);
          return;
        }
        if (pick && (e.key === "Tab" || typed !== `/${pick}`)) {
          e.preventDefault();
          this.set(`/${pick} `);
          return;
        }
      }
      if (e.key === "Escape") {
        e.preventDefault();
        this.slash.hidden = true;
        return;
      }
    }
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      if (this.dictation.beforeSubmit()) return;
      this.submit(e.metaKey || e.ctrlKey);
    }
    // Backspace in an empty line takes the last picture back.
    if (e.key === "Backspace" && !e.isComposing && this.images.length && !this.input.value && this.input.selectionStart === 0) {
      e.preventDefault();
      this.removeImage(this.images.at(-1));
    }
  }

  submit(queue) {
    const typed = this.input.value.trim();
    if (!typed && !this.images.length && !this.hasChips()) return;
    const command = typed.startsWith("/");
    const context = command || !this.hasChips() ? null : takeChips(this.chatId());
    // A command takes no pictures: they stay for the next message.
    const images = command ? [] : this.takeImages();
    // A picture alone says its file name, which also names the chat.
    const text = typed || images.map((i) => baseName(i.path)).join(", ");
    const options = { images, named: !typed, ...(context ? { context } : {}) };
    this.input.value = "";
    this.changed();
    const view = command && viewForCommand(text, this.api.project?.());
    if (view) return this.api.openView(view.id);
    // The chat around the composer hears that a message went (its reader gives way to the reply).
    this.form.dispatchEvent(new Event("ark:sent", { bubbles: true }));
    // A queued message stays the saved draft until it is sent (the queue lives in this window).
    const waits = this.running && (command || queue || images.length || context);
    // Otherwise the saved draft empties, as typing would, so a sent message does not come back.
    if (!waits) this.saved();
    if (!this.running) return this.api.submit(text, options);
    if (command) {
      this.enqueue(text);
      return;
    }
    if (queue || images.length || context) this.enqueue(text, images, !typed, context);
    else this.api.steer(text);
  }

  /// Tells the draft keepers what the field holds now.
  saved() {
    this.input.dispatchEvent(new Event("input"));
  }

  enqueue(text, images = [], named = false, context = null) {
    this.queue.push({ text, images, named, ...(context ? { context } : {}) });
    this.paintQueue();
  }

  /// A message sent into the running turn, shown here until the agent reads it.
  steering(text) {
    (this.steers ||= []).push(text);
    this.paintQueue();
  }

  delivered(text) {
    const i = (this.steers || []).indexOf(text);
    if (i >= 0) this.steers.splice(i, 1);
    this.paintQueue();
  }

  clearSteering() {
    this.steers = [];
    this.paintQueue();
  }

  /// Messages to send after the turn: `first` (steering that came too late) goes ahead.
  takeNext(first = []) {
    this.queue = [...first.map((text) => ({ text, images: [], named: false })), ...this.queue];
    const next = this.queue.shift();
    this.paintQueue();
    // The last queued message leaves: the saved draft is what the field holds now.
    if (next && !this.queue.length) this.saved();
    return next;
  }

  paintQueue() {
    clear(this.queueEl);
    for (const [i, q] of (this.steers || []).entries()) {
      this.queueEl.append(h("div.queued.steer", { style: { "--i": i } },
        h("span.queued-k", "Sending"),
        h("span.queued-t", clip(q, 120))));
    }
    this.queue.forEach((q, i) => {
      const drop = () => {
        this.queue.splice(i, 1);
        for (const image of q.images) if (image.url) URL.revokeObjectURL(image.url);
        q.context?.kept();
        this.paintQueue();
      };
      const item = h("div.queued", { style: { "--i": i } },
        h("span.queued-k", "Queued"),
        ...q.images.map((image) => h("span.queued-thumb", thumb(this.api, image, { keep: true }))),
        h("span.queued-t", clip(q.text, 120)),
        !q.text.startsWith("/") && !q.images.length && !q.context && this.running
          ? h("button.link", { title: "Send into the running turn", onclick: () => { this.queue.splice(i, 1); this.paintQueue(); this.api.steer(q.text); } }, "Send now")
          : null,
        h("button.icon-btn.small", { title: "Remove", "aria-label": "Remove", onclick: drop }, icon("x")));
      this.queueEl.append(item);
    });
  }

  // ---- slash completion ----------------------------------------------------------------------

  updateSlash() {
    const v = this.input.value;
    const m = v.match(/^\/(\S*)$/);
    if (!m) {
      this.slash.hidden = true;
      return;
    }
    const q = m[1].toLowerCase();
    const remote = this.api.summary()?.place || this.api.pendingPlace?.();
    const items = this.commands.filter((c) => (this.runsPicked || !remote || c.remote)
      && (c.name.startsWith(q) || c.aliases.some((a) => a.startsWith(q))));
    if (!items.length) {
      this.slash.hidden = true;
      return;
    }
    clear(this.slash);
    for (const c of items.slice(0, 12)) {
      const row = h("div.slash-item", { "data-name": c.name },
        h("span.slash-name", `/${c.name}`, c.usage ? h("span.slash-usage", ` ${c.usage}`) : null),
        h("span.slash-sum", c.summary));
      row.addEventListener("mousedown", (e) => {
        e.preventDefault();
        this.pick(c.name);
      });
      this.slash.append(row);
    }
    this.slashIndex = Math.min(this.slashIndex, items.length - 1);
    this.slash.hidden = false;
    this.paintSlash();
  }

  pick(name) {
    if (!this.runsPicked) return this.set(`/${name} `);
    this.input.value = `/${name}`;
    this.submit();
  }

  commandAvailable(text) {
    if (!this.api.summary()?.place && !this.api.pendingPlace?.()) return true;
    const word = text.trim().slice(1).split(/\s+/, 1)[0].toLowerCase();
    const command = this.commands.find((c) => c.name === word || c.aliases.includes(word));
    return !!command?.remote;
  }

  paintSlash() {
    [...this.slash.children].forEach((c, i) => c.setAttribute("aria-selected", String(i === this.slashIndex)));
  }

  // ---- model ---------------------------------------------------------------------------------

  /// Models grouped by backend: subscriptions, local Ollama, and APIs that have a key. A backend
  /// that is not ready shows the command that fixes it. The list is fetched on every open, so
  /// signing in elsewhere shows up the next time the menu opens.
  async modelMenu(anchor = this.model) {
    const open = document.querySelector(".popover.models-pop.open");
    if (open) return open.close();
    const picker = registry.modelPicker;
    if (picker) {
      const el = h("div.model-picker");
      const menu = this.api.popover(anchor, [el], { above: true });
      menu.classList.add("models-pop");
      try {
        // Closing returns to the message, so Enter sends what waited for a model.
        picker.render(el, {
          close: () => { menu.close(); this.focus(); },
          current: this.modelDescription,
          choose: this.api.chooseModel,
        });
      } catch (e) {
        console.error(e);
        el.append(h("div.menu-sub.pad", String(e)));
      }
      return;
    }
    const body = h("div.models");
    const input = h("input.menu-input", { placeholder: "Other model, e.g. ollama:qwen3:4b", "aria-label": "Model" });
    const menu = this.api.popover(anchor, [body, h("div.menu-sep"), input], { above: true });
    menu.classList.add("models-pop");
    let effortPage = null;
    let inlineError = null;
    const pick = async (spec) => {
      inlineError = null;
      try {
        if (this.api.pendingPlace?.() && !this.api.summary()?.place) {
          this.pendingModel = spec;
          this.setModel(spec.replace(":", " "));
          menu.close();
          this.focus();
          return;
        }
        await this.api.call("model", { spec });
        menu.close();
        this.focus();
      } catch (err) {
        inlineError = `Could not use ${spec}. ${err.message}`;
        paint(this.backends || []);
      }
    };
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && input.value.trim()) pick(input.value.trim());
    });
    // A chat on another computer: its models, keys and programs are that computer's.
    const place = this.api.summary()?.place?.name || this.api.pendingPlace?.() || null;
    const loadBackends = () => place && !this.api.summary()?.place
      ? this.api.call("place_models", { place })
      : this.api.call("models");
    if (this.backendsFor !== place) this.backends = null;
    this.backendsFor = place;
    const paint = (backends) => {
      clear(body);
      if (effortPage) {
        const { backend: b, model: m } = effortPage;
        const head = h("div.model-head",
          h("button.icon-btn.small", { type: "button", "aria-label": `${b.label} models`, onclick: () => { effortPage = null; inlineError = null; paint(backends); } }, icon("arrow-left")),
          h("span.model-name", m.label || m.id));
        body.append(head);
        const choices = [{ id: null, label: "Default", hint: m.default_effort }, ...(m.efforts || []).map((e) => ({ id: e, label: e.charAt(0).toUpperCase() + e.slice(1) }))];
        for (const effort of choices) {
          const spec = `${b.provider}:${m.id}${effort.id ? `@${effort.id}` : ""}`;
          body.append(h("button.menu-item.model-item", { onclick: () => pick(spec) },
            h("span", effort.label), effort.hint ? h("span.menu-sub", effort.hint) : null));
        }
        if (inlineError) body.append(h("div.menu-sub.pad.model-error", { role: "alert" }, inlineError));
        return;
      }
      const current = this.model.textContent;
      for (const b of backends) {
        if (b.kind === "api" && !b.ready && !this.canSaveKeys && !place) continue;
        const group = h("div.model-group",
          h("div.model-head",
            h("span.model-dot", { "data-ok": String(b.ready) }),
            h("span.model-name", b.label),
            h("span.menu-sub", b.detail)));
        if (b.ready) {
          for (const m of chatOptions(b)) {
            const here = current === `${b.provider} ${m.id}` || current.startsWith(`${b.provider} ${m.id}@`);
            // A click applies the model with its default level; the level is a second step.
            const choose = h("button.menu-item.model-item", { "aria-current": here ? "true" : null, onclick: () => { if (here) { menu.close(); this.focus(); } else pick(`${b.provider}:${m.id}`); } },
              h("span", m.label || m.id),
              b.per_use?.includes(m.id) ? h("span.menu-sub", "billed per use") : null);
            group.append(m.efforts?.length
              ? h("div.model-split", choose, h("button.icon-btn.small.model-effort", { type: "button", "aria-label": `${m.label || m.id} reasoning level`, onclick: () => {
                effortPage = { backend: b, model: m };
                inlineError = null;
                paint(backends);
              } }, icon("chevron-right")))
              : choose);
          }
        } else if (b.kind === "api") {
          // A key pasted here is checked with the provider and kept in the system's keychain.
          const key = h("input.menu-input.model-key", { type: "password", placeholder: `Paste your ${b.label} key`, "aria-label": `${b.label} key`, autocomplete: "off" });
          const why = h("div.menu-sub.model-key-why");
          key.addEventListener("keydown", async (e) => {
            if (e.key !== "Enter" || !key.value.trim()) return;
            e.stopPropagation();
            key.disabled = true;
            why.textContent = "Checking the key…";
            try {
              if (place) await this.api.call("place_key", { place, provider: b.provider, key: key.value.trim() });
              else await this.api.call("api_key_save", { provider: b.provider, key: key.value.trim() });
              this.backends = await loadBackends();
              paint(this.backends);
            } catch (err) {
              key.disabled = false;
              why.textContent = err.message;
              key.select();
            }
          });
          group.append(h("div.model-fix", key), why);
          // The key this computer keeps goes there only when the person asks.
          if (place && this.savedKeys?.includes(b.provider)) {
            group.append(h("div.model-fix", h("button.btn.small", { type: "button", onclick: async (e) => {
              e.target.disabled = true;
              why.textContent = "Checking the key…";
              try {
                await this.api.call("place_key", { place, provider: b.provider });
                this.backends = await loadBackends();
                paint(this.backends);
              } catch (err) {
                e.target.disabled = false;
                why.textContent = err.message;
              }
            } }, `Use ${this.api.hereName?.() || "this computer"}'s key`)));
          }
        } else if (place && b.step && this.api.summary()?.place) {
          // The program's own step, run there in a terminal shown here.
          group.append(h("div.model-fix", h("button.btn.small.primary", { type: "button", onclick: () => {
            menu.close();
            programSheet(this.api, b, place, () => { this.backends = null; });
          } }, b.step === "install" ? "Install" : "Sign in")));
        } else if (place && b.step) {
          group.append(h("div.model-fix", h("span.menu-sub", "Set up after this chat starts")));
        } else if (b.fix) {
          group.append(h("div.model-fix",
            h("code", b.fix),
            h("button.icon-btn.small", { title: "Copy", "aria-label": "Copy command", onclick: () => navigator.clipboard?.writeText(b.fix).then(() => this.api.toast("Copied. Run it in a terminal, then reopen this menu.")) }, icon("copy"))));
        }
        body.append(group);
      }
      if (inlineError) body.append(h("div.menu-sub.pad.model-error", { role: "alert" }, inlineError));
    };
    if (this.backends) paint(this.backends);
    else body.append(h("div.menu-sub.pad", "Checking models…"));
    try {
      let keys;
      [this.backends, keys] = await Promise.all([
        loadBackends(),
        this.api.call("api_keys").catch(() => ({})),
      ]);
      this.canSaveKeys = !!keys.can_save;
      this.savedKeys = keys.saved || [];
      paint(this.backends);
    } catch (err) {
      if (!this.backends) {
        clear(body);
        body.append(h("div.menu-sub.pad", err.message));
      }
    }
    input.focus();
  }
}
