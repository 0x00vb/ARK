// The control for each kind of field: the form of a section's row and a plugin's screen use these.

import { h, icon } from "./dom.js";
import { dayFrom } from "./due.js";
import { mark, optionOf, options, parse, show } from "./section-values.js";
import { pick } from "./pick.js";
import { t } from "./words.js";

const CHIPS = 5;

/// What is typed in the control of field `f`: `typed()` reads it, `set(text)` keeps it, `wrong(words)`
/// says what is not right, `by` is how amounts are shown. Answers `{ control, put }`: `put()` shows
/// what `typed()` says now.
export const inputs = { text: words, number: amount, money: amount, date, choice };

function amount(f, { typed, set, wrong, by }) {
  const input = h("input.sched-input", { inputmode: "decimal", autocomplete: "off", "aria-label": f.label, value: typed() });
  // Only what a number is written with gets in.
  input.onbeforeinput = (e) => { if (e.data && /[^\d٠-٩۰-۹٫٬\u061c\u200e\u200f.,\s\u00a0\u202f'’\-−]/.test(e.data)) e.preventDefault(); };
  input.oninput = () => set(input.value);
  input.onblur = () => {
    const got = parse(f, input.value, by);
    if (got.wrong) wrong(got.wrong); else if (got.value) { set(show(f, got.value, by)); input.value = typed(); }
  };
  return { control: h("span.sect-amount", f.kind === "money" ? h("span.sect-mark", { "aria-hidden": "true" }, mark(f.currency)) : null, input), put: () => { input.value = typed(); } };
}

function words(f, { typed, set }) {
  const input = h("textarea.sched-words", { rows: 1, maxlength: "4000", "aria-label": f.label }, typed());
  input.oninput = () => set(input.value);
  return { control: input, put: () => { input.value = typed(); } };
}

function date(f, { typed, set }) {
  // An empty date control shows today, as if it were set.
  const control = h("div.sect-file");
  const put = () => {
    const input = h("input.sched-input", { type: "date", "aria-label": f.label, value: typed() });
    input.onchange = () => { set(input.value); if (!input.value) put(); };
    control.replaceChildren(...(typed() ? [input, h("button.icon-btn", { type: "button", "aria-label": t("Take {field} out", { field: f.label }), onclick: () => { set(""); put(); control.firstChild.focus(); } }, icon("x"))]
      : [h("button.btn.small", { type: "button", "aria-label": t("Add {field}", { field: f.label }), onclick: () => { set(dayFrom(0)); put(); control.firstChild.focus(); } }, t("Add date"))]));
  };
  put();
  return { control, put };
}

function choice(f, { typed, set }) {
  const listed = options(f);
  const now = optionOf(f, typed());
  if (now?.removed) listed.push(now);
  if (listed.length > CHIPS) {
    const list = pick(f.label, [["", t("None")], ...listed.map((o) => [o.id, o.label])], typed(), { onchange: () => set(list.value) });
    return { control: list, put: () => { list.value = typed(); } };
  }
  const chips = h("div.sched-agents", { role: "group", "aria-label": f.label });
  const put = () => { for (const b of chips.children) b.setAttribute("aria-pressed", String(b.dataset.id === typed())); };
  // A second press takes the choice back.
  chips.append(...listed.map((o) => h("button.sect-chip", { type: "button", "data-id": o.id, onclick: () => { set(typed() === o.id ? "" : o.id); put(); } }, o.tone ? h("span.sect-dot", { "data-tone": o.tone }) : null, o.label)));
  put();
  return { control: chips, put };
}
