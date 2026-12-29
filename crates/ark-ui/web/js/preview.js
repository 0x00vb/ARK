// An HTML file drawn as the page it makes, where it can reach nothing (ADR 0182): a frame with an
// origin of its own, no network, and nothing of ARK's in it.

import { h } from "./dom.js";

const WIDTHS = [["Phone", 390], ["Tablet", 820], ["Full", 0]];

/// `put(page)` shows a page. `scripts: false` for a small one that is only looked at.
export function previewFrame(title, { scripts = true } = {}) {
  const element = h("div.preview-frame");
  let hear = null;
  const stop = () => { if (hear) removeEventListener("message", hear); hear = null; };
  return {
    element,
    put(page) {
      stop();
      const frame = h("iframe", { title, sandbox: "allow-scripts", referrerpolicy: "no-referrer", src: new URL("../preview.html", import.meta.url).href });
      frame.inert = !scripts;
      // The one before stays until this one can draw.
      frame.style.visibility = "hidden";
      hear = ({ source, data }) => {
        if (source !== frame.contentWindow || data?.preview !== "ready") return;
        stop();
        frame.contentWindow.postMessage({ page: scripts ? page : still(page) }, "*");
        frame.style.visibility = "";
        for (const other of [...element.children]) if (other !== frame) other.remove();
      };
      addEventListener("message", hear);
      element.append(frame);
    },
    dispose() { stop(); element.replaceChildren(); },
  };
}

/// The page with nothing that runs in it: a policy of its own over the frame's.
const still = (page) => `<!doctype html><meta http-equiv="Content-Security-Policy" content="script-src 'none'">${page}`;

/// The view of an HTML file (`file.js`).
export function previewView(el, file, ctx) {
  const frame = previewFrame(file.path.split("/").pop());
  const stage = h("div.preview-stage", frame.element);
  const widths = WIDTHS.map(([label, width]) => h("button.seg", { type: "button", "aria-pressed": "false", onclick: () => choose(width) }, label));
  const choose = (width) => {
    stage.style.setProperty("--preview-width", width ? `${width}px` : "100%");
    stage.toggleAttribute("data-narrow", !!width);
    widths.forEach((button, i) => button.setAttribute("aria-pressed", String(WIDTHS[i][1] === width)));
  };
  const group = h("div.segs.preview-widths", { role: "group", "aria-label": "Width" }, widths);
  el.append(h("div.wb-bar", h("span.wb-file-name", file.path.split("/").pop()), h("span.spacer"), group, ctx.tools), stage);
  choose(0);
  frame.put(file.text);
  return { update: (now) => frame.put(now.text), dispose: () => frame.dispose() };
}
