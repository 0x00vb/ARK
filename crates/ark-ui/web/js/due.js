// When a task is due: a day (`2026-12-28`), or a time on one with its zone
// (`2026-12-28T15:00:00+01:00[Europe/Madrid]`), as ark-orchestrate's `Due` keeps it. The page
// shows both on this computer's clock.

const two = (n) => String(n).padStart(2, "0");
const dayOf = (d) => `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;

/// The date `days` from today, `YYYY-MM-DD`, on this computer's clock.
export function dayFrom(days, from = new Date()) {
  const d = new Date(from);
  d.setDate(d.getDate() + days);
  return dayOf(d);
}

/// `{ day, at, ms }`: `at` is `HH:MM`, or null for a whole day. Null when it is not due.
export function readDue(due) {
  if (!due) return null;
  if (due.length === 10) return { day: due, at: null, ms: new Date(`${due}T23:59:59`).getTime() };
  const d = new Date(due.replace(/\[.*$/, ""));
  return Number.isNaN(+d) ? null : { day: dayOf(d), at: `${two(d.getHours())}:${two(d.getMinutes())}`, ms: +d };
}

export function writeDue(day, at) {
  if (!day) return "";
  return at ? `${day}T${at}[${Intl.DateTimeFormat().resolvedOptions().timeZone}]` : day;
}

export const isLate = (due, now = Date.now()) => (readDue(due)?.ms ?? Infinity) < now;

/// "Today", "Tomorrow 15:00", "28 Dec". `plain` names the date even when it is near.
export function dueWords(due, plain = false) {
  const read = readDue(due);
  if (!read) return "";
  const { day, at } = read;
  const near = plain ? null : { [dayFrom(0)]: "Today", [dayFrom(1)]: "Tomorrow", [dayFrom(-1)]: "Yesterday" }[day];
  const words = near || new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", ...(day.slice(0, 4) === dayFrom(0).slice(0, 4) ? {} : { year: "numeric" }) }).format(new Date(`${day}T00:00:00`));
  return at ? `${words} ${at}` : words;
}
