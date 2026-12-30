import { h, icon } from "./dom.js";

export function ticketShell(el) {
  el.classList.add("ticket");
  const head = h("header.ticket-head");
  const status = h("p.ticket-status", { role: "status" });
  const content = h("div.ticket-content");
  const properties = h("div.ticket-properties", { role: "group", "aria-label": "Properties" });
  el.append(head, status, properties, h("div.ticket-body", content));
  return { head, status, content, properties };
}

export function ticketMenu(api, anchor, choices) {
  // From the side of the window its anchor is on, so it stays inside.
  const at = anchor.getBoundingClientRect();
  const menu = api.popover(anchor, choices, { end: at.left + at.right > innerWidth });
  const controls = () => [...menu.querySelectorAll("button:not(:disabled)")];
  (menu.querySelector('[aria-checked="true"]:not(:disabled)') || controls()[0])?.focus();
  menu.addEventListener("click", event => { if (event.target.closest("button:not(:disabled)")) menu.close(); });
  menu.addEventListener("keydown", event => {
    const items = controls(), index = items.indexOf(document.activeElement);
    const next = { ArrowDown: (index + 1) % items.length, ArrowUp: (index + items.length - 1) % items.length, Home: 0, End: items.length - 1 }[event.key];
    if (next != null) { event.preventDefault(); items[next]?.focus(); }
  });
  return menu;
}

/// A chip: `entries` are its menu, or `open(control)` its own popover; neither, and it only says.
/// `quiet` leaves the chevron out; `said` names a value that shows as its mark alone.
export function ticketProperty(api, { label, value, said = value, mark, entries, open, quiet = false, disabled = false, title }) {
  const acts = entries || open;
  const control = h(acts ? "button.ticket-property" : "div.ticket-property", {
    ...(acts ? { type: "button", disabled, "aria-haspopup": entries ? "menu" : "dialog", "aria-label": `${label}: ${said}` } : {}),
    title,
  }, mark, value ? h("span.ticket-property-value", value) : null, entries && !quiet ? icon("chevron-down") : null);
  if (open) control.onclick = () => open(control);
  if (entries) control.onclick = () => ticketMenu(api, control, entries.map(entry => h("button.menu-item", {
    type: "button", role: "menuitemradio", "aria-checked": String(!!entry.current), "aria-current": entry.current ? "true" : null,
    disabled: !!entry.disabled, onclick: () => entry.run(),
  }, entry.mark, h("span", entry.label), entry.sub ? h("span.menu-sub", entry.sub) : null)));
  return h("div.ticket-property-row", control);
}
