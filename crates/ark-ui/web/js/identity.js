// Who the person is talking to. In the title bar, one capsule holds the face and the name and
// opens the side pane with the face, the name, a short description, the model, the computer and
// the folder (BRAND.md section 13). A round button beside it opens the chats with the same agent.
//
// An identity is plain data an app or the chat itself supplies:
//   { name, title?, description?, avatar(size) -> Node,
//     model?: { label, mark?() -> Node, disabled?, open(anchor) },
//     rename?(name) -> Promise, pet?: { open(anchor) },
//     computer?: { name, open?(anchor) }, folder?: { name, path?, open?(anchor) },
//     asks?: () => [{ id, label, name, open(anchor) }] (where it asks before acting, read when the pane draws),
//     apps?: { kind, value, open(anchor), revoke() } (an agent's use of apps on its own, unattended.js),
//     appsFor?: () => apps (the same, read when the details pane draws),
//     agent?: { name, project, conversation, program }, chats?: false }
// `chats: false` (a group's one chat): no chats button. The capsule says `name`; `title` (the
// chat's title) is the pane's Name row when there is no agent. The pane's Name row renames what
// `rename` names: the agent, or the chat when there is no agent.

import { h, icon, clear } from "./dom.js";
import { appsRow } from "./unattended.js";

export const DETAILS = "chat-details";

export class Identity {
  /// `recent(anchor, { keyboard })` opens the recent chats menu under the chats button.
  constructor(api, current, recent) {
    this.api = api;
    this.current = current;
    this.face = h("span.identity-face-mark", { "aria-hidden": "true" });
    this.name = h("span.identity-name");
    this.titleButton = h("button.identity-title-btn", {
      type: "button", id: "chat-identity", "aria-expanded": "false", onclick: () => this.toggle(),
    }, this.face, this.name);
    this.chatsButton = h("button.icon-btn.round.identity-chats-btn", {
      type: "button", "aria-haspopup": "menu", "aria-expanded": "false", "aria-label": "Chats", title: "Chats",
      onclick: (event) => this.openRecent(event.detail === 0),
      onkeydown: (event) => {
        if (event.key !== "ArrowDown") return;
        event.preventDefault();
        this.openRecent(true);
      },
    }, icon("clock"));
    this.recent = recent;
    this.chip = h("div.identity-chip", this.titleButton, this.chatsButton);
    this.redraws = new Set();
  }

  /// The chip for `identity`, to sit where the title text was; null when the view has none.
  draw(identity) {
    if (!identity) {
      if (this.api.panelOpen?.(DETAILS)) this.api.closePanel(DETAILS);
      this.chip.remove();
      for (const redraw of this.redraws) redraw(null);
      return null;
    }
    clear(this.face).append(identity.avatar(24));
    this.name.textContent = identity.name;
    this.titleButton.setAttribute("aria-label", `${identity.name}: details`);
    this.titleButton.setAttribute("aria-expanded", String(!!this.api.panelOpen?.(DETAILS)));
    this.titleButton.title = identity.title && identity.title !== identity.name ? identity.title : identity.name;
    // A conversation with one chat (a group) has no other chats to open.
    this.single = identity.chats === false;
    this.chatsButton.hidden = this.single;
    for (const redraw of this.redraws) redraw(identity);
    return this.chip;
  }

  openRecent(keyboard) {
    if (this.single) return this.toggle();
    this.chatsButton.setAttribute("aria-expanded", "true");
    const closed = () => this.chatsButton.setAttribute("aria-expanded", "false");
    if (!this.recent?.(this.chatsButton, { keyboard, onClose: closed })) closed();
  }

  toggle() {
    const open = this.api.panelOpen?.(DETAILS);
    if (open) this.api.closePanel(DETAILS);
    else this.api.openPanel(DETAILS);
    queueMicrotask(() => this.titleButton.setAttribute("aria-expanded", String(!!this.api.panelOpen?.(DETAILS))));
  }

  /// The pane's content: face, name, description, then the model, the title and the folder as rows.
  panel(el) {
    el.classList.add("identity-panel");
    let drawn = "";
    let latest = null;
    let latestApps = null;
    let latestAsks = [];
    const draw = (identity) => {
      latest = identity;
      // Same data, same pane: a redraw would drop the focus on a row and detach its open menu.
      const model = identity?.model;
      const folder = identity?.folder;
      const computer = identity?.computer;
      const apps = identity?.apps || identity?.appsFor?.() || null;
      latestApps = apps;
      const asks = latestAsks = identity?.asks?.() || [];
      const named = identity ? (identity.agent ? identity.name : identity.title || identity.name) : "";
      const sig = identity ? JSON.stringify([identity.name, identity.description, model?.label, model?.disabled, model?.disabledReason, !!model?.mark,
        named, !!identity.rename, !!identity.pet, computer?.name, !!computer?.open, folder?.name, folder?.path, !!folder?.open, identity.look, apps?.kind, apps?.value, asks.map((a) => [a.id, a.label, a.name])]) : "";
      if (sig === drawn && el.firstChild) return;
      drawn = sig;
      const focused = el.contains(document.activeElement) ? document.activeElement.dataset.row : null;
      clear(el);
      if (!identity) return;
      el.append(...[
        identity.pet
          ? h("button.identity-face.identity-pet", { type: "button", "aria-label": "Pet", "aria-haspopup": "dialog", "data-row": "pet",
            onclick: (event) => latest?.pet?.open(event.currentTarget) }, identity.avatar(72))
          : h("div.identity-face", identity.avatar(72)),
        h("h2.identity-title", identity.name),
        identity.description && identity.description !== identity.name ? h("p.identity-description", identity.description) : null,
        h("div.identity-card", ...[h("button.identity-row", {
          type: "button", disabled: !identity.rename, "data-row": "name", "aria-label": `Name: ${named}${identity.rename ? ", rename" : ""}`,
          onclick: (event) => this.rename(event.currentTarget, latest),
        }, h("span.identity-row-label", "Name"), h("span.identity-row-value", h("span", named))),
        model ? h("button.identity-row", {
          type: "button", "aria-haspopup": "menu", disabled: !!model.disabled, title: model.disabled ? model.disabledReason : null, "data-row": "model",
          onclick: (event) => latest?.model?.open(event.currentTarget),
        },
          h("span.identity-row-label", "Model"),
          h("span.identity-row-value", model.mark?.() || null, h("span", model.label), icon("chevron-down"))) : null,
        computer ? h("button.identity-row", {
          type: "button", "aria-haspopup": computer.open ? "menu" : null, disabled: !computer.open, "data-row": "computer",
          onclick: (event) => latest?.computer?.open?.(event.currentTarget),
        },
          h("span.identity-row-label", "Computer"),
          h("span.identity-row-value", h("span", computer.name), computer.open ? icon("chevron-down") : null)) : null,
        folder ? h("button.identity-row", {
          type: "button", "aria-haspopup": folder.open ? "menu" : null, disabled: !folder.open, title: folder.path || null, "data-row": "folder",
          onclick: (event) => latest?.folder?.open?.(event.currentTarget),
        },
          h("span.identity-row-label", "Folder"),
          h("span.identity-row-value", h("span", folder.name), folder.open ? icon("chevron-down") : null)) : null,
        ...asks.map((ask) => h("button.identity-row.identity-asks", {
          type: "button", "aria-haspopup": "menu", "data-row": ask.id,
          onclick: (event) => latestAsks.find((a) => a.id === ask.id)?.open(event.currentTarget),
        },
          h("span.identity-row-label", ask.label),
          h("span.identity-row-value", h("span", ask.name), icon("chevron-down")))),
        apps ? appsRow({ ...apps, open: (anchor) => latestApps?.open(anchor), revoke: () => latestApps?.revoke() }) : null,
        ].filter(Boolean)),
      ].filter(Boolean));
      if (focused) el.querySelector(`[data-row="${focused}"]`)?.focus({ preventScroll: true });
    };
    this.redraws.add(draw);
    draw(this.current());
    return { dispose: () => this.redraws.delete(draw) };
  }

  /// The Name row turns into a field: Enter or leaving it saves, Escape keeps the old name.
  rename(row, identity) {
    if (!identity?.rename) return;
    // What the row shows now: a rename just made is there before the pane draws again.
    const before = row.querySelector(".identity-row-value > span")?.textContent || "";
    const input = h("input.identity-input", { value: before, "aria-label": "Name", maxlength: "120" });
    const editing = h("div.identity-row.editing", h("span.identity-row-label", "Name"), input);
    row.replaceWith(editing);
    input.focus();
    input.select();
    let done = false;
    const finish = async (save) => {
      if (done) return;
      done = true;
      const text = input.value.trim();
      const value = row.querySelector(".identity-row-value > span");
      const changed = save && text && text !== before;
      if (changed) value.textContent = text;
      editing.replaceWith(row);
      row.focus({ preventScroll: true });
      if (!changed) return;
      try {
        await identity.rename(text);
      } catch (error) {
        value.textContent = before;
        this.api.toast(error.message || String(error));
      }
    };
    input.addEventListener("keydown", (event) => {
      event.stopPropagation();
      if (event.key === "Enter") { event.preventDefault(); void finish(true); }
      if (event.key === "Escape") void finish(false);
    });
    input.addEventListener("blur", () => void finish(true));
  }
}
