// The side pane as the place where one thing opens: the same pane an agent's details use. A view
// shows its own element there and hears when the person closes it.

import { h } from "./dom.js";

export const ITEM = "item-details";

export class Side {
  constructor(ark) {
    this.ark = ark;
    this.element = null;
    this.host = null;
    this.closed = null;
    this.owner = null;
    /// The shown element's own buttons (`element.head`), beside the pane's Close.
    this.actions = h("span.pane-acts");
    ark.panel({ id: ITEM, title: "Details", icon: "board", builtin: true, render: (host) => this.render(host) });
  }

  render(host) {
    this.host = host;
    if (this.element) this.put(this.element);
    // Closed by the person: it goes, or the view's next drawing would bring it back.
    const closed = () => queueMicrotask(() => void this.ark.closePanel(ITEM));
    return { actions: this.actions, closed, dispose: () => {
      this.element?.flush?.();
      this.host = null; this.element = null; this.owner = null;
      const heard = this.closed;
      this.closed = null;
      heard?.();
    } };
  }

  put(element) {
    this.host.replaceChildren(element);
    // Another thing starts at its top, not where the one before was read to.
    this.host.closest(".pane-body")?.scrollTo(0, 0);
    this.actions.replaceChildren(...(element.head ? [element.head] : []));
  }

  /// `owner` is the view that shows it: only it can take it away. Another view's comes in its place.
  show(owner, element, closed) {
    const before = this.owner !== owner ? this.closed : null;
    if (this.element !== element) this.element?.flush?.();
    Object.assign(this, { owner, element, closed });
    before?.();
    if (this.host && this.host.firstChild !== element) this.put(element);
    if (!this.ark.panelOpen(ITEM)) this.ark.openPanel(ITEM);
  }

  hide(owner) {
    if (!this.element || this.owner !== owner) return;
    this.closed = null;
    void this.ark.closePanel(ITEM);
  }
}
