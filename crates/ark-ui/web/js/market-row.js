// One row and one page for whatever can be added: a plugin, a skill.

import { h, icon } from "./dom.js";

/// A button does something; what is only so is words.
export const marketState = (words) => h("span.market-skill-state", words);

export const marketRow = ({ id, name, summary, art, action, open }) => h("div.market-row", { "data-id": id },
  h("button.market-open", { type: "button", onclick: open, "aria-label": `View ${name}` },
    art, h("span.market-copy", h("strong", name), h("small", summary))), action);

/// The head of a page: the way back, what it is, and the one thing to do.
export const marketHead = ({ name, summary, art, action, back }) => h("header.market-detail",
  h("button.icon-btn.market-back", { type: "button", title: "Back", "aria-label": "Back", onclick: back }, icon("arrow-left")),
  art, h("div.market-detail-copy", h("h2", name), h("p", summary)), action);

/// `[label, value]` of what is known.
export const marketFacts = (facts) => {
  const known = facts.filter(([, value]) => value);
  return known.length ? h("dl.market-facts", known.map(([label, value]) => h("div", h("dt", label), h("dd", value)))) : null;
};

/// What the person has first, then what they can add.
export const marketGroups = (entries, has, row) => [["Installed", entries.filter(has)], ["Available", entries.filter((entry) => !has(entry))]]
  .filter(([, group]) => group.length)
  .map(([title, group]) => h("section", h("h2.market-heading", title), h("div.market-grid", group.map(row))));
