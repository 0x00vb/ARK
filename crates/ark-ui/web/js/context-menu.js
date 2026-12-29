import { h, icon } from "./dom.js";

let current;
export function contextMenu(event, anchor, actions, { handled = false } = {}) {
  if (event.defaultPrevented && !handled || event.target.closest("input,textarea,[contenteditable],a,.xterm")) return;
  if (String(window.getSelection() || "") && !event.target.closest("button,[role=treeitem]")) return;
  const items = actions.filter(Boolean);
  if (!items.length) return;
  event.preventDefault(); event.stopPropagation(); current?.();
  // A popover that holds the menus of its own rows stays under this one.
  const open = document.querySelector(".popover");
  if (!(open?.dataset.holdsMenus === "" && open.contains(anchor))) open?.close?.();
  const focused = document.activeElement;
  const scrollPositions = new Map();
  for (let node = anchor; node; node = node.parentElement) scrollPositions.set(node, { top: node.scrollTop, left: node.scrollLeft });
  const menu = h("div.popover.context-menu.open", { role: "menu", tabindex: "-1", "aria-label": "Actions" });
  let closed = false, origin = null;
  const clamp = () => { if (!origin) return; menu.style.left = `${Math.max(8, Math.min(origin.x, innerWidth - menu.offsetWidth - 8))}px`; menu.style.top = `${Math.max(8, Math.min(origin.y, innerHeight - menu.offsetHeight - 8))}px`; };
  const observer = new MutationObserver(() => { if (!anchor.isConnected) close(); });
  const close = (restore = false) => {
    if (closed) return;
    closed = true; observer.disconnect(); menu.remove();
    document.removeEventListener("pointerdown", outside, true);
    document.removeEventListener("keydown", keys, true);
    document.removeEventListener("scroll", scroll, true);
    window.removeEventListener("resize", resize);
    window.removeEventListener("blur", resize);
    if (current === close) current = null;
    if (restore) {
      const target = anchor.matches("button,a,input,textarea,select,[tabindex]") && anchor.isConnected ? anchor : focused?.isConnected ? focused : null;
      target?.focus({ preventScroll: true });
    }
  };
  const enabled = () => [...menu.querySelectorAll("button:not(:disabled)")];
  // The row in use, else the first one.
  const first = () => enabled().find((b) => b.getAttribute("aria-current") === "true") || enabled()[0] || menu;
  // Letters typed go to the row that begins with them, as in a list of the system.
  let typed = "", forget = 0;
  const stack = [];
  const keys = e => {
    if (e.key === "ArrowLeft" && stack.length) { e.preventDefault(); render(stack.pop()); return; }
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(true); return; }
    if (e.key === "Tab") { close(true); return; }
    if (e.key.length === 1 && e.key !== " " && !e.metaKey && !e.ctrlKey && !e.altKey) {
      e.preventDefault(); e.stopPropagation();
      clearTimeout(forget);
      forget = setTimeout(() => { typed = ""; }, 800);
      typed += e.key.toLocaleLowerCase();
      enabled().find((b) => b.textContent.toLocaleLowerCase().startsWith(typed))?.focus();
      return;
    }
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
    e.preventDefault(); e.stopPropagation();
    const buttons = enabled(), index = buttons.indexOf(document.activeElement);
    const next = e.key === "Home" ? 0 : e.key === "End" ? buttons.length - 1 : (index + (e.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length;
    buttons[next]?.focus();
  };
  const outside = e => { if (!menu.contains(e.target)) close(); };
  const scroll = e => {
    if (menu.contains(e.target)) return;
    const target = e.target === document ? document.scrollingElement : e.target;
    const before = scrollPositions.get(target);
    if (!before || before.top !== target.scrollTop || before.left !== target.scrollLeft) close();
  };
  const resize = () => close();
  function render(actions) {
    menu.replaceChildren();
    if (stack.length) menu.append(h("button.menu-item", {type: "button", role: "menuitem", onclick: () => render(stack.pop())}, icon("chevron-left"), h("span", "Back")));
    // A destructive action goes last, under a line, in the error colour (BRAND.md section 13).
    // `{ heading, detail }` names the rows under it.
    const ordered = [...actions.filter(a => !a.danger), ...actions.filter(a => a.danger)];
    for (const action of ordered) {
      if (action.heading) {
        menu.append(h("div.menu-head", { role: "presentation" }, action.heading, action.detail ? h("span.menu-sub", ` ${action.detail}`) : null));
        continue;
      }
      if (action.danger && action === ordered.find(a => a.danger) && ordered.length > 1) menu.append(h("div.menu-sep", { role: "separator" }));
      if (action.apart && menu.childElementCount) menu.append(h("div.menu-sep", { role: "separator" }));
      const control = h(action.danger ? "button.menu-item.danger" : "button.menu-item", { type: "button", role: "menuitem", title: action.title || null, disabled: action.disabled, "data-away": action.away ? "" : null,
        ...(action.items ? {"aria-haspopup": "menu"} : {}), ...(action.current === undefined ? {} : { "aria-current": String(action.current) }), onclick: () => {
          if (action.disabled) return;
          if (action.items) { stack.push(actions); render(typeof action.items === "function" ? action.items() : action.items); return; }
          close(true); action.run();
        } }, action.icon ? icon(action.icon) : null, h("span", action.label), action.detail ? h("span.menu-sub", action.detail) : null, action.items ? icon("chevron-right") : null);
      control.addEventListener("keydown", event => { if (action.items && event.key === "ArrowRight") { event.preventDefault(); control.click(); } });
      menu.append(control);
    }
    clamp(); first().focus({preventScroll: true});
  }
  render(items);
  // Over a modal dialog the menu is part of it, or a press would not reach it.
  const dialog = anchor.closest("dialog[open]");
  (dialog || document.body).append(menu);
  if (dialog) { menu.popover = "manual"; menu.showPopover(); }
  const rect = anchor.getBoundingClientRect();
  const keyboard = event.type === "keydown" || event.clientX === 0 && event.clientY === 0;
  const x = keyboard ? rect.left : event.clientX, y = keyboard ? rect.bottom : event.clientY;
  origin = {x, y}; clamp();
  document.addEventListener("pointerdown", outside, true);
  document.addEventListener("keydown", keys, true);
  document.addEventListener("scroll", scroll, true);
  window.addEventListener("resize", resize);
  window.addEventListener("blur", resize);
  observer.observe(document.body, { childList: true, subtree: true });
  current = close; first().focus({ preventScroll: true });
  first().scrollIntoView?.({ block: "nearest" });
  return close;
}

const LONG_PRESS = 450;
/// How far a finger that holds still may drift.
const DRIFT = 10;

/// The menu of `element`: the other button, the menu key, or a long press on a touch screen.
export function bindContextMenu(element, actions) {
  let close, timer, from;
  const swallow = event => { event.preventDefault(); event.stopPropagation(); };
  const press = event => {
    clearTimeout(timer);
    if (event.pointerType !== "touch") return;
    const { clientX, clientY } = event;
    from = { clientX, clientY };
    timer = setTimeout(() => {
      // The click that ends the press belongs to it.
      element.addEventListener("click", swallow, { capture: true, once: true });
      addEventListener("pointerdown", () => element.removeEventListener("click", swallow, true), { capture: true, once: true });
      open({ type: "longpress", target: element, defaultPrevented: false, clientX, clientY, preventDefault() {}, stopPropagation() {} });
    }, LONG_PRESS);
  };
  const lifted = () => clearTimeout(timer);
  const moved = event => { if (from && Math.hypot(event.clientX - from.clientX, event.clientY - from.clientY) > DRIFT) lifted(); };
  const open = event => { close = contextMenu(event, element.matches("button,[tabindex]") ? element : element.querySelector("button,[tabindex]") || element, actions()); };
  const keys = event => {
    if (event.key === "ContextMenu" || event.shiftKey && event.key === "F10") open(event);
  };
  element.addEventListener("contextmenu", open);
  element.addEventListener("contextmenu", lifted);
  element.addEventListener("keydown", keys);
  element.addEventListener("pointerdown", press);
  element.addEventListener("pointermove", moved);
  for (const type of ["pointerup", "pointercancel", "pointerleave"]) element.addEventListener(type, lifted);
  return () => { close?.(); lifted(); element.removeEventListener("contextmenu", open); element.removeEventListener("keydown", keys); };
}

export function controlActions(controls) {
  return [...controls].map(control => ({ label: control.getAttribute("aria-label") || control.dataset.action || control.textContent.trim(), disabled: control.matches(":disabled") || control.getAttribute("aria-disabled") === "true", run: () => control.click() }));
}
