// What makes a Terminal on another computer act like one here: a program's copy reaches this
// computer's clipboard (OSC 52), and a file dropped on the Terminal is at its prompt. A
// Terminal of this computer does the same.

import { h } from "./dom.js";
import { dropIntoProject } from "./drop.js";

/// The most bytes a program may put on the clipboard at once.
export const CLIPBOARD_BYTES = 100 * 1024;

/// The words of an OSC 52 write (`c;<base64>`), or null. A read (`c;?`) is never answered:
/// what runs there must not see what is copied here.
export function clipboardText(data) {
  const at = data.indexOf(";");
  if (at < 0) return null;
  const encoded = data.slice(at + 1);
  if (!encoded || encoded.length > Math.ceil(CLIPBOARD_BYTES / 3) * 4) return null;
  try {
    const bytes = Uint8Array.from(atob(encoded), (c) => c.charCodeAt(0));
    if (bytes.length > CLIPBOARD_BYTES) return null;
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes) || null;
  } catch {
    return null;
  }
}

/// Take `term`'s copies, only while the person is in it. `button` says when the clipboard
/// changed, and copies on a click where the browser allows nothing else. Returns `past(text)`, for output written again
/// (history, a reconnect): a copy in it happened before and is not made again.
export function clipboardWrites(term, button) {
  let old = 0;
  let waiting = "";
  let gone;
  const say = (words, done) => {
    clearTimeout(gone);
    button.textContent = words;
    button.disabled = done;
    button.hidden = false;
    if (done) gone = setTimeout(() => { button.hidden = true; }, 1400);
  };
  const copy = (text) => navigator.clipboard.writeText(text).then(
    () => say("Copied", true),
    () => { waiting = text; say("Copy", false); },
  );
  button.onclick = () => { void copy(waiting); term.focus(); };
  term.parser.registerOscHandler(52, (data) => {
    const text = old ? null : clipboardText(data);
    if (text !== null && document.hasFocus() && document.activeElement === term.textarea) void copy(text);
    return true;
  });
  return (text) => {
    old += 1;
    term.write(text, () => { old -= 1; });
  };
}

export const copyButton = () => h("button.btn.small.term-copy", { type: "button", hidden: true }, "Copy");

/// `path` as one word at a shell's prompt: nothing in it runs, and no key in it is Enter.
export function quotedPath(path) {
  // PowerShell, the Terminal of a Windows computer. Its names hold no control characters.
  if (/^([A-Za-z]:[\\/]|\\\\)/.test(path)) return `'${path.replace(/['\u2018\u2019\u201a\u201b]/g, "$&$&")}'`;
  if (/[\x00-\x1f\x7f]/.test(path)) {
    const named = { "\n": "\\n", "\r": "\\r", "\t": "\\t", "\\": "\\\\", "'": "\\'" };
    return `$'${path.replace(/[\x00-\x1f\x7f\\']/g, (c) => named[c] || `\\x${c.charCodeAt(0).toString(16).padStart(2, "0")}`)}'`;
  }
  return `'${path.replace(/'/g, "'\\''")}'`;
}

/// What is typed after `upload_add` answered: each file or folder added, quoted, with a space
/// after. A runtime too old to say where the project is gets names relative to it.
export function typedPaths({ root, added }) {
  const windows = /^([A-Za-z]:[\\/]|\\\\)/.test(root || "");
  const sep = windows ? "\\" : "/";
  const at = root ? root.replace(/[\\/]$/, "") + sep : "./";
  return added.map((name) => `${quotedPath(at + name)} `).join("");
}

/// Files dropped on a Terminal are copied into its project, on the computer it runs on, and
/// their paths are typed at the prompt, not entered. A web page never learns where a file is
/// on this computer, so a Terminal here gets a copy too.
export function dropOnTerminal(el, target) {
  const files = (e) => [...(e.dataTransfer?.types || [])].includes("Files");
  for (const type of ["dragenter", "dragover", "dragleave", "drop"]) {
    el.addEventListener(type, (e) => {
      if (!files(e)) return;
      e.preventDefault();
      e.stopPropagation();
      if (type === "dragover") e.dataTransfer.dropEffect = "copy";
      if (type !== "drop") return;
      const { api, term } = target();
      if (!api || !term) return;
      dropIntoProject(api, e.dataTransfer, el, (answer) => {
        term.paste(typedPaths(answer));
        term.focus();
      });
    });
  }
}
