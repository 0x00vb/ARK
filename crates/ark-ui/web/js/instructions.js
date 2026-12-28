// Settings › Agents › For every agent: what the person tells all their agents (ADR 0171). It
// is kept as they stop typing and when they leave the field; agents read it from their next
// message, on every computer of theirs.

import { h } from "./dom.js";

const REST = 800;

function section(el, ark) {
  const field = h("textarea.setting-text", {
    "aria-label": "For every agent", rows: 5, disabled: true,
    placeholder: "Be direct. Before building, ask who it is for and what it is worth to them.",
  });
  const said = h("p.setting-said", { role: "status" });
  let kept = null;
  let timer = 0;
  let saving = null;

  const say = (words, bad = false) => {
    said.textContent = words;
    said.classList.toggle("bad", bad);
  };
  const save = async () => {
    clearTimeout(timer);
    if (saving) return saving;
    const text = field.value.trim();
    if (kept === null || text === kept) return;
    saving = ark.call("instructions_set", { text }).then(
      () => { kept = text; say("Saved"); return true; },
      (e) => { say(e.message || String(e), true); return false; });
    const ok = await saving;
    saving = null;
    // What was typed meanwhile.
    if (ok) await save();
  };
  field.addEventListener("input", () => {
    say("");
    clearTimeout(timer);
    timer = setTimeout(save, REST);
  });
  field.addEventListener("blur", save);

  const load = async () => {
    try {
      const v = await ark.call("instructions");
      // Words being typed are the person's: a read never replaces them.
      if (kept === null || field.value.trim() === kept) field.value = v.text;
      kept = v.text;
      field.maxLength = v.max;
      field.disabled = false;
    } catch (e) {
      say(e.message || String(e), true);
    }
  };
  el.append(field, said);
  load();
  return { refresh: load, dispose: save };
}

/// Offer the section when the host keeps the words.
export async function registerInstructions(ark) {
  const has = await ark.call("instructions").then((v) => typeof v?.text === "string", () => false);
  if (has) ark.setting({ id: "instructions", title: "For every agent", page: "agents", builtin: true, render: (el) => section(el, ark) });
}
