// Files and folders dropped on the conversation, or chosen with the composer's add button, go
// into the project's folder (ADR 0035), through the upload calls a folder sent from another
// computer uses (ADR 0030). The composer then names them, so the message the person sends tells
// the agent. A folder chosen from the sidebar becomes a new project the same way. Works the same
// with a runtime on this computer or elsewhere.
//
// Images are the exception: the composer shows each as a small picture and sends it with the
// message (`attachImages` on the origin says the composer can). They still go into the project
// folder the same way, so the conversation and the agent find them there.

import { h, icon, $ } from "./dom.js";
import { holder } from "./hold.js";

/// The most bytes one call carries (base64 adds a third), and the most files.
const CALL = 2 * 1024 * 1024;
const CALL_FILES = 200;
/// Tries of one call when the connection fails; every upload call can be sent again.
const TRIES = 3;

/// What the model reads: every provider takes these.
const IMAGE = /\.(png|jpe?g|gif|webp)$/i;
/// The most bytes of an image the host sends the model, and the longest side a model reads well.
/// A larger image is made smaller before it is sent: a screenshot of a large display is.
const IMAGE_BYTES = 3_500_000;
const IMAGE_SIDE = 1568;
const isImage = (file) => /^image\/(png|jpeg|gif|webp)$/.test(file.type) || IMAGE.test(file.name);

/// One set of files on its way at a time, from a drop or a picker.
let busy = null;

export function acceptDrops(api, captureDraft, zone, { accepts, captureOrigin } = {}) {
  let depth = 0;
  const hint = h("div.drop-hint", { hidden: true }, h("div.drop-hint-box", icon("plus"), h("span", "Drop to add to the project")));
  zone.append(hint);
  // A document open in the stage takes its own drops.
  const ours = (e) => [...(e.dataTransfer?.types || [])].includes("Files")
    && (accepts ? accepts() : !e.target.closest?.(".stage"));
  const show = (on) => {
    hint.hidden = !on;
    if (!on) depth = 0;
  };

  zone.addEventListener("dragenter", (e) => {
    if (!ours(e)) return;
    e.preventDefault();
    depth++;
    show(true);
  });
  zone.addEventListener("dragover", (e) => {
    if (!ours(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "copy";
  });
  zone.addEventListener("dragleave", (e) => {
    if (!ours(e)) return;
    if (--depth <= 0) show(false);
  });
  zone.addEventListener("drop", (e) => {
    if (!ours(e)) return;
    e.preventDefault();
    show(false);
    const dropped = droppedItems(e.dataTransfer);
    const target = captureOrigin ? null : api.at(api.summary().location);
    const origin = captureOrigin ? captureOrigin() : { uploadApi: target, appendDraft: captureDraft(target.location), attachImages: true };
    if (!origin) return;
    once(origin.uploadApi, async () => {
      origin.started?.();
      try {
        await addToProject(origin.uploadApi, origin.appendDraft, await dropped(), origin.progressTarget, origin.attachImages);
      } finally { origin.finished?.(); }
    });
  });
}

/// The system's file chooser (a phone has no drag and drop): the files go into the project.
export function chooseFiles(api, captureDraft, options = {}) {
  choose({ multiple: true }, (files) => addFiles(api, captureDraft, files, options));
}

/// Files the person already holds (chosen, pasted): into the project, then named in the
/// composer, images as pictures.
export function addFiles(api, captureDraft, files, { captureOrigin, progressTarget } = {}) {
  const target = captureOrigin ? null : api.at(api.summary().location);
  const origin = captureOrigin ? captureOrigin() : {
    uploadApi: target,
    appendDraft: captureDraft(target.location),
    progressTarget,
    attachImages: true,
  };
  if (!origin) return;
  once(origin.uploadApi, async () => {
    origin.started?.();
    try {
      await addToProject(origin.uploadApi, origin.appendDraft,
        files.map((file) => ({ path: file.name, file })), origin.progressTarget, origin.attachImages);
    } finally { origin.finished?.(); }
  });
}

/// `files` into the project's folder: the paths they got there, in the same order, or nothing
/// while other files are on their way. `upload` hears how many bytes went and says to stop.
export function uploadFiles(api, files, upload) {
  const list = numbered(files.map((file) => ({ path: file.name, file })), new Set());
  return once(api, async () => {
    const { added, as } = await send(api, list, upload, { method: "upload_add", params: {} });
    // An older runtime does not say which name became which path: it answers them sorted.
    return as ? list.map(({ path }) => as[path]) : added;
  });
}

/// What was dropped goes into the project, and `done` gets the runtime's answer. Progress is
/// shown in `progressTarget`.
export function dropIntoProject(api, dataTransfer, progressTarget, done) {
  // Read now: the dropped items are readable only during the event.
  const dropped = droppedItems(dataTransfer);
  once(api, async () => {
    const list = await dropped();
    if (!list.length) return api.toast("There is nothing to add: only files are added, and the folders had none.");
    const progress = new Progress(list, "Adding", undefined, progressTarget);
    try {
      done(await send(api, list, progress, { method: "upload_add", params: {} }));
    } catch (e) {
      api.toast(progress.stopped ? "Stopped. Nothing was added." : `The files were not added: ${e.message}`);
    } finally {
      progress.remove();
    }
  });
}

/// The files of a drop, taken during the event; the list comes when asked. Entries see into
/// folders. Files that have no place on a disk (made by a page) cannot be read through them:
/// then the files as dropped.
function droppedItems(dataTransfer) {
  const entries = [...(dataTransfer.items || [])].map((i) => i.kind === "file" && i.webkitGetAsEntry?.()).filter(Boolean);
  const files = [...dataTransfer.files];
  const plain = () => files.map((file) => ({ path: file.name, file }));
  return async () => (entries.length ? walkAll(entries).catch(plain) : plain());
}

/// A folder from this device becomes a new project on the runtime, wherever it runs (ADR 0030
/// calls), and opens. A browser cannot hand the runtime a path, so it sends the files.
export function uploadFolder(api) {
  const windowApi = Object.assign(Object.create(api), {
    call: (method, params) => api.windowCall({
      upload_parts: "upload_project_parts",
      upload_project: "upload_project_finish",
      upload_cancel: "upload_project_cancel",
    }[method] || method, params),
  });
  choose({ multiple: true, webkitdirectory: true }, (files) => once(windowApi, async () => {
    // `top/inner/file.txt`: the folder's name, then the path inside it.
    const name = (files[0]?.webkitRelativePath || "").split("/")[0] || "Project";
    const list = files.map((file) => ({ path: file.webkitRelativePath.split("/").slice(1).join("/") || file.name, file }));
    if (!list.length) return api.toast("There is nothing to add: only files are added, and the folders had none.");
    const progress = new Progress(list, "Uploading", name);
    try {
      const project = await send(windowApi, list, progress, { method: "upload_project", params: { name } });
      await api.openProject(project.id);
    } catch (e) {
      api.toast(progress.stopped ? "Stopped. Nothing was added." : `The folder was not uploaded: ${e.message}`);
    } finally {
      progress.remove();
    }
  }));
}

function once(api, work) {
  if (busy) return api.toast("Files are still being added. Wait for them, or stop them first.");
  return (busy = work().finally(() => (busy = null)));
}

function choose(attrs, picked) {
  const input = h("input", { type: "file", hidden: true, ...attrs });
  input.addEventListener("change", () => {
    const files = [...(input.files || [])];
    input.remove();
    if (files.length) picked(files);
  });
  input.addEventListener("cancel", () => input.remove());
  document.body.append(input);
  input.click();
}

async function addToProject(api, complete, list, progressTarget, attach = false) {
  if (!list.length) return api.toast("There is nothing to add: only files are added, and the folders had none.");
  if (attach) await Promise.all(list.filter((f) => !f.path.includes("/") && isImage(f.file)).map(fitImage));
  const fits = attach ? uniquePictures(list) : [];
  const pictures = fits.filter((p) => p.file.size <= IMAGE_BYTES);
  for (const p of fits) if (!pictures.includes(p)) api.toast(`${p.path} is too large to show the agent (3.5 MB at most).`);
  const progress = new Progress(list, "Adding", undefined, progressTarget);
  try {
    const { added, as } = await send(api, list, progress, { method: "upload_add", params: {} });
    // `as` says which dropped name became which path (a name in use gets a number). An older
    // runtime does not say: its files are named in the draft, as before.
    const shown = as ? pictures.filter((p) => as[p.path]) : [];
    const images = shown.map((p) => ({ path: as[p.path], name: p.path, url: URL.createObjectURL(p.file) }));
    const named = added.filter((path) => !images.some((i) => i.path === path));
    if (!images.length) complete(`Added to the project: ${added.join(", ")}`);
    else complete(named.length ? `Added to the project: ${named.join(", ")}` : "", images);
  } catch (e) {
    api.toast(progress.stopped ? "Stopped. Nothing was added." : `The files were not added: ${e.message}`);
  } finally {
    progress.remove();
  }
}

/// An image over the limit becomes a PNG of at most `IMAGE_SIDE` pixels, or a JPEG when that is
/// still too big. One the browser cannot read stays as it is, and the host says why it refuses it.
async function fitImage(item) {
  const { file } = item;
  if (file.size <= IMAGE_BYTES) return;
  let bitmap;
  try {
    bitmap = await createImageBitmap(file);
  } catch {
    return;
  }
  const scale = Math.min(1, IMAGE_SIDE / Math.max(bitmap.width, bitmap.height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(bitmap.width * scale));
  canvas.height = Math.max(1, Math.round(bitmap.height * scale));
  canvas.getContext("2d").drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  bitmap.close?.();
  for (const [type, quality] of [["image/png"], ["image/jpeg", 0.9], ["image/jpeg", 0.7]]) {
    const blob = await new Promise((done) => canvas.toBlob(done, type, quality));
    if (!blob || blob.size > IMAGE_BYTES) continue;
    const name = file.name.replace(/\.[^.]*$/, "") + (type === "image/png" ? ".png" : ".jpg");
    item.file = new File([blob], name, { type });
    item.path = name;
    return;
  }
}

/// The images among `list`: files at the top of the drop. Two with one name (screenshots pasted
/// one after the other are all `image.png`) get a number, so each is its own file.
function uniquePictures(list) {
  const picture = (f) => !f.path.includes("/") && isImage(f.file);
  return numbered(list.filter(picture), new Set(list.filter((f) => !picture(f)).map((f) => f.path.split("/")[0])));
}

/// Gives each of `list` a path no other and nothing `taken` has.
function numbered(list, taken) {
  for (const item of list) {
    let path = item.path;
    for (let n = 2; taken.has(path); n++) path = item.path.replace(/(\.[^.]*)?$/, ` ${n}$1`);
    taken.add(path);
    item.path = path;
  }
  return list;
}

/// Send `list` in calls of at most `CALL` bytes (a part of a large file, or many small ones),
/// then finish the upload with `last` (into the open project, or a new one). A stop or a
/// failure removes what was sent.
async function send(api, list, progress, last) {
  const upload = "drop-" + [...crypto.getRandomValues(new Uint8Array(12))].map((b) => b.toString(16).padStart(2, "0")).join("");
  const call = (method, params) => retry(() => api.call(method, { upload, ...params }));
  try {
    await call("upload_parts", { parts: [] });
    let batch = [];
    let bytes = 0;
    const flush = async () => {
      if (!batch.length) return;
      if (progress.stopped) throw new Error("stopped");
      await call("upload_parts", { parts: batch });
      progress.sent(bytes);
      batch = [];
      bytes = 0;
    };
    for (const { path, file } of list) {
      let offset = 0;
      do {
        const piece = file.slice(offset, offset + CALL - bytes);
        batch.push({ path, offset, data: await base64(piece) });
        bytes += piece.size;
        offset += piece.size;
        if (bytes >= CALL || batch.length >= CALL_FILES) await flush();
      } while (offset < file.size);
    }
    await flush();
    if (progress.stopped) throw new Error("stopped");
    return await call(last.method, last.params);
  } catch (e) {
    api.call("upload_cancel", { upload }).catch(() => {});
    throw e;
  }
}

/// The line above the composer while files are sent: what, how far, and Stop.
class Progress {
  constructor(list, verb, what, target) {
    this.total = list.reduce((n, f) => n + f.file.size, 0);
    this.done = 0;
    this.stopped = false;
    this.holding = holder();
    this.holding(true);
    this.text = h("span.queued-t");
    this.what = what || (list.length === 1 ? list[0].path : `${list.length} files`);
    this.el = h("div.queued.adding", h("span.queued-k", verb), this.text,
      h("button.icon-btn.small", { title: "Stop", "aria-label": "Stop", onclick: () => this.stop() }, icon("x")));
    if (target) target.append(this.el);
    else $("#queue").before(this.el);
    this.paint();
  }
  sent(bytes) {
    this.done += bytes;
    this.paint();
  }
  paint() {
    const p = this.total ? Math.min(100, Math.round((this.done / this.total) * 100)) : 0;
    this.text.textContent = `${this.what} · ${p}%`;
    this.el.style.setProperty("--p", `${p}%`);
  }
  stop() {
    this.stopped = true;
    this.text.textContent = `${this.what} · stopping`;
  }
  remove() {
    this.el.remove();
    this.holding(false);
  }
}

/// Every file under the dropped entries, with its path from the top of the drop.
async function walkAll(entries) {
  const out = [];
  for (const e of entries) await walk(e, "", out);
  return out;
}

async function walk(entry, dir, out) {
  const path = dir ? `${dir}/${entry.name}` : entry.name;
  if (entry.isFile) {
    out.push({ path, file: await new Promise((ok, no) => entry.file(ok, no)) });
  } else if (entry.isDirectory) {
    const reader = entry.createReader();
    // A folder answers in batches until one is empty.
    for (;;) {
      const batch = await new Promise((ok, no) => reader.readEntries(ok, no));
      if (!batch.length) break;
      for (const child of batch) await walk(child, path, out);
    }
  }
}

export function base64(blob) {
  return new Promise((ok, no) => {
    const r = new FileReader();
    r.onload = () => ok(String(r.result).split(",", 2)[1] || "");
    r.onerror = () => no(r.error);
    r.readAsDataURL(blob);
  });
}

async function retry(fn) {
  for (let i = 1; ; i++) {
    try {
      return await fn();
    } catch (e) {
      // Only a lost connection (fetch throws a TypeError) is worth another try; the runtime's
      // own answer is final.
      if (i >= TRIES || !(e instanceof TypeError)) throw e;
    }
  }
}
