// What a section's fields hold, as a person reads and types it. Amounts and numbers are exact:
// they are read and written digit by digit, never through a floating number.

import { NUMBERS } from "./numbers.js";
import { t } from "./words.js";

const parts = new Intl.NumberFormat(NUMBERS).formatToParts(-12345678.9);
const said = (type, or) => parts.find((p) => p.type === type)?.value || or;
const POINT = said("decimal", ".");
const MINUS = said("minusSign", "-");
/// The mark as `plainNumber` compares it: Arabic has its own.
const LATIN_POINT = POINT === "٫" ? "." : POINT;
const whole = new Intl.NumberFormat(NUMBERS, { useGrouping: true });

export const label = (field) => field.label;
/// The paths a file field holds, in order. One is kept as a text, several as a list.
export const filesOf = (held) => (held ? [].concat(held) : []);
/// The most files one field of a row holds (`ark_core::section::MAX_FILES`).
export const MOST = 10;
export const tooMany = (over) => over === 1 ? t("{most} at most. {over} was not added", { most: MOST, over }) : t("{most} at most. {over} were not added", { most: MOST, over });
/// Two windows changed the files of one row, both from `was`: what either added stays, what
/// either took out goes. The other window's order wins when it changed the order, else this one's.
export function mergedFiles(was, mine, theirs) {
  const moved = theirs.filter((path) => was.includes(path)).join("\n") !== was.filter((path) => theirs.includes(path)).join("\n");
  const [order, other] = moved ? [theirs, mine] : [mine, theirs];
  const stays = (path) => (mine.includes(path) || !was.includes(path)) && (theirs.includes(path) || !was.includes(path));
  return [...order.filter(stays), ...other.filter((path) => stays(path) && !order.includes(path))];
}
export const shownFields = (section) => section.fields.filter((f) => !f.removed);
export const isAmount = (field) => field.kind === "money" || field.kind === "number";
export const options = (field) => (field.options || []).filter((o) => !o.removed);
export const optionOf = (field, id) => (field.options || []).find((o) => o.id === id);

/// `-1234.5` (digits, a point) as this person's language writes it, with `places` decimals kept.
function written(plain, places = 0) {
  const [, minus, digits, part = ""] = /^(-?)(\d+)(?:\.(\d*))?$/.exec(plain);
  const tail = part.padEnd(places, "0");
  return `${minus ? MINUS : ""}${whole.format(BigInt(digits))}${tail ? POINT + tail : ""}`;
}

/// Minor units as digits and a point: `123450` with 2 decimals is `1234.50`.
function unitsToPlain(units, places) {
  const digits = String(Math.abs(units)).padStart(places + 1, "0");
  const at = digits.length - places;
  return `${units < 0 ? "-" : ""}${digits.slice(0, at)}${places ? `.${digits.slice(at)}` : ""}`;
}

/// The currency's mark as the person's language writes it: `$` is one currency, another is `US$`
/// or `ARS`.
export function mark(currency) {
  try {
    return new Intl.NumberFormat(NUMBERS, { style: "currency", currency }).formatToParts(1).find((p) => p.type === "currency").value;
  } catch { return currency; }
}

const day = (text) => { const [y, m, d] = text.split("-").map(Number); return new Date(y, m - 1, d); };
const near = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short" });
const far = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", year: "numeric" });

/// `value` as text; "" when there is none. `decimals`: how many each currency has, from the
/// runtime (a browser's own table differs for some). `names`: of the rows linked to. `short`: an
/// amount with no cents is written without them.
export function show(field, value, { names = {}, decimals = {}, short = false } = {}) {
  if (value == null) return "";
  const held = value[field.kind];
  if (held == null) return "";
  switch (field.kind) {
    case "money": { const places = decimals[field.currency] ?? 2, text = unitsToPlain(held, places); return short && isRound(field, value, { decimals }) ? written(text.split(".")[0]) : written(text, places); }
    case "number": return written(held);
    case "date": { const at = day(held); return (at.getFullYear() === new Date().getFullYear() ? near : far).format(at); }
    case "choice": return optionOf(field, held)?.label || "";
    case "link": return names[held] || "";
    case "file": { const paths = filesOf(held); return paths.length > 1 ? written(String(paths.length)) : paths[0].split("/").pop(); }
    default: return held;
  }
}

const month = new Intl.DateTimeFormat(undefined, { month: "short" }), monthOf = new Intl.DateTimeFormat(undefined, { month: "long", year: "numeric" });
const NEXT = { day: 1, month: 31, year: 366 };

/// What a group of a chart is called: short, for its foot, and in full. `first`: nothing is before
/// it, so it says its year.
export function partName(field, part, step, names = {}, first = false) {
  if (part === "none") return both(t("No {field}", { field: field.label.toLocaleLowerCase() }));
  if (part.other) return both(t("Other"));
  if (part.is) return both((field.kind === "link" ? names[part.is] : optionOf(field, part.is)?.label) || t("No name"));
  const from = day(part.dates.from), to = day(part.dates.to), year = String(to.getFullYear());
  // The oldest are together when they are too many.
  if ((to - from) / 86400000 > NEXT[step]) return both(t("Up to {year}", { year }));
  if (step === "year") return both(year);
  if (step === "day") return { short: near.format(from), full: far.format(from) };
  return { short: first || from.getMonth() === 0 ? `${month.format(from)} ${year}` : month.format(from), full: monthOf.format(from) };
}
const both = (text) => ({ short: text, full: text });

/// An amount as a number to draw with. What is written comes from `show`.
export const drawnAt = (field, value, { decimals = {} } = {}) => (value?.money === undefined ? Number(value?.number ?? 0) : value.money / 10 ** (decimals[field.currency] ?? 2));

/// Whether an amount has no cents.
export const isRound = (field, value, { decimals = {} } = {}) => value?.money === undefined || value.money % 10 ** (decimals[field.currency] ?? 2) === 0;

/// With its currency beside it, where no column or mark says it.
export const showWhole = (field, value, by) => {
  const text = show(field, value, { short: true, ...by });
  if (!text || field.kind !== "money") return text;
  return text.startsWith(MINUS) ? `${MINUS}${mark(field.currency)} ${text.slice(MINUS.length)}` : `${mark(field.currency)} ${text}`;
};

/// Where nothing around it says what it is: a number alone means nothing.
export const showNamed = (field, value, by) => (field.kind === "number" && value ? `${field.label} ${show(field, value, by)}` : showWhole(field, value, by));

/// The digits a person typed, as digits and a point; null when they are not a number. The last
/// mark is the decimal one when it is this language's, or when what follows it cannot be a group.
function plainNumber(text) {
  const typed = text.trim().replace(MINUS, "-").replace(/[\u061c\u200e\u200f٬]/g, "")
    .replace(/[٠-٩۰-۹]/g, (d) => d.charCodeAt(0) & 15).replaceAll("٫", LATIN_POINT).replace(/[\s\u00a0\u202f'’]/g, "");
  if (!/^-?[\d.,]*\d[\d.,]*$/.test(typed)) return null;
  const at = Math.max(typed.lastIndexOf("."), typed.lastIndexOf(","));
  if (at < 0) return typed;
  const sign = typed[at], before = typed.slice(0, at), after = typed.slice(at + 1);
  const other = sign === "." ? "," : ".";
  const grouped = (part, by) => part.split(by).every((g, i) => (i ? g.length === 3 : /^-?\d{1,3}$/.test(g)));
  const alone = !before.includes(sign);
  if (alone && (sign === LATIN_POINT || before.includes(other) || after.length !== 3)) {
    if (before.includes(other) && !grouped(before, other)) return null;
    const lead = before.split(other).join("");
    return `${lead === "" || lead === "-" ? `${lead}0` : lead}${after ? `.${after}` : ""}`;
  }
  return !typed.includes(other) && grouped(typed, sign) ? typed.split(sign).join("") : null;
}

/// What a person typed or picked, as the runtime keeps it: `{ value }`, null when empty, or
/// `{ wrong }` with the words to show.
export function parse(field, text, { decimals = {} } = {}) {
  // Typed as a list, and kept as a text while it is one, which an older ARK reads.
  if (field.kind === "file") { const paths = filesOf(text); return { value: paths.length ? { file: paths.length > 1 ? paths : paths[0] } : null }; }
  const typed = String(text ?? "").trim();
  if (!typed) return { value: null };
  if (!isAmount(field)) return { value: { [field.kind]: typed } };
  const plain = plainNumber(typed);
  if (plain == null) return { wrong: t("Only a number") };
  const places = field.kind === "money" ? decimals[field.currency] ?? 2 : 4;
  const [lead, part = ""] = plain.split(".");
  const kept = part.replace(/0+$/, "");
  if (kept.length > places) return { wrong: places ? t("At most {places} decimals", { places }) : t("No decimals") };
  if (field.kind === "number") {
    if (lead.replace("-", "").length > 14) return { wrong: t("Too large") };
    return { value: { number: kept ? `${lead}.${kept}` : lead } };
  }
  const units = Number(`${lead}${kept.padEnd(places, "0")}`);
  return Number.isSafeInteger(units) ? { value: { money: units || 0 } } : { wrong: t("Too large") };
}

/// The words for a refusal of the runtime, `{ code, about }`, and the field it is about.
export function refusal({ code, about }, section) {
  const field = section?.fields.find((f) => f.id === about || f.id === about?.field || f.label === about?.field);
  const at = field?.id || null;
  switch (code) {
    case "name_field": return { at: section?.fields[0]?.id || null, words: t("It needs a name") };
    case "wrong_kind": return { at, words: t("{field} does not take that", { field: field?.label || t("A field") }) };
    case "below_minimum": return { at, words: t("Not under {min}", { min: written(about.min) }) };
    case "unknown_option":
    case "unknown_row": return { at: null, words: t("That is not there any more.") };
    case "linked": return { at: null, words: t("Something else uses it.") };
    case "taken": return { at: null, words: t("There is one with that name.") };
    case "too_many": return { at: null, words: t("This list is full: {max} is the most.", { max: whole.format(about.max) }) };
    case "no_table": return { at: null, words: t("No table to read in that file. Save it as .xlsx, without a password, or as .csv.") };
    case "too_big": return { at: null, words: t("That is too much at once.") };
    case "stale": return { at: null, words: t("It changed since you opened it.") };
    default: return { at: null, words: t("Not saved. Try again.") };
  }
}
