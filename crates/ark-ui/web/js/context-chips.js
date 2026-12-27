// Context attached to a chat (`ark.setChip`): one chip over its message field per id, whose text
// leaves with that chat's next message. Kept by chat, so it never goes to another one.

const chats = new Map();
const listeners = new Set();
/// Chips on their way with a message: not shown, not taken again, until the message is
/// accepted (`sent`) or not (`kept`).
const flying = new WeakSet();

const changed = () => { for (const fn of listeners) fn(); };

/// `chip`: `{ label, text, taken?(), sent?(), kept?(), removed?() }`, or null to take it away. A
/// message carries it (`taken`), then was accepted (`sent`) or not (`kept`).
export function setChip(chat, id, chip) {
  const chips = chats.get(chat) || new Map();
  if (chip) chips.set(id, chip);
  else chips.delete(id);
  if (chips.size) chats.set(chat, chips);
  else chats.delete(chat);
  changed();
}

export const chipsOf = (chat) => [...(chats.get(chat) || [])].filter(([, chip]) => !flying.has(chip));

export function removeChip(chat, id) {
  const chip = chats.get(chat)?.get(id);
  if (!chip) return;
  setChip(chat, id, null);
  chip.removed?.();
}

/// What goes with a message of `chat`, or null when nothing is attached.
export function takeChips(chat) {
  const taken = chipsOf(chat);
  if (!taken.length) return null;
  for (const [, chip] of taken) { flying.add(chip); chip.taken?.(); }
  changed();
  let open = true;
  const settle = (accepted) => {
    if (!open) return;
    open = false;
    for (const [id, chip] of taken) {
      flying.delete(chip);
      if (!accepted) { chip.kept?.(); continue; }
      if (chats.get(chat)?.get(id) === chip) setChip(chat, id, null);
      chip.sent?.();
    }
    changed();
  };
  return { text: taken.map(([, chip]) => chip.text).join("\n\n"), sent: () => settle(true), kept: () => settle(false) };
}

export function onChips(fn) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/// A message's words with what was attached to them.
export const withContext = (text, context) => [text, context?.text].filter(Boolean).join("\n\n");
