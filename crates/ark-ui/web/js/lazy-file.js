// A file of the project shown inside a box: its picture, its video, or a mark with its name. It is
// read only while the box is in sight, a few at a time, and freed when the box leaves.

import { h, icon } from "./dom.js";
import { baseName, fileUrl } from "./thumbs.js";

/// The largest file the runtime hands over (`ark_files::MAX_BYTES`).
const SHOWN = 25 * 1024 * 1024;
const AT_ONCE = 3;
const RETRY = 3000;

export const isVideo = (path) => /\.(mp4|mov|webm)$/i.test(path);
export const typeOf = (path) => (isVideo(path) ? "video" : /\.(png|jpe?g|gif|webp|svg)$/i.test(path) ? "picture" : null);

const waiting = [];
let reading = 0, eye = null;
const watched = new WeakMap();

function pump() {
  while (reading < AT_ONCE && waiting.length) {
    reading++;
    void waiting.shift()().finally(() => { reading--; pump(); });
  }
}

/// `files`: the runtime's calls at the project, null when nothing can be read. `large`: a video
/// plays, else it is a still.
export function lazyFile(box, files, path, { large = false } = {}) {
  const name = baseName(path), type = typeOf(path);
  let url = null, inSight = false, queued = false, again = 0;
  const clear = () => { for (const el of box.querySelectorAll(":scope > [data-of-file]")) el.remove(); delete box.dataset.gone; };
  const put = (...els) => { clear(); for (const el of els) el.dataset.ofFile = ""; box.prepend(...els); };
  const free = () => { clearTimeout(again); if (url) { URL.revokeObjectURL(url); url = null; clear(); } };
  const mark = (words) => put(h("span.sect-mark-file", icon(type === "video" ? "play" : "file"), h("span", name), words ? h("span", words) : null));

  async function read() {
    queued = false;
    if (!inSight || url) return;
    if (type) {
      try {
        const got = await fileUrl(files, path);
        if (!inSight) return URL.revokeObjectURL(got);
        url = got;
        if (type === "picture") put(h("img", { src: url, alt: large ? name : "", draggable: "false", class: large ? "media-image" : null }));
        else if (large) put(h("video.media-image", { src: url, controls: true, playsinline: true, "aria-label": name }));
        else put(h("video", { src: `${url}#t=0.1`, preload: "metadata", muted: true, playsinline: true, tabindex: "-1", "aria-hidden": "true" }), icon("play"));
        return;
      } catch { /* What the folder holds says why, below. */ }
    }
    await ask();
  }

  /// Gone, too large to show, or its computer does not answer: then it is asked again.
  async function ask() {
    const cut = path.lastIndexOf("/");
    let got;
    try { got = await files.call("files", { path: path.slice(0, Math.max(0, cut)) }); }
    catch { again = setTimeout(want, RETRY); return; }
    const entry = got.entries.find((e) => e.name === name);
    if (!entry && !got.more) { mark("Not in the folder any more"); box.dataset.gone = ""; }
    else if (type && entry && entry.size <= SHOWN) again = setTimeout(want, RETRY);
    else mark(type && entry ? `${Math.round(entry.size / 1048576)} MB` : "");
  }

  const want = () => { if (queued || url || !inSight || !box.isConnected) return; queued = true; waiting.push(read); pump(); };

  if (!files) return mark("");
  eye ||= new IntersectionObserver((entries) => { for (const e of entries) watched.get(e.target)?.(e.isIntersecting); }, { rootMargin: "200px" });
  watched.set(box, (seen) => { inSight = seen; if (seen) want(); else free(); });
  eye.observe(box);
}
