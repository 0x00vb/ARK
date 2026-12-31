// How much of each AI plan is used: Settings > Usage, and the line above the composer when a
// plan will end before it resets. The host's `plan_usage` computes; this only says it.

import { h, clear } from "./dom.js";

const STALE_MS = 5 * 60_000;
const FOOT = "Use outside ARK or on your other computers counts in the percentage, not in the lists.";

const capital = (word) => word.charAt(0).toUpperCase() + word.slice(1);
const sameDay = (a, b) => a.toDateString() === b.toDateString();
const dayName = (date) => date.toLocaleDateString("en-US", { weekday: "short" });
const clock = (date) => date.toLocaleTimeString("en-US", date.getMinutes() ? { hour: "numeric", minute: "2-digit" } : { hour: "numeric" }).replace(/\s/g, " ");

/// A moment in Unix seconds: `4:20 PM` today, else `Sun 9 AM`.
const when = (seconds) => {
  const date = new Date(seconds * 1000);
  return sameDay(date, new Date()) ? clock(date) : `${dayName(date)} ${clock(date)}`;
};
const runsOutAt = (seconds) => (sameDay(new Date(seconds * 1000), new Date()) ? `today ${when(seconds)}` : when(seconds));
/// The reset as the line says it: the day, or the time when it is today.
const resetDay = (seconds) => {
  const date = new Date(seconds * 1000);
  return sameDay(date, new Date()) ? clock(date) : dayName(date);
};

const length = (minutes) => {
  if (!minutes) return "Limit";
  if (minutes === 10080) return "Week";
  if (minutes % 1440 === 0) return minutes === 1440 ? "Day" : `${minutes / 1440} days`;
  if (minutes % 60 === 0) return minutes === 60 ? "1 hour" : `${minutes / 60} hours`;
  return `${minutes} minutes`;
};
const windowName = (w) => (w.bucket ? `${capital(w.bucket)}, ${length(w.minutes).toLowerCase()}` : length(w.minutes));

const passed = (w) => w.resets_at != null && w.resets_at * 1000 <= Date.now();
const full = (w) => !passed(w) && w.used_percent >= 100;
const ending = (w) => !passed(w) && w.used_percent < 100 && w.runs_out != null;
const fullWords = (w) => `${capital(w.bucket)} is full${w.resets_at ? ` until ${resetDay(w.resets_at)}` : ""}.`;

const bar = (percent, tone) => {
  const fill = h("span.usage-fill");
  fill.style.width = `${Math.min(100, Math.max(0, percent))}%`;
  return h("span.usage-bar", { "data-tone": tone, "aria-hidden": "true" }, fill);
};

function windowRows(w) {
  if (passed(w)) return [h("div.usage-window", h("span", windowName(w)), h("span.usage-was", `Reset ${when(w.resets_at)}. No number since.`))];
  const tone = full(w) ? "full" : ending(w) || w.used_percent >= 80 ? "near" : null;
  const note = full(w) ? (w.bucket ? fullWords(w) : "Limit reached.")
    : ending(w) ? `At today's pace it runs out ${runsOutAt(w.runs_out)}, before it resets.` : null;
  return [
    h("div.usage-window", h("span", windowName(w)), bar(w.used_percent, tone), h("span.usage-percent", `${w.used_percent}% used`),
      h("span.usage-reset", w.resets_at ? `resets ${when(w.resets_at)}` : "")),
    note ? h("p.usage-note", note) : null,
  ];
}

const BY = [
  ["agent", "Agent", (use) => use.agent || "Chats"],
  ["model", "Model", (use) => (/^[a-z]+$/.test(use.model) ? capital(use.model) : use.model)],
  ["day", "Day", (use) => use.day],
];

const dayWords = (day, today) => {
  if (day === today) return "Today";
  if (day === today - 1) return "Yesterday";
  const date = new Date(day * 86_400_000);
  return date.toLocaleDateString("en-US", today - day < 7 ? { weekday: "short", timeZone: "UTC" } : { month: "short", day: "numeric", timeZone: "UTC" });
};

/// ARK's use of one plan, summed by what `by` names: the largest first, days newest first.
function shares(uses, by, today) {
  const key = BY.find(([id]) => id === by)[2];
  const sums = new Map();
  for (const use of uses) sums.set(key(use), (sums.get(key(use)) || 0) + use.share);
  const rows = [...sums].sort(by === "day" ? (a, b) => b[0] - a[0] : (a, b) => b[1] - a[1]);
  return rows.map(([name, share]) => h("div.usage-share",
    h("span.usage-name", by === "day" ? dayWords(name, today) : name), bar(share), h("span", share < 0.5 ? "<1%" : `${Math.round(share)}%`)));
}

function planBlock(plan, today, chosen) {
  const block = h("section.usage-plan", h("h2", plan.name));
  if (!plan.windows.length) block.append(h("p.usage-note", "No numbers yet. They arrive with the next reply."));
  block.append(...plan.windows.flatMap(windowRows).filter(Boolean));
  if (plan.reported_ms != null && Date.now() - plan.reported_ms > STALE_MS)
    block.append(h("p.usage-heard", `Last reported ${when(plan.reported_ms / 1000)}`));
  if (!plan.uses.length) return block;
  const rows = h("div.usage-shares");
  const buttons = BY.map(([id, label]) => h("button.seg", { type: "button", onclick: () => show(id) }, label));
  const show = (by) => {
    chosen.set(plan.account, by);
    buttons.forEach((button, i) => button.setAttribute("aria-pressed", String(BY[i][0] === by)));
    clear(rows).append(...shares(plan.uses, by, today));
  };
  show(chosen.get(plan.account) || "agent");
  block.append(h("div.segs", { role: "group", "aria-label": `${plan.name} use by` }, buttons), rows);
  return block;
}

/// The one window the line speaks for: the one that ends first, else a full window of one
/// model or feature (a full plan has its own waiting line). Closed ones stay closed.
function spoken(report) {
  const windows = report.plans.flatMap((plan) => plan.windows.map((w) => ({ plan, w })));
  const key = ({ plan, w }) => `ark-usage-closed:${[plan.account, w.bucket, w.minutes, w.resets_at].join("|")}`;
  const open = (one) => !localStorage.getItem(key(one));
  const out = windows.filter((one) => ending(one.w)).sort((a, b) => a.w.runs_out - b.w.runs_out);
  const one = out.find(open) || windows.find((each) => each.w.bucket && full(each.w) && open(each));
  if (!one) return null;
  const { plan, w } = one;
  let words = fullWords;
  if (ending(w)) {
    // With several running out, the window is named too. A bucket that repeats the plan's name
    // says nothing.
    const bucket = w.bucket?.toLowerCase() === plan.name.split(",")[0].toLowerCase() ? null : w.bucket;
    const several = out.filter((each) => !bucket || (each.plan === plan && each.w.bucket === bucket)).length > 1;
    const which = `${bucket ? ` ${capital(bucket)}` : ""}${several ? ` ${length(w.minutes).toLowerCase()}` : ""}`;
    words = () => `At today's pace, ${plan.name}${which} runs out ${runsOutAt(w.runs_out)}, before it resets ${resetDay(w.resets_at)}.`;
  }
  return { key: key(one), words: words(w) };
}

// One line above each composer, all saying the same.
const lines = new Set();
let source = null, said = null, asked = 0;

function draw(line) {
  line.hidden = !said;
  clear(line);
  if (!said) return;
  const { key } = said;
  // Hidden at once; the read may find another window to speak for.
  const close = () => { localStorage.setItem(key, "1"); said = null; lines.forEach(draw); refresh(); };
  line.append(
    h("span.usage-words", said.words, " ", h("button.link.notice-action", { type: "button", onclick: source.openUsage }, "Usage")),
    h("button.usage-close", { type: "button", "aria-label": "Close", onclick: close }, "×"));
}

async function refresh() {
  const mine = ++asked;
  let report = null;
  try { report = await source.read(); } catch (error) { console.debug("plan usage", error); }
  if (mine !== asked) return;
  said = (report?.plans && spoken(report)) || null;
  lines.forEach(draw);
}

/// The line above a composer, first in `dock`. Returns how to let it go.
export function usageLine(dock) {
  const line = h("div.usage-line", { role: "status", hidden: true });
  dock.prepend(line);
  lines.add(line);
  draw(line);
  return () => lines.delete(line);
}

/// What the lines say: `read` gives the report and `refresh` reads it again. A computer that
/// cannot give one shows nothing.
export function usageLines(read, openUsage) {
  source = { read, openUsage };
  return { refresh };
}

/// Settings > Usage.
export function registerUsage(ark, read) {
  ark.setting({
    id: "usage",
    title: "Usage",
    icon: "gauge",
    builtin: true,
    render(el) {
      const view = h("div.usage-page");
      el.append(view);
      const chosen = new Map();
      const refresh = async () => {
        try {
          const report = await read();
          clear(view).append(...(report.plans.length
            ? [...report.plans.map((plan) => planBlock(plan, report.today, chosen)), h("p.usage-foot", FOOT)]
            : [h("p.usage-note", "Nothing used yet.")]));
        } catch (error) {
          console.debug("plan usage", error);
          clear(view).append(h("p.settings-none", String(error.message || error)));
        }
        view.dataset.ready = "";
      };
      refresh();
      return { refresh };
    },
  });
}
