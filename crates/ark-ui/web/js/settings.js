// Settings: the app's and the account's configuration, as pages in the main column. Each page
// holds one or more sections: those apps register with `ark.setting`, and ARK's own. A section
// names its page (`page`), is `advanced`, or is a page of its own. A project's own settings
// (name, folder) are in its menu in the sidebar.

import { h, icon, clear } from "./dom.js";
import { registry } from "./ext.js";

export const SETTINGS = "ark:settings";

/// The pages that hold several sections.
const SHARED = {
  general: { title: "General", icon: "settings" },
  agents: { title: "Agents", icon: "users" },
  advanced: { title: "Advanced", icon: "code" },
};
/// The order of the pages; an app's own come before them, Advanced closes the list.
const ORDER = ["account", "general", "agents", "vault", "models", "usage", "computers", "devices", "advanced"];
const PARTS = ["appearance", "startup", "instructions", "permissions", "updates"];

const byOrder = (order) => (a, b) => order.indexOf(a.id) - order.indexOf(b.id);

/// The pages, each `{ id, title, icon, parts }`. An app's sections come first, then ARK's.
function pages() {
  const all = [...registry.settings.values()];
  const own = all.filter((s) => s.builtin).sort((a, b) => a.title.localeCompare(b.title));
  const out = new Map();
  for (const s of [...all.filter((s) => !s.builtin), ...own]) {
    const id = s.advanced ? "advanced" : Object.hasOwn(SHARED, s.page) ? s.page : s.id;
    if (!out.has(id)) out.set(id, { id, title: s.title, icon: s.icon || "settings", ...SHARED[id], parts: [] });
    out.get(id).parts.push(s);
  }
  const list = [...out.values()].sort(byOrder(ORDER));
  for (const page of list) page.parts.sort(byOrder(PARTS));
  return list;
}

export const settingsView = {
  id: SETTINGS,
  title: "Settings",
  render(el, params) {
    el.classList.add("settings");
    const list = h("nav.settings-list", { "aria-label": "Settings" });
    const body = h("div.settings-body");
    el.append(list, body);
    let current = null;
    /// The sections drawn, by id: `{ section, el, ctl }`.
    let drawn = new Map();

    const end = (part) => { try { part.ctl.dispose?.(); } catch (e) { console.error(e); } };
    const draw = (page, section) => {
      const host = h("div.settings-section", { "data-id": section.id });
      const part = { section, ctl: {}, el: h("section.settings-part", page.title === section.title ? null : h("h2.settings-part-title", section.title), host) };
      try {
        part.ctl = section.render(host, window.ark) || {};
      } catch (e) {
        console.error(e);
        host.append(h("p.settings-none", String(e)));
      }
      return part;
    };

    /// Draw what the page holds now: a section registered since joins it, the others stay.
    const fill = (page) => {
      for (const [id, part] of drawn) {
        if (page.parts.includes(part.section)) continue;
        end(part);
        part.el.remove();
        drawn.delete(id);
      }
      page.parts.forEach((section, i) => {
        if (!drawn.has(section.id)) drawn.set(section.id, draw(page, section));
        const { el } = drawn.get(section.id);
        if (body.children[i + 1] !== el) body.insertBefore(el, body.children[i + 1] || null);
      });
    };

    /// Show the page `id` names, or the one that holds the section `id`.
    const pick = (id) => {
      const all = pages();
      const page = all.find((p) => p.id === id || p.parts.some((s) => s.id === id)) || all[0];
      if (!page) {
        clear(body).append(h("p.settings-none", "Nothing to set here."));
        return;
      }
      if (current === page.id) for (const part of drawn.values()) part.ctl.refresh?.();
      else {
        for (const part of drawn.values()) end(part);
        drawn = new Map();
        current = page.id;
        clear(body).append(h("h1.settings-title", page.title));
      }
      fill(page);
      mark(all);
      const part = id !== page.id && page.parts[0].id !== id && drawn.get(id);
      if (part) part.el.scrollIntoView({ block: "start" });
      else el.scrollIntoView({ block: "start" });
    };

    // A list only when there is more than one page.
    const mark = (all) => {
      const held = list.contains(document.activeElement) ? document.activeElement.dataset.page : null;
      clear(list).append(...all.map((p) =>
        h("button.nav-row", { type: "button", "data-page": p.id, "aria-current": String(p.id === current), onclick: () => pick(p.id) },
          h("span.nav-icon", icon(p.icon)), h("span.nav-label", p.title))));
      list.hidden = all.length < 2;
      if (held) list.querySelector(`[data-page="${CSS.escape(held)}"]`)?.focus();
      // On a phone the pages are a row: once it is laid out, the one shown is in view.
      requestAnimationFrame(() => {
        const on = list.querySelector('[aria-current="true"]');
        if (!on) return;
        const row = list.getBoundingClientRect(), at = on.getBoundingClientRect();
        list.scrollLeft += at.left - row.left - (row.width - at.width) / 2;
      });
    };

    pick(params?.section);
    return {
      update: (p) => pick(p?.section || current),
      refresh: () => pick(current),
      focus: () => [...drawn.values()].map((p) => p.ctl.focus?.()).find(Boolean) || null,
      dispose: () => { for (const part of drawn.values()) end(part); },
    };
  },
};

/// On or off, at once.
export function switchControl(name, on, change, { disabled = false } = {}) {
  const input = h("input", { type: "checkbox", role: "switch", checked: on || null, disabled: disabled || null, "aria-label": name });
  input.addEventListener("change", () => change(input.checked));
  return h("label.switch", input, h("span.switch-track"));
}

/// A row of a settings list: what it is on the left, its control on the right.
export function settingRow(title, detail, ...controls) {
  return h("div.plugin-row.setting-row",
    h("div.plugin-main", h("div.plugin-name", title), detail ? h("div.plugin-detail", detail) : null),
    h("div.plugin-actions", ...controls));
}

/// Settings › Appearance: the window's theme (see js/theme.js).
export function registerAppearance(ark) {
  ark.setting({
    id: "appearance",
    title: "Appearance",
    page: "general",
    builtin: true,
    render(el) {
      const modes = [["system", "System"], ["light", "Light"], ["dark", "Dark"]];
      const names = {
        light: "Light", dark: "Dark", "grok-light": "Grok Light", "grok-dark": "Grok Dark", monokai: "Monokai", dracula: "Dracula",
        github: "GitHub", xcode: "Xcode", "solarized-light": "Solarized Light", "solarized-dark": "Solarized Dark", nord: "Nord",
        "tokyo-night": "Tokyo Night", "catppuccin-latte": "Catppuccin Latte", "catppuccin-mocha": "Catppuccin Mocha",
        "gruvbox-light": "Gruvbox Light", "gruvbox-dark": "Gruvbox Dark", "one-dark": "One Dark",
      };
      const group = (name, className) => h(`div.${className}`, { role: "radiogroup", "aria-label": name });
      const modeGroup = group("Mode", "appearance-mode-grid");
      const paletteGroup = group("Palette", "appearance-palette-grid");
      const materialGroup = group("Window style", "appearance-material-grid");
      let pendingFocus = null;
      const preview = (kind) => h("span.appearance-preview", { "data-kind": kind, "aria-hidden": "true" },
        h("span.appearance-preview-rail"),
        h("span.appearance-preview-page", h("i"), h("i"), h("i")));
      const option = (id, label, name, checked, change, kind = id) =>
        h("label.appearance-choice", { "data-palette": id },
          h("input", { type: "radio", name, value: id, checked, onchange: change }),
          preview(kind), h("span.appearance-choice-name", label));
      const draw = () => {
        const focused = pendingFocus || (el.contains(document.activeElement)
          ? { name: document.activeElement.name, value: document.activeElement.value }
          : null);
        pendingFocus = null;
        const now = window.arkTheme?.mode?.() || "system";
        clear(modeGroup).append(...modes.map(([id, label]) =>
          option(id, label, "ark-theme-mode", now === id, () => { pendingFocus = { name: "ark-theme-mode", value: id }; window.arkTheme?.setMode(id); })));
        const currentPalette = window.arkTheme?.palette?.() || document.documentElement.dataset.theme;
        const palettes = window.arkTheme?.palettes?.() || ["light", "grok-light", "github", "xcode", "solarized-light", "catppuccin-latte", "gruvbox-light"];
        clear(paletteGroup).append(...palettes.map((id) =>
          option(id, names[id], "ark-theme-palette", currentPalette === id, () => { pendingFocus = { name: "ark-theme-palette", value: id }; window.arkTheme?.setPalette(id); })));
        const material = window.arkMaterial?.choice() || "solid";
        clear(materialGroup).append(...[["solid", "Solid"], ["translucent", "Translucent"]].map(([id, label]) =>
          option(id, label, "ark-material", material === id, () => { pendingFocus = { name: "ark-material", value: id }; window.arkMaterial?.set(id); }, `material-${id}`)));
        if (focused?.name) el.querySelector(`input[name="${focused.name}"][value="${focused.value}"]`)?.focus();
      };
      const keys = (container) => container.addEventListener("keydown", (e) => {
          if (e.key !== "Home" && e.key !== "End") return;
          e.preventDefault();
          const inputs = [...container.querySelectorAll("input")];
          const input = e.key === "Home" ? inputs[0] : inputs.at(-1);
          input?.focus();
          input?.click();
        });
      [modeGroup, paletteGroup, materialGroup].forEach(keys);
      const themeChanged = () => draw();
      window.addEventListener("ark:theme", themeChanged);
      draw();
      el.classList.add("appearance-settings");
      el.append(modeGroup, h("div.appearance-section", h("h3", "Palette"), paletteGroup));
      if (document.querySelector('.app[data-shell="desktop"][data-os="macos"]'))
        el.append(h("div.appearance-section", h("h3", "Window"), materialGroup));
      return { dispose: () => window.removeEventListener("ark:theme", themeChanged) };
    },
  });
}

/// Settings › Updates: whether ARK restarts on its own to finish an update. Only where the app
/// can (`ark.updates.auto()` is null elsewhere).
export async function registerUpdates(ark) {
  let on = await ark.updates?.auto().catch((e) => { console.error(e); return null; });
  if (on == null) return;
  ark.setting({
    id: "updates",
    title: "Updates",
    page: "general",
    builtin: true,
    render(el) {
      const name = "Update automatically";
      const control = switchControl(name, on, async (want) => {
        try {
          await ark.updates.setAuto(want);
          on = want;
        } catch (e) {
          console.error(e);
          control.querySelector("input").checked = !want;
        }
      });
      el.append(settingRow(name, null, control));
    },
  });
}
