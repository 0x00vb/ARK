// A yes or no before something is done, as the window's own dialog: the system's `confirm` does
// nothing in the app's window.

import { h } from "./dom.js";

/// True when the person chose `ok`. Escape, Cancel and a press beside it are no. It starts on
/// Cancel, so only a chosen button says yes.
export function ask({ title, line, ok }) {
  return new Promise((done) => {
    const back = document.activeElement;
    let answer = false;
    const cancel = h("button.btn.ghost", { type: "button", onclick: () => sheet.close() }, "Cancel");
    const sheet = h("dialog.pl-sheet", { "aria-labelledby": "ask-title", "data-ark-overlay": "" }, h("h2", { id: "ask-title" }, title), h("p", line),
      h("footer", cancel, h("button.btn.primary", { type: "button", onclick: () => { answer = true; sheet.close(); } }, ok)));
    sheet.onclick = (e) => { if (e.target === sheet) sheet.close(); };
    sheet.onclose = () => { sheet.remove(); if (back?.isConnected) back.focus(); done(answer); };
    document.body.append(sheet);
    sheet.showModal();
    cancel.focus();
  });
}
