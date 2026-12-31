// Watches a chat while a test drives it, and says what a person would see go wrong: a message or
// step drawn again or moved while it said the same, words that go away, words shown twice, the
// thread moving on its own, a frame with no messages.
//
//   await watch(page);            before the chat is drawn
//   const { faults, stats } = await faultsOf(page);

const PIECES = ".turn, .bubble, .prose, .prose > *, .act, .approval, .turn-files";

/// Runs in the page.
function install(pieces) {
  // Letters and digits only: markup that is still arriving ("**bo") is not a change of words.
  const words = (el) => (el.textContent || "").replace(/[^\p{L}\p{N}]+/gu, "");
  const kind = (el) => pieces.split(", ").find((one) => el.matches(one));
  const under = (node) => (node.nodeType !== 1 ? [] : [...(node.matches(pieces) ? [node] : []), ...node.querySelectorAll(pieces)]);
  const size = (node) => 1 + (node.querySelectorAll?.("*").length || 0);
  const steady = window.steady = {
    faults: [], frames: 0, touched: 0, busy: 0, slowest: 0, holding: null,
    /// Another chat is in the view from now: nothing of the one before is expected.
    forget() { chats.clear(); steady.holding = null; },
    /// The person is reading here: this piece must not move.
    hold(el) { steady.holding = { el, top: el.getBoundingClientRect().top, words: words(el).slice(0, 40) }; },
  };
  /// What each thread on the page has shown.
  const chats = new Map();
  const fault = (what, detail) => {
    const line = `${what}: ${String(detail).slice(0, 90)}`;
    if (!steady.faults.includes(line)) steady.faults.push(line);
  };

  const observer = new MutationObserver((records) => {
    const gone = new Set();
    const came = new Set();
    for (const { removedNodes, addedNodes } of records) {
      for (const node of removedNodes) { steady.touched += size(node); for (const one of under(node)) gone.add(one); }
      for (const node of addedNodes) { steady.touched += size(node); for (const one of under(node)) came.add(one); }
    }
    for (const one of gone) {
      const says = words(one);
      if (!says) continue;
      if (one.isConnected) { if (came.has(one)) fault(`moved ${kind(one)}`, says); continue; }
      if ([...came].some((other) => other.isConnected && kind(other) === kind(one) && words(other) === says)) fault(`drawn again ${kind(one)}`, says);
    }
  });

  const sample = () => {
    steady.frames++;
    for (const at of document.querySelectorAll(".chat-view .thread")) if (at.getClientRects().length) look(at);
  };
  const look = (at) => {
    if (!chats.has(at)) chats.set(at, { seen: new Set(), steps: new Set(), had: false });
    const chat = chats.get(at);
    const { seen, steps } = chat;
    if (at.querySelector(".turn")) chat.had = true;
    else if (chat.had) fault("empty", "a frame with no messages");
    const prose = [...at.querySelectorAll(".bubble, .prose")].filter((el) => el.getClientRects().length).map((el) => ({ el, says: words(el) })).filter((one) => one.says.length > 3);
    // Text grows: what was read is the start of something still there.
    for (const old of [...seen]) {
      if (prose.some((one) => one.says === old)) continue;
      seen.delete(old);
      if (!prose.some((one) => one.says.startsWith(old))) fault("gone", old);
    }
    for (const one of prose) seen.add(one.says);
    const said = prose.filter((one) => one.el.matches(".prose") && one.says.length > 20);
    for (const [i, one] of said.entries()) if (said.some((other, j) => j !== i && other.says.startsWith(one.says))) fault("twice", one.says);
    const calls = new Set([...at.querySelectorAll(".act[data-call]")].map((row) => row.dataset.call));
    for (const call of steps) if (!calls.has(call)) { fault("step gone", call); steps.delete(call); }
    for (const call of calls) steps.add(call);
    const box = at.parentElement;
    if (at.contains(steady.holding?.el) || (steady.holding && !steady.holding.el.isConnected)) {
      const { el, top, words: start } = steady.holding;
      const now = el.isConnected ? el : [...at.querySelectorAll(pieces)].find((other) => words(other).startsWith(start));
      const moved = now ? now.getBoundingClientRect().top - top : NaN;
      if (!(Math.abs(moved) <= 1)) { fault("scrolled by itself", `${Math.round(moved)}px`); steady.holding.top += moved || 0; }
    } else {
      // Twice in a row: a change that came since the last frame is not on screen yet.
      const gap = steady.following ? box.scrollHeight - box.scrollTop - box.clientHeight : 0;
      if (gap > 2 && chat.gap > 2) fault("left the end", `${Math.round(gap)}px`);
      chat.gap = gap;
    }
  };
  // After the frame is laid out, as a person sees it.
  const after = new MessageChannel();
  let began = 0;
  after.port1.onmessage = () => {
    const took = performance.now() - began;
    steady.busy += took;
    steady.slowest = Math.max(steady.slowest, took);
    sample();
  };
  const frame = () => { began = performance.now(); after.port2.postMessage(0); requestAnimationFrame(frame); };
  requestAnimationFrame(frame);
  observer.observe(document.body, { childList: true, subtree: true });
}

export const watch = (page) => page.evaluate(`(${install})(${JSON.stringify(PIECES)})`);

/// What went wrong since the last read, once the page has drawn what came.
export async function faultsOf(page) {
  return page.evaluate(async () => {
    for (let i = 0; i < 3; i++) await new Promise((done) => requestAnimationFrame(done));
    await new Promise((done) => setTimeout(done));
    const { faults, frames, touched, busy, slowest } = window.steady;
    Object.assign(window.steady, { faults: [], frames: 0, touched: 0, busy: 0, slowest: 0 });
    return { faults, stats: { frames, touched, busy, slowest } };
  });
}
