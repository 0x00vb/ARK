// The chat likely to be opened next, read before it is: one read at a time, and little kept.
// It only reads; who asks says how (`intend`), and who opens takes what was kept, once.

const MOST = 6;
// A long chat's newest page measured 5.6 MB and 0.9 s on this computer.
const ROOM = 8 * 1024 * 1024;
// A read slower than this is a far or busy computer: nothing more is read ahead for a while.
const SLOW_MS = 1500;
const PAUSE_MS = 60_000;

const store = new Map();
let timer = 0;
let next = null;
let reading = false;
let paused = 0;
// A read still under way when a chat is opened is late: what it brings is not kept, as the chat
// that wanted it asks for itself and would never take it.
let late = false;

export const has = (key) => store.has(key);

const held = () => [...store.values()].reduce((sum, it) => sum + it.size, 0);
/// Half the room is taken: another read unasked would push out what was just read.
export const full = () => held() > ROOM / 2;

export function keep(key, value) {
  if (late) return;
  const size = JSON.stringify(value).length;
  if (size > ROOM) return;
  store.delete(key);
  store.set(key, { value, size });
  let total = held();
  for (const [old, it] of store) {
    if (store.size <= MOST && total <= ROOM) break;
    store.delete(old);
    total -= it.size;
  }
}

export function take(key) {
  const got = store.get(key)?.value;
  store.delete(key);
  return got;
}

/// `read` once the person has stayed `delay` ms on what it is for. A newer wish replaces the one
/// waiting.
export function intend(read, delay = 120) {
  forget();
  timer = setTimeout(() => { next = read; void run(); }, delay);
}

/// Drops the read still waiting: the person left the row, or opened a chat.
export function forget() {
  clearTimeout(timer);
  next = null;
}

/// The person opened a chat: nothing waiting is read, and nothing under way is kept.
export function opened() {
  forget();
  late = reading;
}

/// For a job of several reads, asked between them: a chat was opened, the window is hidden or a
/// newer wish waits.
export const stopped = () => late || document.hidden || !!next;

async function run() {
  if (reading || !next) return;
  const read = next;
  next = null;
  if (document.hidden || Date.now() < paused) return;
  reading = true;
  const from = Date.now();
  try {
    await read();
  } catch {
    // Reading ahead is not asked for: opening the chat says what is wrong.
  }
  if (Date.now() - from > SLOW_MS) paused = Date.now() + PAUSE_MS;
  reading = false;
  late = false;
  void run();
}
