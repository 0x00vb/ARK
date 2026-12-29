// The side pane as the place where one thing opens: the same pane an agent's details use. A view
// shows its own element there and hears when the person closes it.

export const ITEM = "item-details";

export class Side {
  constructor(ark) {
    this.ark = ark;
    this.element = null;
    this.host = null;
    this.closed = null;
    ark.panel({ id: ITEM, title: "Details", icon: "board", builtin: true, render: (host) => this.render(host) });
  }

  render(host) {
    this.host = host;
    if (this.element) host.replaceChildren(this.element);
    return { dispose: () => {
      this.host = null; this.element = null;
      const heard = this.closed;
      this.closed = null;
      heard?.();
    } };
  }

  show(element, closed) {
    this.element = element;
    this.closed = closed;
    if (this.host && this.host.firstChild !== element) this.host.replaceChildren(element);
    if (!this.ark.panelOpen(ITEM)) this.ark.openPanel(ITEM);
  }

  hide() {
    if (!this.element) return;
    this.closed = null;
    void this.ark.closePanel(ITEM);
  }

  contains(node) {
    return !!this.element?.contains(node);
  }
}
