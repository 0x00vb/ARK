// A document an agent names in the chat opens here, in place of the thread. The composer stays
// below, so the person can answer while reading. Other files open in the side pane.

import { h, icon, clear } from "./dom.js";
import { kindOf, shownName } from "./file.js";

const KINDS = new Set(["markdown", "document", "pdf"]);

/// Whether a file of the project reads in the reader, from its name.
export const readable = (path) => KINDS.has(kindOf(path));

/// The project path a link or card names, as `openFile` takes it.
export const projectPath = (path) => String(path).replace(/^\.\//, "");

const FIELD = "input, textarea, select, [contenteditable=true], [contenteditable='']";

export class Reader {
  /// `surface`: the chat's `.chat-surface`. `covered`: what the reader hides while open (the
  /// thread's scroller and its arrow), made inert so neither keys nor a screen reader reach them.
  constructor(surface, api, covered) {
    this.api = api;
    this.covered = covered;
    this.view = null;
    this.opener = null;
    this.title = h("span.reader-title");
    this.closeBtn = h("button.icon-btn.reader-close", { type: "button", title: "Close", "aria-label": "Close", onclick: () => this.close() }, icon("x"));
    this.body = h("div.reader-body");
    // Focusable, so a click on its title or margins keeps the keys here.
    this.el = h("section.reader", { role: "region", tabindex: "-1", hidden: true }, h("header.reader-head", this.title, this.closeBtn), this.body);
    this.surface = surface;
    surface.append(this.el);
    // Esc leaves a field inside the document first; the next one closes. It never reaches the
    // window, where it would deny a question or stop the turn.
    this.el.addEventListener("keydown", (e) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      e.preventDefault();
      e.stopPropagation();
      if (e.target.closest?.(FIELD)) return this.closeBtn.focus({ preventScroll: true });
      this.close();
    });
    // A message sent while reading: the thread comes back to show the reply.
    surface.addEventListener("ark:sent", () => this.close());
  }

  /// Shows `path`, in place of any document already open. `title`: the words that named it.
  open(path, { opener = null, title = "" } = {}) {
    path = projectPath(path);
    this.view?.dispose?.();
    clear(this.body);
    this.opener = opener;
    this.title.textContent = title.trim() || shownName(path);
    this.el.setAttribute("aria-label", this.title.textContent);
    for (const el of this.covered) el.inert = true;
    this.el.hidden = false;
    this.view = this.api.mountFile(this.body, path);
    this.closeBtn.focus({ preventScroll: true });
  }

  close() {
    if (this.el.hidden) return;
    this.view?.dispose?.();
    this.view = null;
    this.el.hidden = true;
    clear(this.body);
    for (const el of this.covered) el.inert = false;
    // The opener may be gone (the turn drew its files again): the composer takes the keys.
    const back = this.opener?.isConnected && !this.opener.disabled ? this.opener : this.surface.querySelector("form.composer textarea");
    back?.focus({ preventScroll: true });
    this.opener = null;
  }
}
