// A restart for an update waits while the person is in the middle of something it would lose.
// `ark.updates.hold()` takes a hold and gives back the function that releases it. This file is
// the one place the page takes holds: a sheet or dialog that is open, a plugin's page on
// screen, an upload and a dictation in course (`holder`). Where there is no `ark.updates`
// (a browser), nothing is held.

/// What the person is in the middle of when it is on screen: dialogs and sheets (an app marks
/// its own with `data-ark-overlay`), and a plugin's page.
const OPEN = "dialog[open], [data-ark-overlay], .pl-page";

/// One hold that follows `on(true)` and `on(false)`. Calling `on(true)` twice holds once.
export function holder() {
  let release = null;
  return (on) => {
    if (on && !release) release = globalThis.ark?.updates?.hold() ?? (() => {});
    else if (!on && release) {
      release();
      release = null;
    }
  };
}

/// Hold while anything in `OPEN` is on screen, in every screen that draws one.
export function watchHolds(root = document.documentElement) {
  const holding = holder();
  const sync = () => holding(!!root.querySelector(OPEN));
  const concerns = (node) => node.nodeType === 1 && (node.matches(OPEN) || node.querySelector(OPEN) !== null);
  new MutationObserver((records) => {
    if (records.some((r) => r.type === "attributes" || [...r.addedNodes, ...r.removedNodes].some(concerns))) sync();
  }).observe(root, { subtree: true, childList: true, attributes: true, attributeFilter: ["open", "data-ark-overlay"] });
  sync();
}
