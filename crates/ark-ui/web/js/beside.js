// Side by side (ADR 0162): up to three agents' chats in one window. The view host renders the
// app's `agentConversation` view once per column, each with its own scoped api. The focused
// column answers for the window: title capsule, side pane, keyboard, uploads and Stop.

import { h, icon, agentFace, handOn } from "./dom.js";

const MAX = 3;
/// A column is never narrower than this; when they do not fit, only the focused one shows.
const MIN = 320;
const DRAG = "application/x-ark-agent";

const agentId = (project, name) => `${project}\n${name}`;
const place = (location) => `${location.runtime}\n${location.project}`;

const keptAt = (runtime) => `ark-beside:${runtime}`;
const readKept = (runtime) => {
  try { return JSON.parse(localStorage.getItem(keptAt(runtime)) || "null"); } catch { return null; }
};
/// The agent whose chat was in view last: `{ name, project, conversation? }`, or null.
export const lastShown = (runtime) => { const kept = readKept(runtime); return kept?.columns?.[kept.focused] || null; };

/// `deps`: `locate()` (the window's location), `scoped(location)`, `runtime()`, `rows()` (every
/// agent, or null before they are read), `located(location)` (a saved location checked, or null),
/// `open(row)` (as a sidebar click), `arrive(column)` (the window goes to the column's project), `arriving()` (it has not landed),
/// `focused(agent | null)`, `popover` and `toast`.
export function besideViews(view, el, params, deps) {
  const columns = [];
  /// Instances of columns that were closed or moved to another project: reused, so what waits in
  /// their composer comes back.
  const idle = new Map();
  let focused = null;
  let shown = true;
  let restoring = false;
  let adding = null;
  let saved = "";

  el.classList.add("beside");
  const split = h("button.icon-btn.round.beside-split", { type: "button", title: "Open another chat beside", "aria-label": "Open another chat beside", "aria-haspopup": "menu", hidden: true, onclick: () => menu() }, icon("split"));
  document.querySelector(".top-actions").prepend(split);

  function save() {
    if (restoring) return;
    const agents = columns.filter((c) => c.name);
    const next = JSON.stringify({ focused: Math.max(0, agents.indexOf(focused)), columns: agents.map((c) => ({
      name: c.name, project: c.project, location: c.location,
      conversation: c.instance?.ctl.identity?.()?.agent?.conversation || c.params.conversation || undefined,
    })) });
    if (next === saved) return;
    saved = next;
    try { localStorage.setItem(keptAt(deps.runtime()), next); } catch (error) { console.error(error); }
  }

  function take(location, next, into) {
    const reused = idle.get(place(location))?.pop();
    if (reused) {
      into.append(reused.body);
      reused.ctl.update?.(next);
      reused.ctl.show?.();
      return reused;
    }
    const body = h("div.view.beside-body");
    into.append(body);
    let ctl = {};
    try {
      ctl = view.render(body, next, deps.scoped(location)) || {};
    } catch (error) {
      console.error(error);
      body.append(h("div.insp-empty", String(error)));
    }
    return { body, ctl, at: place(location) };
  }

  function park(instance) {
    instance.ctl.hide?.();
    instance.body.remove();
    if (!idle.has(instance.at)) idle.set(instance.at, []);
    idle.get(instance.at).push(instance);
  }

  function column(next, location, before = null) {
    const head = h("div.beside-head");
    const box = h("section.beside-col", head);
    const col = { box, head, params: next, location, name: next.name || null, project: next.project || location.project, instance: null };
    el.insertBefore(box, before?.box || null);
    columns.splice(before ? columns.indexOf(before) : columns.length, 0, col);
    for (const type of ["pointerdown", "focusin", "dragenter"]) box.addEventListener(type, (e) => {
      if (columns.includes(col) && !e.target.closest(".beside-close")) focus(col, true);
    }, true);
    col.instance = take(location, next, box);
    return col;
  }

  function retarget(col, next, location) {
    col.name = next.name || null;
    col.project = next.project || location.project;
    if (col.instance.at !== place(location)) {
      park(col.instance);
      col.location = location;
      col.params = next;
      col.instance = take(location, next, col.box);
      return;
    }
    col.params = next;
    col.instance.ctl.update?.(next);
  }

  function focus(col, arrive = false) {
    if (col !== focused) {
      focused = col;
      paint();
      deps.focused(col.name ? { name: col.name, project: col.project } : null);
    }
    if (arrive) deps.arrive(col);
  }

  function close(col) {
    const at = columns.indexOf(col);
    if (columns.length < 2 || at < 0) return;
    const held = col.box.contains(document.activeElement);
    columns.splice(at, 1);
    park(col.instance);
    col.box.remove();
    if (focused === col) {
      focused = null;
      focus(columns[Math.min(at, columns.length - 1)], true);
      focused.instance.ctl.focusInput?.();
    } else {
      paint();
      if (held) focused.instance.ctl.focusInput?.();
    }
    save();
  }

  const width = () => el.clientWidth;
  const others = () => {
    const open = new Set(columns.filter((c) => c.name).map((c) => agentId(c.project, c.name)));
    return (deps.rows() || []).filter((row) => !open.has(agentId(row.project, row.name)));
  };
  const room = () => shown && !!focused?.name && columns.length < MAX && width() >= MIN * (columns.length + 1) && others().length > 0;

  function paint() {
    const many = columns.length > 1;
    el.toggleAttribute("data-many", many);
    el.toggleAttribute("data-narrow", many && width() > 0 && width() < MIN * columns.length);
    for (const col of columns) {
      col.box.toggleAttribute("data-focused", col === focused);
      const identity = many ? col.instance?.ctl.identity?.() : null;
      const row = many && col.name ? (deps.rows() || []).find((r) => r.name === col.name && r.project === col.project) : null;
      const name = many ? identity?.name || row?.title || col.name || "New chat" : "";
      const signature = JSON.stringify([many, name, identity?.look ?? row?.look ?? ""]);
      if (col.head.dataset.signature === signature) continue;
      col.head.dataset.signature = signature;
      col.head.hidden = !many;
      col.box.setAttribute("aria-label", name);
      col.head.replaceChildren(...(many ? [
        identity?.avatar?.(24) || agentFace(col.name || "New chat", 24, row?.look),
        h("span.beside-name", name),
        h("button.icon-btn.beside-close", { type: "button", title: "Close", "aria-label": `Close ${name}`, onclick: () => close(col) }, icon("x")),
      ] : []));
    }
    const had = document.activeElement === split;
    split.hidden = !room();
    if (split.hidden) handOn(split, had);
  }

  function menu() {
    const items = others().map((row) => {
      const twin = (deps.rows() || []).filter((r) => r.name === row.name).length > 1;
      return h("button.menu-item.beside-pick", { type: "button", role: "menuitem", onclick: () => { popover.close(); void add(row); } },
        agentFace(row.name, 24, row.look), h("span", row.title || row.name), twin ? h("span.menu-sub", row.project_name || "") : null);
    });
    const popover = deps.popover(split, items, { end: true });
    popover.addEventListener("keydown", (e) => {
      const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
      if (!step) return;
      e.preventDefault();
      items[(items.indexOf(document.activeElement) + step + items.length) % items.length]?.focus();
    });
    items[0]?.focus({ preventScroll: true });
  }

  async function add(row) {
    adding = agentId(row.project, row.name);
    try {
      await deps.open(row);
    } catch (error) {
      deps.toast(error.message || String(error));
    } finally {
      adding = null;
    }
  }

  function update(next) {
    if (!next) return;
    const location = deps.locate();
    const id = next.name ? agentId(typeof next.project === "string" ? next.project : location.project, next.name) : null;
    const open = id && columns.find((c) => c.name && agentId(c.project, c.name) === id);
    if (open) {
      retarget(open, next, open.location.runtime === location.runtime ? location : open.location);
      focus(open);
    } else if (id && adding === id && columns.length < MAX) {
      focus(column(next, location));
    } else {
      retarget(focused, next, location);
      deps.focused(focused.name ? { name: focused.name, project: focused.project } : null);
    }
    paint();
    save();
  }

  /// The set the person left: the agent asked for takes its place there, or the focused one's.
  async function restore(set, asked) {
    restoring = true;
    try {
      const rows = deps.rows();
      const known = (c) => !rows || rows.some((r) => r.name === c.name && r.project === c.project);
      const own = set.columns.findIndex((c) => c.name === asked.name && c.project === asked.project);
      const slot = own >= 0 ? own : Math.min(set.focused, set.columns.length - 1);
      for (const [i, c] of set.columns.slice(0, MAX).entries()) {
        if (i === slot || !known(c)) continue;
        const location = await deps.located(c.location);
        if (!location || columns.some((o) => o.name === c.name && o.project === c.project)) continue;
        column({ name: c.name, project: c.project, conversation: c.conversation }, location, i < slot ? asked : null);
      }
    } catch (error) {
      console.error("ark: could not restore the chats side by side", error);
    } finally {
      restoring = false;
      paint();
      save();
    }
  }

  focused = column(params || {}, deps.locate());
  paint();
  const set = readKept(deps.runtime());
  if (focused.name && set?.columns?.length > 1) void restore(set, focused);
  else save();
  const sizes = new ResizeObserver(() => paint());
  sizes.observe(el);

  const ctl = () => focused?.instance?.ctl || {};
  return {
    update,
    title: () => ctl().title?.(),
    identity() {
      const identity = ctl().identity?.();
      paint();
      save();
      return identity;
    },
    menu: () => ctl().menu?.(),
    rename: (...args) => ctl().rename?.(...args),
    conversation: () => ctl().conversation?.() || null,
    focusInput: () => ctl().focusInput?.(),
    cancel: () => ctl().cancel?.(),
    captureUploadOrigin: () => ctl().captureUploadOrigin?.(),
    focus: () => ctl().focus?.() || null,
    refresh() { for (const c of columns) c.instance.ctl.refresh?.(); paint(); },
    show() { shown = true; ctl().show?.(); paint(); },
    hide() { shown = false; split.hidden = true; for (const c of columns) c.instance.ctl.hide?.(); },
    dispose() {
      sizes.disconnect();
      split.remove();
      for (const instance of [...columns.map((c) => c.instance), ...[...idle.values()].flat()]) instance.ctl.dispose?.();
    },
    /// Whether a change of the window's project keeps this view on screen. A move that lands late
    /// lands on one of the columns, or on this computer's copy of its project on the way there.
    holds: (location) => !!adding || deps.arriving() || !!location && columns.some((c) => c.project === location.project || place(c.location) === place(location)),
    /// Agents that are gone leave their columns. Their chat is not asked about.
    prune(rows) {
      if (!rows || restoring) return;
      for (const col of [...columns]) if (col.name && !rows.some((r) => r.name === col.name && r.project === col.project)) close(col);
      paint();
    },
    /// An agent's row dragged from the sidebar and dropped on the chats.
    accepts: (row) => room() && others().some((r) => r.name === row.name && r.project === row.project),
    add,
  };
}

/// Sidebar agents can be dragged onto the chat area. `host()` is the view on screen, or null.
export function besideDrag(main, rows, keyOf, host) {
  const fine = matchMedia("(pointer: fine)");
  let dragged = null;
  document.addEventListener("pointerover", (e) => {
    const button = e.target.closest?.("#agents .agent-btn");
    if (button && fine.matches) button.draggable = true;
  });
  document.addEventListener("dragstart", (e) => {
    const button = e.target.closest?.("#agents .agent-btn");
    dragged = button ? (rows() || []).find((r) => keyOf(r.project, r.name) === button.dataset.key) || null : null;
    if (dragged) e.dataTransfer.setData(DRAG, button.dataset.key);
  });
  document.addEventListener("dragend", () => { dragged = null; });
  const takes = (e) => !!dragged && e.dataTransfer.types.includes(DRAG) && !!host()?.accepts(dragged);
  main.addEventListener("dragover", (e) => {
    if (!takes(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "move";
  }, true);
  main.addEventListener("drop", (e) => {
    if (!takes(e)) return;
    e.preventDefault();
    e.stopPropagation();
    void host().add(dragged);
    dragged = null;
  }, true);
}
