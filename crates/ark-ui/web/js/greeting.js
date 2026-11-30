// The first line of an empty chat. It is written here, not by the model: nothing is sent, nothing
// is stored, and it costs no tokens. Every chat says the same line, so a reload or another chat
// never reads differently.

import { registry } from "./ext.js";

// [with the person's name, without it]
const LINES = Object.freeze([
  ["Hi {name}. What are we working on today?", "Hi. What are we working on today?"],
]);

/// The first word of the person's name from the app's `ark.profile`, or "" when it has none.
/// An email address is not a name.
export function personName() {
  try {
    const name = String(registry.profile?.()?.name || "").trim();
    return name.includes("@") ? "" : name;
  } catch (e) {
    console.error(e);
    return "";
  }
}

export function greetingFor() {
  const [named, plain] = LINES[0];
  const name = personName().split(/\s+/)[0];
  return name ? named.replace("{name}", name) : plain;
}

export const GREETING_LINES = LINES;
