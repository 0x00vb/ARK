// A section as a chart: its rows put together by a date, a choice or a link, how many there are or
// what they add up to. The runtime puts them together; this names the groups and draws them.

import { plot } from "./chart.js";
import { contextMenu } from "./context-menu.js";
import { h, icon } from "./dom.js";
import { NUMBERS } from "./numbers.js";
import { drawnAt, isAmount, partName, showWhole, shownFields } from "./section-values.js";
import { t } from "./words.js";

/// What each section's chart shows, on this computer.
const PICKS = "ark.sections.chart";
/// Dates past this many are a line.
const COLUMNS = 12;
const STEPS = { day: t("Day"), month: t("Month"), year: t("Year") };
const count = new Intl.NumberFormat(NUMBERS);

const picks = () => { try { return JSON.parse(localStorage.getItem(PICKS)) || {}; } catch { return {}; } };
const byFields = (section) => shownFields(section).filter((f) => ["date", "choice", "link"].includes(f.kind));
/// Only what the person adds up: a sum of prices means nothing.
const sums = (section) => shownFields(section).filter((f) => isAmount(f) && f.total);

export const canChart = (section) => byFields(section).length > 0;

/// What the chart of `section` puts together. A field that went is not asked for.
export function grouping(section) {
  const picked = picks()[section.id] || {}, by = byFields(section), of = sums(section);
  const field = by.find((f) => f.id === picked.field) || by.find((f) => f.kind === "date") || by.find((f) => f.id === section.view?.by) || by.find((f) => f.kind === "choice") || by[0];
  const sum = picked.of === null ? null : of.find((f) => f.id === picked.of) || of[0];
  return { field: field.id, ...(field.kind === "date" && picked.step ? { step: picked.step } : {}), ...(sum ? { of: sum.id } : {}) };
}

/// Draws in `place`, again and again. `press` takes the part of a mark and its name.
const drawn = new WeakMap();
export function drawChart(place, { at, how, got, change, press }) {
  const { section, decimals } = at, field = section.fields.find((f) => f.id === how.field);
  // A sum too large to be exact is not there: how many is said instead.
  const sum = got.totals[how.of] && got.groups.every((g) => g.total) ? section.fields.find((f) => f.id === how.of) : null;
  const written = (group) => (sum ? showWhole(sum, group.total, { decimals }) : count.format(group.count));
  const dated = field.kind === "date";
  const marks = got.groups.filter((g) => !dated || g.part !== "none"), loose = dated && got.groups.find((g) => g.part === "none");
  const names = marks.map((g, i) => partName(field, g.part, got.step, got.names, i === 0));
  const set = (to) => { localStorage.setItem(PICKS, JSON.stringify({ ...picks(), [section.id]: { ...picks()[section.id], ...to } })); change(); };

  /// A word of the title that opens what else it can be; plain when there is nothing else.
  const pick = (words, name, items) => {
    if (items.length < 2) return h("span.chart-pick", words);
    const button = h("button.chart-pick", { type: "button", "aria-label": `${name}: ${words}`, "aria-haspopup": "menu", "data-pick": name, onclick: (e) => contextMenu(e, button, items) }, words, icon("chevron-down"));
    return button;
  };
  const what = sum ? sum.label : section.title;
  const title = h("div.chart-title",
    pick(what, t("Show"), [...sums(section).map((f) => ({ label: f.label, current: f.id === sum?.id, run: () => set({ of: f.id }) })), { label: section.title, current: !sum, run: () => set({ of: null }) }]),
    h("span", t("by")),
    pick(field.label, t("By"), byFields(section).map((f) => ({ label: f.label, current: f.id === field.id, run: () => set({ field: f.id }) }))),
    got.step ? pick(STEPS[got.step], t("Step"), Object.entries(STEPS).map(([step, words]) => ({ label: words, current: step === got.step, run: () => set({ step }) }))) : null);
  const total = sum ? showWhole(sum, got.totals[sum.id], { decimals }) : count.format(got.count);
  const chart = {
    title: t("{what} by {field}", { what, field: field.label }),
    type: !dated ? "bar" : marks.length > COLUMNS ? "line" : "column",
    names: names.map((n) => n.full),
    series: [{ name: what, categories: names.map((n) => n.short), values: marks.map((g) => (sum ? drawnAt(sum, g.total, { decimals }) : g.count)), texts: marks.map(written) }],
  };
  if (!drawn.has(place)) drawn.set(place, { figure: plot(), head: h("div.chart-head"), said: "" });
  const kept = drawn.get(place), { figure, head } = kept;
  if (marks.length) figure.put(chart, (i) => press(marks[i].part, names[i].full));
  // Rows come while a menu of the title is open: only a title that says something else is another.
  const said = JSON.stringify([what, got.step, byFields(section).map((f) => [f.id, f.label, f.id === field.id]), sums(section).map((f) => [f.id, f.label])]);
  const focused = head.contains(document.activeElement) ? document.activeElement.dataset.pick : null;
  if (said !== kept.said) { kept.said = said; head.replaceChildren(h("div.chart-total"), title); }
  head.querySelector(".chart-total").textContent = total;
  const under = (loose ? [h("button.chart-loose", { type: "button", onclick: () => press("none", partName(field, "none").full) }, partName(field, "none").full, h("strong", written(loose)))] : []);
  for (const child of [...place.children]) if (child !== head && (child !== figure.element || !marks.length)) child.remove();
  if (marks.length && !figure.element.isConnected) place.append(figure.element);
  if (!head.isConnected) place.prepend(head);
  place.append(...under);
  if (focused && !head.contains(document.activeElement)) place.querySelector(`[data-pick="${focused}"]`)?.focus();
}
