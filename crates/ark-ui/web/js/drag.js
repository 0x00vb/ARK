// Dragging a task onto a day, a column or an agent. A pointer that moves lifts a copy of the
// element; whatever `target(element, point)` accepts under it is marked, and gets the drop. A
// press that does not move stays a click. Escape puts it back. Touch scrolls instead: every
// drop has its field in the task's form, which is also the way with a keyboard.

const MOVED = 5;

export function draggable(el, { target, drop, done }) {
  el.addEventListener("pointerdown", (down) => {
    if (down.button !== 0 || down.pointerType === "touch" || down.target.closest("input, select, textarea, [data-no-drag]")) return;
    let ghost = null, over = null;
    const box = el.getBoundingClientRect();
    const lift = () => {
      ghost = el.cloneNode(true);
      ghost.classList.add("drag-ghost");
      ghost.setAttribute("aria-hidden", "true");
      Object.assign(ghost.style, { left: `${box.left}px`, top: `${box.top}px`, width: `${Math.min(box.width, 280)}px`, height: "auto" });
      document.body.append(ghost);
      el.classList.add("drag-lifted");
    };
    const mark = (next) => {
      if (next?.element === over?.element) { over = next; return; }
      over?.element.classList.remove("drop-over");
      over = next;
      over?.element.classList.add("drop-over");
    };
    const move = (e) => {
      if (!ghost) {
        if (Math.hypot(e.clientX - down.clientX, e.clientY - down.clientY) < MOVED) return;
        lift();
      }
      e.preventDefault();
      ghost.style.transform = `translate(${e.clientX - down.clientX}px, ${e.clientY - down.clientY}px)`;
      const under = document.elementFromPoint(e.clientX, e.clientY);
      mark(under ? target(under, { x: e.clientX, y: e.clientY }) : null);
    };
    const end = (dropped) => {
      removeEventListener("pointermove", move);
      removeEventListener("pointerup", up);
      removeEventListener("pointercancel", cancel);
      removeEventListener("keydown", key, true);
      if (!ghost) return;
      const at = over;
      mark(null);
      ghost.remove();
      el.classList.remove("drag-lifted");
      // The click that follows the release belongs to the drag.
      addEventListener("click", swallow, { capture: true, once: true });
      setTimeout(() => removeEventListener("click", swallow, true), 0);
      if (dropped && at) drop(at.value);
      done?.();
    };
    const swallow = (e) => { e.preventDefault(); e.stopPropagation(); };
    const up = () => end(true), cancel = () => end(false);
    const key = (e) => { if (e.key === "Escape" && ghost) { e.preventDefault(); e.stopPropagation(); end(false); } };
    addEventListener("pointermove", move);
    addEventListener("pointerup", up);
    addEventListener("pointercancel", cancel);
    addEventListener("keydown", key, true);
  });
  el.addEventListener("dragstart", (e) => e.preventDefault());
}
