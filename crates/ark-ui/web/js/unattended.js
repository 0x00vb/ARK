// The Details row that lets an agent use apps on its own in runs nobody watches (ADR 0157).
// Off until the person turns it on. The grant is held by the runtime: this file only reads it,
// shows its state and sends the person's three choices (apps, sends a day, how long) or a revoke.
//
//   const apps = new Unattended({ call, popover, toast, changed });
//   apps.row({ project, name })  ->  null (nothing to show yet, or no computer to use)
//                                    | { kind: "off" | "on" | "expired", value, open(anchor), revoke() }

import { h, icon } from "./dom.js";

export const LENGTHS = [7, 30, 90];
export const DEFAULT_LENGTH = 30;
export const DEFAULT_SENDS = 12;

/// "Until Dec 31", with the year when it is not this one.
export function untilText(ms, now = Date.now()) {
  const date = new Date(ms);
  const options = { month: "short", day: "numeric" };
  if (date.getFullYear() !== new Date(now).getFullYear()) options.year = "numeric";
  return `Until ${date.toLocaleDateString(undefined, options)}`;
}

/// What the row says for a grant the runtime returned (or null).
export function rowState(grant, now = Date.now()) {
  if (!grant) return { kind: "off", value: "Off" };
  if (grant.expires_ms <= now) return { kind: "expired", value: "Expired" };
  return { kind: "on", value: untilText(grant.expires_ms, now) };
}

const key = (agent) => `${agent.project}\n${agent.name}`;

export class Unattended {
  constructor({ call, popover, toast, changed }) {
    this.call = call;
    this.popover = popover;
    this.toast = toast;
    this.changed = changed;
    this.cache = new Map();
  }

  /// The row for `agent`; reads its grant the first time and redraws when it arrives.
  row(agent) {
    const entry = this.cache.get(key(agent));
    if (!entry) {
      this.cache.set(key(agent), { loading: true });
      void this.load(agent);
      return null;
    }
    if (entry.loading || !entry.computer) return null;
    return {
      ...rowState(entry.grant),
      open: (anchor) => this.edit(anchor, agent),
      revoke: () => this.revoke(agent),
    };
  }

  async load(agent) {
    let entry;
    try {
      const read = await this.call("computer_unattended_get", { project: agent.project, agent: agent.name });
      entry = { grant: read.grant || null, apps: read.apps || [], computer: !!read.computer };
    } catch {
      // An agent on another computer, or a runtime without this call: no row.
      entry = { computer: false };
    }
    this.cache.set(key(agent), entry);
    this.changed();
  }

  async revoke(agent) {
    const entry = this.cache.get(key(agent));
    try {
      await this.call("computer_unattended_revoke", { project: agent.project, agent: agent.name });
    } catch (error) {
      this.toast(error.message || String(error));
      return;
    }
    this.cache.set(key(agent), { ...entry, grant: null });
    this.changed();
  }

  /// The editor under the row: the apps, sends a day, how long, and Allow.
  edit(anchor, agent) {
    const entry = this.cache.get(key(agent)) || {};
    const grant = entry.grant;
    const chosen = new Set(grant?.apps || []);
    let length = DEFAULT_LENGTH;
    const listed = (entry.apps || []).length > 0;

    const allow = h("button.btn.primary", { type: "button", "data-act": "allow", onclick: () => void save() }, "Allow");
    const typed = h("input.menu-input", { placeholder: "App names, separated by commas", "aria-label": "Apps", spellcheck: "false", value: [...chosen].join(", ") });
    const sends = h("input.menu-input", {
      type: "number", inputmode: "numeric", min: "1", max: "100", "aria-label": "Sends per day", value: String(grant?.sends_per_day || DEFAULT_SENDS),
    });
    const apps = () => (listed ? [...chosen] : typed.value.split(",").map((name) => name.trim()).filter(Boolean));
    const ready = () => { allow.disabled = apps().length === 0; };

    const appItems = listed
      ? [...new Set([...entry.apps, ...chosen])].map((name) => {
        const item = h("button.menu-item", {
          type: "button", role: "menuitemcheckbox", "aria-checked": String(chosen.has(name)), "aria-current": chosen.has(name) ? "true" : null, "data-app": name,
          onclick: () => {
            if (chosen.has(name)) chosen.delete(name); else chosen.add(name);
            item.setAttribute("aria-checked", String(chosen.has(name)));
            if (chosen.has(name)) item.setAttribute("aria-current", "true"); else item.removeAttribute("aria-current");
            ready();
          },
        }, h("span", name));
        return item;
      })
      : [typed];
    typed.addEventListener("input", ready);

    const lengthItems = LENGTHS.map((days) => {
      const item = h("button.menu-item", {
        type: "button", role: "menuitemradio", "aria-checked": String(days === length), "aria-current": days === length ? "true" : null, "data-days": String(days),
        onclick: () => {
          length = days;
          for (const other of lengthItems) {
            const on = other === item;
            other.setAttribute("aria-checked", String(on));
            if (on) other.setAttribute("aria-current", "true"); else other.removeAttribute("aria-current");
          }
        },
      }, h("span", `${days} days`));
      return item;
    });

    const menu = this.popover(anchor, [
      h("div.menu-head", "Apps"), ...appItems,
      h("div.menu-sep"), h("div.menu-head", "Sends per day"), sends,
      h("div.menu-sep"), h("div.menu-head", "For"), ...lengthItems,
      h("div.menu-sep"), h("div.menu-actions", allow),
    ]);
    ready();

    const save = async () => {
      const count = Math.round(Number(sends.value));
      if (!(count >= 1 && count <= 100)) { sends.focus(); return; }
      allow.disabled = true;
      try {
        const set = await this.call("computer_unattended_set", {
          project: agent.project, agent: agent.name, apps: apps(), days: length, sends_per_day: count,
        });
        this.cache.set(key(agent), { ...entry, grant: set.grant });
        menu.close?.();
        this.changed();
      } catch (error) {
        this.toast(error.message || String(error));
        ready();
      }
    };
    return menu;
  }
}

/// The Details card's row for `apps` (what `Unattended.row` returned).
export function appsRow(apps) {
  const main = h("button.identity-row-main", {
    type: "button", "aria-haspopup": "menu", "data-row": "apps",
    onclick: (event) => apps.open(event.currentTarget.closest(".identity-row")),
  },
  h("span.identity-row-label", "Use apps on its own"),
  h("span.identity-row-value", h("span", apps.value), icon("chevron-down")));
  const revoke = apps.kind === "off" ? null
    : h("button.btn.ghost.small.identity-revoke", {
      type: "button", "data-act": "revoke", "aria-label": "Revoke use of apps on its own", onclick: () => apps.revoke(),
    }, "Revoke");
  return h("div.identity-row.split", { "data-kind": apps.kind }, main, revoke);
}
