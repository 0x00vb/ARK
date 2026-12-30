// The side panel of one piece of work, shared by Tasks and Now: a ticket's form, or what a view
// draws for work that has none. It keeps what is open and its drawing across redraws, and gives
// the focus back when it closes.

import { h, icon, agentFace } from "./dom.js";
import { detailsForm, headActions, taskForm } from "./task-form.js";
import { ticketProperty } from "./ticket.js";
import { workStory } from "./work-story.js";

// How often an open panel asks what its agent does now.
const EVERY = 5000;

/// `view` is the element of the view that shows it. `find(id)` is a task as the view counts it,
/// `redraw()` draws the view (which calls `draw`), `back(was)` focuses the row it came from.
/// What is open is `{ task, chat?, below? }`, `{ isNew, start }` or `{ build }`.
export function ticketPanel(view, { side, store, ark, loadAgents, find, repeat = null, redraw, back }) {
  let open = null, made = null, opener = null, agents = [], timer = null, disposed = false;

  const agent = (project, name, place) => {
    const same = (a) => a.project === project && a.name === name && (a.place || "") === (place || "");
    return agents.find(same) || store.agents.find(same) || null;
  };

  function element() {
    if (open.build) {
      if (made?.of !== open) made = { of: open, element: open.build() };
      made.element.update?.();
      return made.element;
    }
    const task = open.task && find(open.task.id);
    // Hidden while it moves to another computer: the panel stays for the answer.
    if (open.task && !task) {
      if (store.removing.has(open.task.id) && made?.of === open) return made.element;
      if (!made?.element.orphan?.()) return null;
      open = {};
    }
    if (made?.of !== open) {
      made = { of: open, element: taskForm({ store, ark, task, start: open.start, repeat, chat: open.chat, below: open.below?.(),
        live: (t) => agent(t.project, t.owner, t.place), saved: (next) => followed(task, next), leave: close }) };
    } else made.element.update?.(task);
    return made.element;
  }

  function followed(task, next) {
    if (next.id === task.id || open?.task?.id !== task.id) return;
    open = { ...open, task: next, below: null };
    redraw();
    side.element?.querySelector(".task-who")?.focus();
  }

  function draw() {
    const shown = open ? element() : null;
    if (open && !shown) open = null;
    // Words not saved yet stay with the view while another one is on screen.
    if (open && !view.hidden) side.show(view, shown, closed);
    if (!open) { made = null; side.hide(view); }
    if (open && !timer) timer = setInterval(() => void tick(), EVERY);
    if (!open && timer) { clearInterval(timer); timer = null; }
  }

  async function tick() {
    if (!open || view.hidden || document.hidden) return;
    try { agents = await loadAgents(); } catch { /* what is known stays */ }
    // Another computer sends no events: its ticket is read again.
    if (open?.task?.place) await store.readOne(open.task.project, open.task.place);
    if (open && !disposed) draw();
  }

  /// Closed by the pane's own button.
  function closed() {
    const was = open, held = document.activeElement;
    open = null;
    redraw();
    if (was && (!held || held === document.body || held.closest("#pane"))) queueMicrotask(() => back(was));
  }

  function close(kept = null) {
    const was = open;
    open = null;
    redraw();
    back(was, kept);
  }

  return {
    get shown() { return open; },
    get opener() { return opener; },
    agent,
    draw,
    close,
    /// Opens `next`. `focus`: "words" goes to the title, "panel" to the panel.
    show(next, { focus = null, from = document.activeElement } = {}) {
      opener = from;
      open = next;
      redraw();
      if (focus) requestAnimationFrame(() => (focus === "words" ? side.element?.querySelector("textarea") : side.element)?.focus({ preventScroll: true }));
    },
    /// Another drawing of the same work, where the focus is left alone.
    swap(next) { open = next; redraw(); },
    clear() { open = null; },
    hide() { side.hide(view); },
    dispose() { disposed = true; clearInterval(timer); side.hide(view); },
  };
}

/// The panel of work that has no ticket, filled from the run. Nothing of it is kept. `read()`:
/// `{ title, agent, state, look, away, working }`, where `working` is the agent's row while it is.
export function runPanel({ ark, read, chat = null, below = null, leave }) {
  const title = h("p.task-panel-title");
  const chips = h("span.task-chips");
  const story = workStory();
  const head = h("span.pane-acts");
  const box = detailsForm({ label: "", words: title, chips, below: [below, story.element], head });
  box.tabIndex = -1;
  const keys = (e) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); leave(); } };
  box.onkeydown = keys;
  head.onkeydown = keys;
  let drawn = "";
  box.update = () => {
    const now = read();
    box.toggleAttribute("data-away", !!now.away);
    story.draw({ agent: now.working, title: now.title });
    const state = now.working ? "doing" : now.state;
    const seen = JSON.stringify([now.title, now.agent, state, now.look, now.away]);
    if (seen === drawn) return;
    drawn = seen;
    title.textContent = now.title;
    box.setAttribute("aria-label", now.title);
    head.replaceChildren(...headActions({ chat: now.away ? null : chat }));
    const words = { doing: "Working", done: "Done", stopped: "Did not finish" }[state];
    chips.replaceChildren(
      ...(words ? [ticketProperty(ark, { label: "State", title: "State", value: words, mark: h("span.task-glyph", { "data-status": state === "stopped" ? "todo" : state, "aria-hidden": "true" }) })] : []),
      ...(now.agent ? [ticketProperty(ark, { label: "Who", title: "Who", value: now.agent.title, mark: agentFace(now.agent.name, 20, now.look) })] : [ticketProperty(ark, { label: "Who", title: "Who", value: "ARK", mark: icon("person") })]),
    );
  };
  box.update();
  return box;
}
