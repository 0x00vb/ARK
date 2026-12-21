import { h } from "./dom.js";

// One empty state: a pet only where a whole view is empty, one line, one action. Internal to the
// page: it is not on `window.ark`. Poses are the reviewed exports of the brand (ark-site
// assets/mascot); the page shows each at no more than half its pixel width.

const POSES = {
  friendly: { src: new URL("../mascot/friendly.webp", import.meta.url).href, width: 288, height: 275 },
  organizes: { src: new URL("../mascot/organizes.webp", import.meta.url).href, width: 200, height: 194 },
};
const SHOWN = 96;

/// `kind`: "stage" fills its view and arrives with motion; "quiet" sits in a pane and never moves.
/// `title` is a heading read by a screen reader only. `status` marks an outcome that changes
/// under the person (a search with no result). `action`: `{ label, run, ghost }`.
export function emptyState({ kind = "stage", pose, title, line, detail, action, status = false, children = [] }) {
  const art = POSES[pose];
  const pet = art ? h("img.empty-pet", {
    src: art.src, alt: "", width: SHOWN, height: Math.round(SHOWN * art.height / art.width), decoding: "async",
  }) : null;
  const button = action ? h(`button.btn${action.ghost ? ".ghost" : ".primary"}.empty-action`, { type: "button", onclick: action.run }, action.label) : null;
  return h("div.empty", { "data-kind": kind, "data-pose": art ? pose : null, role: status ? "status" : null },
    pet,
    title ? h("h1.sr-only", title) : null,
    line ? h("p.empty-line", line) : null,
    detail ? h("p.empty-detail", detail) : null,
    children,
    button);
}

/// A person's words as they are echoed in a line: `"zzz"`, cut at 24 characters.
export function echo(words) {
  const text = words.trim();
  return `"${text.length > 24 ? `${text.slice(0, 23)}…` : text}"`;
}
