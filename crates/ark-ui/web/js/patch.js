// Changes what is on the page only where it differs, so what a person reads, selects or has open
// stays the node it was.

/// `el` holds `html` after this.
export function patchHtml(el, html) {
  const next = document.createElement("template");
  next.innerHTML = html;
  patchNodes(el, next.content);
}

/// `el` holds the children of `next` after this. The ones that go on from what is there grow in
/// place, down to the letter.
export function patchNodes(el, next) {
  let at = el.firstChild;
  for (const node of [...next.childNodes]) {
    if (at?.nodeName !== node.nodeName) { el.insertBefore(node, at); continue; }
    if (node.nodeType === 1) {
      for (const { name } of [...at.attributes]) if (!node.hasAttribute(name)) at.removeAttribute(name);
      for (const { name, value } of node.attributes) if (at.getAttribute(name) !== value) at.setAttribute(name, value);
      patchNodes(at, node);
    } else if (at.data !== node.data) {
      let same = 0;
      while (same < at.length && at.data[same] === node.data[same]) same++;
      at.replaceData(same, at.length - same, node.data.slice(same));
    }
    at = at.nextSibling;
  }
  while (at) { const gone = at; at = at.nextSibling; gone.remove(); }
}

/// `was` holds what `now` holds, in its order. A child of `was` that `same(old, node)` stays where
/// it is, and `kept(old, node)` brings it up to date; `stays(old)` is not taken away.
export function keepNodes(was, now, { same, kept, stays = () => false }) {
  let at = was.firstChild;
  const leave = (until) => {
    while (at !== until) { const old = at; at = at.nextSibling; if (!stays(old)) old.remove(); }
  };
  for (const node of [...now.childNodes]) {
    let old = at;
    while (old && !same(old, node)) old = old.nextSibling;
    if (!old) { was.insertBefore(node, at); continue; }
    leave(old);
    at = old.nextSibling;
    kept(old, node);
  }
  leave(null);
}
