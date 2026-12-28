// Links between notes, written `[[Name]]` in a note's page: drawn as links, offered while the
// person types `[[`, and followed when the note they name gets another name.

import { h } from "./dom.js";

const LINK = /\[\[([^\[\]\n]{1,120})\]\]/g;
const same = (a, b) => a.trim().toLocaleLowerCase() === b.trim().toLocaleLowerCase();

/// The notes a page names.
export const linksIn = (body) => [...String(body || "").matchAll(LINK)].map((m) => m[1].trim());

export const linksTo = (body, name) => linksIn(body).some((link) => same(link, name));

/// A name with square brackets cannot be written as a link: the text stays.
export const relink = (body, from, to) => /[[\]]/.test(to) ? body : body.replace(LINK, (all, name) => (same(name, from) ? `[[${to}]]` : all));

/// Draws the links under `root`; code stays as written.
export function drawLinks(root, { known, open }) {
  const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, (node) => (node.data.includes("[[") && !node.parentElement.closest("code, pre, a") ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP));
  const found = [];
  while (walk.nextNode()) found.push(walk.currentNode);
  for (const node of found) {
    const parts = [];
    let at = 0;
    for (const m of node.data.matchAll(LINK)) {
      const name = m[1].trim();
      parts.push(node.data.slice(at, m.index), h("a.note-link", { href: "#", "data-new": known(name) ? null : "", onclick: (e) => { e.preventDefault(); open(name); } }, name));
      at = m.index + m[0].length;
    }
    if (parts.length) node.replaceWith(...parts, node.data.slice(at));
  }
}

/// While `[[` is open before the caret, the notes that match, under the lines being typed.
export function offerLinks(page, names) {
  let list = null, picked = 0;
  const close = () => {
    list?.previousElementSibling?.removeAttribute("aria-activedescendant");
    list?.remove(); list = null;
  };
  const typed = (area) => area.value.slice(0, area.selectionStart).match(/\[\[([^\[\]\n]*)$/)?.[1];
  const insert = (area, name) => {
    const start = area.selectionStart - typed(area).length;
    const end = area.value.startsWith("]]", area.selectionStart) ? area.selectionStart + 2 : area.selectionStart;
    area.setRangeText(`${name}]]`, start, end, "end");
    close();
    area.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const mark = () => {
    [...list.children].forEach((row, i) => row.setAttribute("aria-selected", String(i === picked)));
    list.previousElementSibling.setAttribute("aria-activedescendant", list.children[picked].id);
  };
  const draw = (area) => {
    const words = typed(area)?.toLocaleLowerCase();
    const found = words === undefined ? [] : names().filter((name) => !/[[\]]/.test(name) && name.toLocaleLowerCase().includes(words)).slice(0, 6);
    close();
    if (!found.length) return;
    picked = 0;
    list = h("div.note-offer", { role: "listbox", "aria-label": "Notes" }, ...found.map((name, i) => h("button.menu-item", {
      type: "button", id: `note-offer-${i}`, role: "option", tabindex: "-1", onpointerdown: (e) => e.preventDefault(), onclick: (e) => { e.stopPropagation(); insert(area, name); },
    }, h("span", name))));
    area.after(list);
    mark();
  };
  page.addEventListener("input", (e) => { if (e.target.matches("textarea")) draw(e.target); });
  page.addEventListener("focusout", close);
  page.addEventListener("keydown", (e) => {
    if (!list || e.isComposing) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") picked = (picked + (e.key === "ArrowDown" ? 1 : list.children.length - 1)) % list.children.length;
    else if (e.key === "Enter" || e.key === "Tab") list.children[picked].click();
    else if (e.key === "Escape") close();
    else return;
    if (list) mark();
    e.preventDefault();
    e.stopPropagation();
  }, true);
}
