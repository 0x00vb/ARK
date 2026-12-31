// One open plugin: its code where it can reach nothing (`plugin-run.js`), the rows it was given,
// and its screen (`plugin-screen.js`). What crosses, all of it:
//
//   to the code     { start: { shapes, kept } }, { event }, { changed }, { answer: n, value } or { answer: n, refused }
//   from the code   { screen }, { ask: n, op: "rows" | "write", input }, { keep }

import { h } from "./dom.js";
import { runPlugin } from "./plugin-run.js";
import { pluginScreen } from "./plugin-screen.js";
import { t } from "./words.js";

/// How long the code may take to hear something before it reads as not responding.
const HEARS = 5000;
const KEPT = 64 * 1024;
/// Refusals only the code can mend: the person has nothing to change.
const MISTAKES = new Set(["name_field", "wrong_kind", "unknown_field", "unknown_option", "unknown_table", "unknown_name", "read_only", "unreadable", "id", "row_id"]);
/// Those that repeat what was sent, which may be what the person typed.
const REPEATS = new Set(["unknown_option", "unknown_name"]);
const WORDS = { failed: t("This stopped working."), "too much": t("This stopped working."), silent: t("Not responding") };

/// What a pick or a field said, put in a value again: `{ text: { text: "Ana" } }` is `{ text: "Ana" }`.
const once = (value) => {
  const [[kind, inner] = [], ...more] = Object.entries(value ?? {});
  const said = inner && typeof inner === "object" ? Object.values(inner) : [];
  return said.length === 1 && !more.length ? { [kind]: said[0] } : value;
};
/// `"Ana"` in a text field is `{ text: "Ana" }`. An amount is never guessed: 45 is not said to be cents.
const BARE = new Set(["text", "date", "choice", "link"]);
const kinds = (shapes, role) => new Map(shapes.filter((shape) => !role || shape.id === role).flatMap((shape) => shape.fields.map((field) => [field.id, field.kind])));
const typed = (value, kind) => (typeof value === "string" && BARE.has(kind) ? { [kind]: value } : once(value));
const each = (values, how) => Object.fromEntries(Object.entries(values).map(([name, value]) => [name, how(value, name)]));
const plain = (input, shapes) => ({
  ...input,
  ...(input?.equals && { equals: each(input.equals, (value, name) => typed(value, kinds(shapes, input.role).get(name))) }),
  ...(Array.isArray(input?.ops) && { ops: input.ops.map((op) => op?.values ? { ...op, values: each(op.values, (put, name) => put?.is ? { ...put, is: typed(put.is, kinds(shapes, op.role).get(name)) } : put) } : op) }),
});

/// `open()` answers the plugin with its code and a handle, `call(handle, op, input)` what the
/// runtime says, both `{ refused }` for a no. `kept` reads and writes what the code keeps.
/// `refused(why)` when it cannot open, `list(role)` shows one of its lists. `fix(said)`, where
/// someone can mend the code, is asked for by the person with why it stopped. `shows` reads and
/// changes a row's files for the page, by the handle: `held(handle, row, field)` and
/// `put(handle, row, rev, field, paths)`. The code has no part in it. Returns
/// `{ element, changed, stop, restart }`: `changed()` says that rows it may show are others now.
export function livePlugin({ open, call, kept, refused, list, fix = null, shows = null }) {
  const screenEl = h("div.pl-screen");
  const again = h("button.btn.small", { type: "button", onclick: () => void start() }, t("Reopen"));
  let because = "";
  const mend = fix && h("button.btn.primary.small", { type: "button", onclick: () => fix(because) }, t("Ask to fix it"));
  const words = h("span");
  const line = h("div.pl-over", { role: "status", hidden: true }, words, again, mend);
  const element = h("div.pl", screenEl, line);
  /// In a trial it goes on, with the way to mend it in sight: the code alone knows it was refused.
  const mistaken = (op, input, refused) => {
    const about = refused.about === undefined || REPEATS.has(refused.code) ? "" : ` ${JSON.stringify(refused.about)}`;
    const asked = op === "write" ? (Array.isArray(input?.ops) ? input.ops : []).slice(0, 5).map((o) => `${o?.op} ${o?.role || "row"} { ${Object.keys(o?.values || {}).join(", ")} }`).join("; ") : `role ${input?.role}`;
    because = `ARK refused its ${op}: ${refused.code}${about}. It sent: ${asked}`.slice(0, 500);
    words.textContent = op === "write" ? t("It could not save this.") : t("It could not read a list.");
    again.hidden = true;
    line.hidden = false;
  };
  let run = null, plugin = null, screen = null, waiting = 0, turn = 0;

  const over = (why, said = "") => {
    clearTimeout(waiting);
    run = null;
    if (!WORDS[why]) return;
    screenEl.inert = true;
    because = said || (why === "silent" ? "It did not answer for 5 seconds." : why === "too much" ? "It sent too much at once." : "");
    words.textContent = WORDS[why];
    again.hidden = false;
    line.hidden = false;
  };
  const stop = (why = "stopped", said) => { const was = run; run = null; was?.stop(); over(why, said); };
  const tell = (what) => {
    if (!run) return;
    run.send(what);
    clearTimeout(waiting);
    waiting = setTimeout(() => stop("silent"), HEARS);
  };

  /// A handle ends after an hour without a call: the same version goes on with another.
  async function held(ask) {
    try { return await ask(plugin.handle); }
    catch (error) {
      if (error.refused?.code !== "ended") throw error;
      const next = await open();
      if (next?.refused || next.code !== plugin.code) throw error;
      plugin = next;
      return ask(plugin.handle);
    }
  }
  const files = shows && {
    ark: shows.ark,
    held: (row, field) => held((handle) => shows.held(handle, row, field)),
    put: (row, rev, field, paths) => held((handle) => shows.put(handle, row, rev, field, paths)),
  };

  async function start() {
    const mine = ++turn;
    stop();
    let got;
    try { got = await open(); } catch { got = null; }
    if (mine !== turn) return;
    if (!got) return over("failed");
    if (got.refused) return refused(got.refused);
    plugin = got;
    line.hidden = true;
    // What was on screen stays until there is something to draw.
    screenEl.inert = true;
    screen = pluginScreen(screenEl, { decimals: got.decimals, event: (event) => tell({ event }), open: list, files });
    const live = runPlugin(got.code, { onSaid: (said) => { if (run === live) hear(said); }, onEnded: (why, said) => { if (run === live) over(why, said); } });
    run = live;
    tell({ start: { shapes: got.shapes, kept: kept.read() } });
  }

  function hear(said) {
    if (said?.heard) return clearTimeout(waiting);
    if (said && "screen" in said) {
      try { screenEl.inert = false; screen.draw(said.screen); } catch (error) { const said = `The screen is not one ARK can draw. It needs ${error.message}`.slice(0, 500); console.warn("A plugin's screen:", said); stop("failed", said); }
    } else if (said && "keep" in said) {
      const text = JSON.stringify(said.keep);
      if (text.length > KEPT) stop("too much"); else kept.write(said.keep);
    } else if (Number.isSafeInteger(said?.ask) && (said.op === "rows" || said.op === "write")) void answer(said);
    else stop("failed", "It sent something that is not a screen, a question or what it keeps.");
  }

  async function answer({ ask, op, input: said }) {
    const mine = run, input = plain(said, plugin.shapes);
    let got = await call(plugin.handle, op, input).catch(() => ({ refused: { code: "away" } }));
    // An hour without a call ends a handle. The same version goes on as if nothing happened.
    if (got.refused?.code === "ended" && run === mine) {
      const next = await open().catch(() => null);
      if (run !== mine) return;
      if (next?.refused) { stop(); return refused(next.refused); }
      if (next && next.code !== plugin.code) return void start();
      if (!next) got = { refused: { code: "away" } };
      else { plugin = next; got = await call(plugin.handle, op, input).catch(() => ({ refused: { code: "away" } })); }
    }
    if (run !== mine) return;
    if (mend && MISTAKES.has(got.refused?.code)) mistaken(op, input, got.refused);
    else if (op === "write" && !got.refused) line.hidden = true;
    tell(got.refused ? { answer: ask, refused: got.refused } : { answer: ask, value: got });
  }

  void start();
  return { element, changed: () => { screen?.refresh(); tell({ changed: true }); }, stop: () => { turn++; stop(); }, restart: () => void start() };
}
