// The words of one line as a task: "Call the bank tomorrow 15:00 @nova" is what to do, when and
// who. Only words that are clearly a day, a time or an agent are taken; the rest stays as typed.

import { dayFrom, writeDue } from "./due.js";

const WEEK = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const DAY = /(?<=\s)(?:on )?(today|tomorrow|(?:sun|mon|tues?|wed(?:nes)?|thu(?:rs)?|fri|sat(?:ur)?)(?:day)?)(?=\s)/i;
const TIME = /(?<=\s)(?:at )?(\d{1,2}):(\d{2})(?=\s)|(?<=\s)(?:at )?(\d{1,2})(?::(\d{2}))?\s?(am|pm)(?=\s)/i;
// "at 9" with nothing after it is a time too; before 7 it is the afternoon.
const HOUR = /(?<=\s)at (\d{1,2})\s*$/i;
const plain = (s) => s.toLocaleLowerCase().replace(/[\s_-]+/g, "");

/// `{ title, agent, day, at, due }` of `text`; `agents` are the ones a task can go to.
export function quickAdd(text, agents = [], now = new Date()) {
  let rest = ` ${text.trim()} `;
  const out = { title: "", agent: null, day: null, at: null };
  const take = (match) => { rest = `${rest.slice(0, match.index)} ${rest.slice(match.index + match[0].length)}`; };
  const at = /(?<=\s)@(\S+)/.exec(rest);
  if (at) {
    const word = plain(at[1]);
    const named = (a) => [a.title, a.name].filter(Boolean).map(plain);
    const found = agents.find((a) => named(a).includes(word)) || agents.find((a) => named(a).some((n) => n.startsWith(word)));
    if (found) { out.agent = found; take(at); }
  }
  const time = TIME.exec(rest);
  if (time) {
    let hour = Number(time[1] ?? time[3]);
    const minute = Number(time[2] ?? time[4] ?? 0), half = time[5]?.toLowerCase();
    const fits = minute < 60 && (half ? hour >= 1 && hour <= 12 : hour < 24);
    if (fits) {
      if (half) hour = hour % 12 + (half === "pm" ? 12 : 0);
      out.at = `${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`;
      take(time);
    }
  }
  const day = DAY.exec(rest);
  if (day) {
    const word = day[1].toLowerCase();
    const ahead = word === "today" ? 0 : word === "tomorrow" ? 1 : (WEEK.indexOf(word.slice(0, 3)) - now.getDay() + 7) % 7 || 7;
    out.day = dayFrom(ahead, now);
    take(day);
  }
  const bare = out.at ? null : HOUR.exec(rest);
  if (bare && Number(bare[1]) < 24) {
    const hour = Number(bare[1]);
    out.at = `${String(hour > 0 && hour < 7 ? hour + 12 : hour).padStart(2, "0")}:00`;
    take(bare);
  }
  if (out.at && !out.day) {
    const [hh, mm] = out.at.split(":").map(Number);
    out.day = dayFrom(hh * 60 + mm > now.getHours() * 60 + now.getMinutes() ? 0 : 1, now);
  }
  out.title = rest.trim().replace(/\s+/g, " ");
  out.due = writeDue(out.day, out.at);
  return out;
}
