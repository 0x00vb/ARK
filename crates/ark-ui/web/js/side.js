// The side pane as the place where one thing opens: the same pane an agent's details use. A view
// shows its own element there and hears when the person closes it.

export const ITEM = "item-details";

export class Side {
  constructor(ark) {
    this.ark = ark;
    this.element = null;
    this.host = null;
    this.closed = null;
    this.owner = null;
    ark.panel({ id: ITEM, title: "Details", icon: "board", builtin: true, render: (host) => this.render(host) });
  }

  render(host) {
    this.host = host;
    if (this.element) host.replaceChildren(this.element);
    return { dispose: () => {
      this.host = null; this.element = null; this.owner = null;
      const heard = this.closed;
      this.closed = null;
      heard?.();
    } };
  }

  /// `owner` is the view that shows it: only it can take it away. Another view's comes in its place.
  show(owner, element, closed) {
    const before = this.owner !== owner ? this.closed : null;
    Object.assign(this, { owner, element, closed });
    before?.();
    if (this.host && this.host.firstChild !== element) this.host.replaceChildren(element);
    if (!this.ark.panelOpen(ITEM)) this.ark.openPanel(ITEM);
  }

  hide(owner) {
    if (!this.element || this.owner !== owner) return;
    this.closed = null;
    void this.ark.closePanel(ITEM);
  }
}
