// A choice from a list, as the menu every other choice in the window is (UI_GUIDELINES "Menus"),
// not the system's own control. It reads like a `select`: `value`, `disabled` and a `change` event.

import { contextMenu } from "./context-menu.js";
import { h, icon } from "./dom.js";

/// `choices`: `[value, words, disabled?]`, or `{ heading }` over the ones after it. `placeholder`
/// shows while the value is none of them.
export function pick(label, choices, value = "", { placeholder = "", onchange = null, className = "" } = {}) {
  const shown = h("span.pick-value");
  const button = h(`button.sched-input.pick${className}`, { type: "button", "aria-haspopup": "menu", "data-label": label }, shown, icon("chevron-down"));
  let now = "", list = [];
  const draw = () => {
    const words = list.find((c) => c[0] === now)?.[1] ?? placeholder;
    shown.textContent = words;
    button.setAttribute("aria-label", `${label}: ${words}`);
  };
  Object.defineProperty(button, "value", { get: () => now, set: (next) => { now = String(next ?? ""); draw(); } });
  button.choices = (next) => { list = next; draw(); };
  button.onclick = () => {
    const at = button.getBoundingClientRect();
    contextMenu({ type: "keydown", target: button, defaultPrevented: false, clientX: at.left, clientY: at.bottom, preventDefault() {}, stopPropagation() {} }, button,
      list.map((c) => (c.heading ? c : {
        label: c[1], disabled: !!c[2], current: c[0] === now,
        run: () => { if (c[0] === now) return; button.value = c[0]; button.dispatchEvent(new Event("change")); },
      })));
  };
  if (onchange) button.addEventListener("change", onchange);
  list = choices;
  button.value = value;
  return button;
}
