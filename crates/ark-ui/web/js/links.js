// Web links open in the person's browser. The window opens no windows of its own, so a plain
// `target="_blank"` click or `window.open` there would do nothing: everything goes through
// `openOutside`, which the app points at the window's opener (`setOpener`).

import { h } from "./dom.js";

let opener = (url) => window.open(url, "_blank", "noopener");

/// Where `openOutside` sends a web address. The app sets it once, from its transport.
export function setOpener(fn) {
  opener = fn;
}

/// Opens a web address in the person's browser.
export function openOutside(url) {
  opener(url);
}

/// Sends clicks on http(s) links of another origin to `open(url)`. Links inside text the person
/// is editing are left to the editor.
export function openLinksOutside(doc, open = openOutside) {
  doc.addEventListener("click", (e) => {
    if (e.defaultPrevented || e.button !== 0) return;
    const a = e.target.closest?.("a[href]");
    if (!a || a.closest("[contenteditable=true], [contenteditable='']")) return;
    let url;
    try {
      url = new URL(a.getAttribute("href"), doc.baseURI);
    } catch {
      return;
    }
    if (!/^https?:$/.test(url.protocol) || url.origin === doc.location?.origin) return;
    e.preventDefault();
    open(url.href);
  });
}

/// Where a web address written in running text ends: the sentence's own marks after it, and a
/// closing bracket it did not open, are not part of it.
export function splitUrl(text) {
  let end = text.length;
  for (; end > 0; end--) {
    const last = text[end - 1];
    if (last === ")" && text.slice(0, end).split("(").length >= text.slice(0, end).split(")").length) break;
    if (!/[.,;:!?'"*_)\]]/.test(last)) break;
  }
  const url = text.slice(0, end);
  return /^https?:\/\/[^/]/.test(url) ? { url, rest: text.slice(end) } : { url: "", rest: text };
}

/// The words of an address that came with none: a GitHub pull request or issue as
/// `owner/repo#12`, anything else without its scheme and never longer than a line.
export function linkWords(url) {
  const item = url.match(/^https?:\/\/github\.com\/([\w.-]+\/[\w.-]+)\/(?:pull|issues)\/(\d+)\/?$/);
  if (item) return `${item[1]}#${item[2]}`;
  const words = url.replace(/^https?:\/\/(www\.)?/, "").replace(/\/$/, "").replaceAll("&amp;", "&");
  return (words.length > 60 ? `${words.slice(0, 59)}…` : words).replaceAll("&", "&amp;");
}

/// The places of this app a reply can link to, `[words](ark:settings/models)`; a section by its
/// id, `ark:section/<id>`, and a plugin, offered or in use, by its own, `ark:plugins/<id>`.
const PLACES = new Set(["settings", "now", "plan", "notes", "plugins", "section"]);
const NAMES_ONE = { settings: false, section: true, plugins: false };
const placeOf = (place) => place.split("/");

export function isPlace(place) {
  const [view, section, more] = placeOf(place);
  return PLACES.has(view) && more === undefined && (section === undefined ? !NAMES_ONE[view] : view in NAMES_ONE && section !== "");
}

/// Sends clicks on those links to `open(view, section, link)`.
export function openPlaces(doc, open) {
  doc.addEventListener("click", (e) => {
    const a = e.target.closest?.("a.app-link");
    if (!a || e.defaultPrevented || e.button !== 0) return;
    e.preventDefault();
    if (isPlace(a.dataset.place)) { const [view, section] = placeOf(a.dataset.place); open(view, section, a); }
  });
}

/// Plain words with their web addresses as links.
export const linked = (text) => text.split(/(https?:\/\/[^\s<>]+)/).flatMap((part, i) => {
  const { url, rest } = i % 2 ? splitUrl(part) : { url: "", rest: part };
  return [url ? h("a", { href: url, target: "_blank", rel: "noopener noreferrer" }, url) : "", rest].filter(Boolean);
});
