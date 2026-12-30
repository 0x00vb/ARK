import { ICONS } from "./icons.js";
import { watchFace } from "./face-eyes.js";
import { NUMBERS } from "./numbers.js";

// Small DOM helpers shared by every view and exposed to extensions as `ark.h`.

export function h(tag, attrs, ...children) {
  const [name, ...classes] = tag.split(".");
  const el = document.createElement(name || "div");
  if (classes.length) el.className = classes.join(" ");
  if (attrs && (typeof attrs !== "object" || attrs instanceof Node || Array.isArray(attrs))) {
    children.unshift(attrs);
    attrs = null;
  }
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k === "class") el.className += (el.className ? " " : "") + v;
    else if (k.startsWith("on") && typeof v === "function") el.addEventListener(k.slice(2), v);
    else if (k === "html") el.innerHTML = v;
    else if (k === "dataset") Object.assign(el.dataset, v);
    else if (k === "style" && typeof v === "object") {
      // Custom properties (`--hue`) need setProperty; Object.assign drops them.
      for (const [p, x] of Object.entries(v)) {
        if (p.startsWith("--")) el.style.setProperty(p, x);
        else el.style[p] = x;
      }
    }
    else el.setAttribute(k, v === true ? "" : v);
  }
  append(el, children);
  return el;
}

function append(el, children) {
  for (const c of children.flat(Infinity)) {
    if (c == null || c === false) continue;
    el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
}

export const $ = (s, root = document) => root.querySelector(s);
export const $$ = (s, root = document) => [...root.querySelectorAll(s)];

export function clear(el) {
  while (el.firstChild) el.firstChild.remove();
  return el;
}

/// A button that removes asks once, in place: the first press turns it into "Remove?", the second
/// does it. Escape, leaving it or a few seconds take the question back. `also` is another choice
/// offered while it asks (then only Escape or leaving close it); `asked(on)` hears both ways.
export function askInPlace(button, act, { also, asked } = {}) {
  const label = button.textContent;
  const name = button.getAttribute("aria-label");
  let timer;
  const set = (on) => {
    clearTimeout(timer);
    button.classList.toggle("sure", on);
    button.textContent = on ? `${label}?` : label;
    if (name) button.setAttribute("aria-label", on ? `${name}?` : name);
    if (also) on ? button.before(also) : also.remove();
    asked?.(on);
  };
  const sure = () => button.classList.contains("sure");
  button.onclick = async () => {
    if (sure()) {
      set(false);
      button.disabled = true;
      return act();
    }
    set(true);
    button.focus(); // WebKit does not focus a pressed button, and Escape needs it.
    if (!also) timer = setTimeout(() => set(false), 3000);
  };
  for (const el of also ? [button, also] : [button]) {
    el.addEventListener("keydown", (e) => {
      if (e.key !== "Escape" || !sure()) return;
      e.preventDefault();
      e.stopPropagation();
      set(false);
      button.focus();
    });
    el.addEventListener("blur", (e) => {
      if (sure() && e.relatedTarget !== button && e.relatedTarget !== also) set(false);
    });
  }
  // A press must not blur the question away before its click lands: WebKit takes the focus from
  // a pressed button, the asking one too.
  for (const el of [button, also]) el?.addEventListener("mousedown", (e) => e.preventDefault());
}

export const esc = (s) =>
  String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);

/// A touch screen without a keyboard (a phone, a tablet): no shortcuts to mention, and no
/// field focused on its own (that opens the on-screen keyboard over the page).
export function touch() {
  return matchMedia("(hover: none) and (pointer: coarse)").matches;
}

export function icon(name, cls = "") {
  const span = document.createElement("span");
  span.className = "ico" + (cls ? " " + cls : "");
  span.setAttribute("aria-hidden", "true");
  span.innerHTML = `<svg viewBox="0 0 256 256" fill="currentColor" stroke="none">${Object.hasOwn(ICONS, name) ? ICONS[name] : ICONS.dot}</svg>`;
  return span;
}

export function hydrateIcons(root = document) {
  for (const el of $$("[data-icon]", root)) {
    if (!el.firstChild) el.append(icon(el.dataset.icon));
  }
}

// Formatting that matches ark-interact's `fmt` module.
export function tokens(n) {
  n = Number(n || 0);
  if (n >= 10000) return `${Math.round(n / 1000)}k`;
  if (n >= 1000) return `${(n / 1000).toLocaleString(NUMBERS, { minimumFractionDigits: 1, maximumFractionDigits: 1 })}k`;
  return String(n);
}
/// How long something took, as a person says it: "340ms", "45s", "1m", "2m 31s", "1h 5m",
/// "2d 3h". The one formatter of a duration; `ark_os::time::duration` writes the same.
export function duration(ms) {
  ms = Number(ms || 0);
  if (ms < 1000) return `${ms}ms`;
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s}s`;
  const [big, small, unit, part] = s < 3600 ? [60, 1, "m", "s"] : s < 86400 ? [3600, 60, "h", "m"] : [86400, 3600, "d", "h"];
  const rest = Math.floor((s % big) / small);
  return rest ? `${Math.floor(s / big)}${unit} ${rest}${part}` : `${Math.floor(s / big)}${unit}`;
}
/// "Waiting for a command, 4 min". The minutes change in place: no list is drawn again for them.
const waited = (words, since) => {
  const min = Math.floor((Date.now() - since) / 60000);
  return min > 0 ? `${words}, ${min} min` : words;
};
let waitTimer = null;
export function waitingWords({ words, since_ms }) {
  waitTimer ||= setInterval(() => document.querySelectorAll("[data-wait-since]").forEach((el) => {
    const text = waited(el.dataset.wait, el.dataset.waitSince);
    if (el.textContent !== text) el.textContent = text;
  }), 5000);
  return h("span", { "data-wait": words, "data-wait-since": since_ms }, waited(words, since_ms));
}
export function ago(iso) {
  const s = Math.max(0, (Date.now() - new Date(iso).getTime()) / 1000);
  if (s < 60) return "now";
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  if (s < 604800) return `${Math.floor(s / 86400)}d`;
  return new Date(iso).toLocaleDateString(undefined, { month: "short", day: "numeric" });
}
export function clip(s, n) {
  s = String(s ?? "").replace(/\s+/g, " ").trim();
  return s.length > n ? s.slice(0, n - 1) + "…" : s;
}
const tenths = new Intl.NumberFormat(NUMBERS, { maximumFractionDigits: 1 });
/// A file's size, its number written the person's way.
export function bytes(n) {
  const unit = n < 1024 ? 0 : n < 1024 ** 2 ? 1 : n < 1024 ** 3 ? 2 : 3;
  return `${tenths.format(n / 1024 ** unit)} ${["B", "KB", "MB", "GB"][unit]}`;
}


let agentIdentity = null;

export function setAgentIdentity(resolve) {
  if (typeof resolve !== "function") throw new Error("ark.agentIdentity needs a function");
  agentIdentity = resolve;
}

const graphemeSegmenter = typeof Intl.Segmenter === "function"
  ? new Intl.Segmenter(undefined, { granularity: "grapheme" })
  : null;

function initial(name) {
  return (graphemeSegmenter?.segment(name)[Symbol.iterator]().next().value?.segment ?? Array.from(name)[0] ?? "?").toUpperCase();
}

/// One agent's face, `size` pixels square, in the style the app gives that name.
export function agentFace(name, size, look = "") {
  return faceEyes(h("span.chat-face.agent-face", { "aria-hidden": "true", "data-variant": agentIdentity?.(name, look), style: { "--face": `${size}px` } }, initial(String(name || "?"))));
}

/// Gives a face two eyes that blink, glance and follow a near mouse (`ark.faceEyes`). They are
/// empty `span.face-eye` children, hidden until the app's CSS shows and places them; the face is
/// marked `data-eyes` so that CSS can swap in a body without painted eyes.
export function faceEyes(face) {
  if (!(face instanceof Node)) throw new Error("ark.faceEyes needs an element");
  if (face.getAttribute("data-eyes") != null) return face;
  const eyes = ["l", "r"].map(side => h("span.face-eye", { "aria-hidden": "true", "data-side": side }));
  face.setAttribute("data-eyes", "");
  for (const eye of eyes) face.append(eye);
  watchFace(face, ...eyes);
  return face;
}

export function chatAvatar(participants = []) {
  const names = Array.isArray(participants) ? [...new Set(participants.filter(name => typeof name === "string" && name))] : [];
  const mark = h("span.chat-avatar", { "aria-hidden": "true", "data-count": names.length });
  if (!names.length) return h("span.chat-avatar", { "aria-hidden": "true", "data-count": "0" }, icon("chat"));
  for (const name of names.slice(0, 3)) {
    mark.append(h("span.chat-face", { "data-variant": agentIdentity?.(name) }, initial(name)));
  }
  if (names.length > 3) mark.append(h("span.chat-overflow", `+${names.length - 3}`));
  return mark;
}

/// Call after `control` went away: the keys it had go to the nearest button beside it.
export function handOn(control, had = document.activeElement === control) {
  if (!had) return;
  const row = [...(control.parentElement?.querySelectorAll("button") || [])];
  const at = row.indexOf(control);
  const near = row.filter((b) => b !== control && b.getClientRects().length)
    .sort((a, b) => Math.abs(row.indexOf(a) - at) - Math.abs(row.indexOf(b) - at))[0];
  near?.focus({ preventScroll: true });
}
