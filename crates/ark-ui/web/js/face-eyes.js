// Life for a face: its eyes blink, glance around and, when a mouse is close, follow it.
//
// A face carries two empty `span.face-eye` children (`dom.js` `faceEyes`). They are hidden until
// the app's CSS shows and places them, so a page without that CSS is unchanged. This module only
// writes `translate` and `scale` on those spans; the CSS transition on `.face-eye` does the
// easing, so there is no frame loop. Only faces in view are alive, and none while the tab is
// hidden or the person asked for reduced motion.

const NEAR = 200; // px from a face's centre where it starts to look at the pointer
const FADE_FROM = 120; // px: the look is full inside this, easing to none at NEAR
const MIN_FOLLOW = 24; // px: a smaller face only blinks
const REACH = { x: 0.05, y: 0.04 }; // furthest the eyes travel, as a fraction of the face
const GLANCE = { x: 0.045, y: 0.025 };
const BLINK_EVERY = [3000, 7000];
const GLANCE_EVERY = [4000, 9000];
const GLANCE_HOLD = [450, 900];
const BLINK_HOLD = 110;
const RECT_MAX_AGE = 1000;
// Each blink and glance repaints. Past this many live faces their timers stretch, so a screen of
// thirty faces does about as much work a second as six.
const BUSY_FACES = 6;
const LOOKS = 3; // times to check again whether the app shows the eyes
const LOOK_EVERY = 1000;

const between = (random, [lo, hi]) => lo + (hi - lo) * random();
const tenth = (n) => Math.round(n * 10) / 10;

export function browserEnv() {
  const g = globalThis;
  if (typeof g.IntersectionObserver !== "function" || !g.document || typeof g.matchMedia !== "function") return null;
  return {
    doc: g.document,
    win: g,
    IntersectionObserver: g.IntersectionObserver,
    matchMedia: g.matchMedia.bind(g),
    raf: g.requestAnimationFrame.bind(g),
    now: () => g.performance.now(),
    setTimeout: g.setTimeout.bind(g),
    clearTimeout: g.clearTimeout.bind(g),
    random: Math.random,
    shown: (eye) => g.getComputedStyle(eye).display !== "none",
  };
}

/// `env` is the browser, or a stand-in in tests. Returns `watch(face, left, right)`. A face whose
/// eyes the app keeps hidden (no eye art for that face) is never brought to life.
export function createFaceEyes(env) {
  const { doc, win } = env;
  const reducedQuery = env.matchMedia("(prefers-reduced-motion: reduce)");
  const fineQuery = env.matchMedia("(hover: hover) and (pointer: fine)");
  const states = new WeakMap(); // face element -> state; a face that leaves the page is not held
  const inView = new Set();
  let running = 0;
  let pointer = null;
  let frame = false;
  let dirty = true;
  let rectsAt = -Infinity;

  const allowed = () => !reducedQuery.matches && !doc.hidden;

  function setGaze(state, x, y) {
    x = tenth(x);
    y = tenth(y);
    if (state.gaze.x === x && state.gaze.y === y) return;
    state.gaze = { x, y };
    const value = x === 0 && y === 0 ? "" : `${x}px ${y}px`;
    for (const eye of state.eyes) eye.style.translate = value;
  }

  function setClosed(state, closed) {
    const value = closed ? "1 0.1" : "";
    for (const eye of state.eyes) eye.style.scale = value;
  }

  function later(state, name, ms, run) {
    env.clearTimeout(state.timers[name]);
    state.timers[name] = env.setTimeout(() => {
      state.timers[name] = null;
      run();
    }, ms);
  }

  const calm = () => Math.max(1, running / BUSY_FACES);

  function armBlink(state, ms = between(env.random, BLINK_EVERY) * calm()) {
    later(state, "blink", ms, () => {
      setClosed(state, true);
      later(state, "open", BLINK_HOLD, () => {
        setClosed(state, false);
        armBlink(state, env.random() < 0.18 ? 220 : undefined);
      });
    });
  }

  function armGlance(state) {
    later(state, "glance", between(env.random, GLANCE_EVERY) * calm(), () => {
      if (state.near || state.size < MIN_FOLLOW) return armGlance(state);
      const sign = () => (env.random() < 0.5 ? -1 : 1);
      setGaze(state, sign() * state.size * GLANCE.x * (0.5 + env.random() / 2), (env.random() - 0.5) * 2 * state.size * GLANCE.y);
      later(state, "return", between(env.random, GLANCE_HOLD), () => {
        if (!state.near) setGaze(state, 0, 0);
        armGlance(state);
      });
    });
  }

  function start(state) {
    if (state.live) return;
    if (!env.shown(state.eyes[0])) {
      // The app's CSS may arrive after the face: look again a few times, then leave it be.
      if (state.looks++ < LOOKS) later(state, "wake", LOOK_EVERY, () => start(state));
      return;
    }
    state.live = true;
    running++;
    if (running === 1) listen(true);
    armBlink(state, between(env.random, [800, BLINK_EVERY[1] * calm()]));
    armGlance(state);
  }

  function stop(state) {
    for (const name of Object.keys(state.timers)) env.clearTimeout(state.timers[name]);
    state.timers = {};
    state.looks = 0;
    if (!state.live) return;
    state.live = false;
    running--;
    state.near = false;
    setClosed(state, false);
    setGaze(state, 0, 0);
    if (running === 0) listen(false);
  }

  function sync() {
    for (const state of inView) (allowed() ? start : stop)(state);
  }

  function refresh() {
    for (const state of inView) {
      const r = state.face.getBoundingClientRect();
      state.rect = { x: r.left + r.width / 2, y: r.top + r.height / 2 };
      state.size = r.width;
    }
    dirty = false;
    rectsAt = env.now();
  }

  function follow() {
    frame = false;
    if (!pointer) return;
    if (dirty || env.now() - rectsAt > RECT_MAX_AGE) refresh();
    for (const state of inView) {
      if (!state.live || state.size < MIN_FOLLOW || !state.rect) continue;
      const dx = pointer.x - state.rect.x;
      const dy = pointer.y - state.rect.y;
      const dist = Math.hypot(dx, dy);
      if (dist >= NEAR) {
        if (state.near) {
          state.near = false;
          setGaze(state, 0, 0);
        }
        continue;
      }
      state.near = true;
      const fade = dist <= FADE_FROM ? 1 : 1 - (dist - FADE_FROM) / (NEAR - FADE_FROM);
      const pull = Math.min(1, dist / (state.size * 0.6)) * fade;
      const ux = dist ? dx / dist : 0;
      const uy = dist ? dy / dist : 0;
      setGaze(state, ux * pull * state.size * REACH.x, uy * pull * state.size * REACH.y);
    }
  }

  function onMove(event) {
    if (event.pointerType === "touch" || !fineQuery.matches) return;
    pointer = { x: event.clientX, y: event.clientY };
    if (!frame) {
      frame = true;
      env.raf(follow);
    }
  }

  function onLeave() {
    pointer = null;
    for (const state of inView) {
      if (!state.near) continue;
      state.near = false;
      setGaze(state, 0, 0);
    }
  }

  const markDirty = () => { dirty = true; };

  function listen(on) {
    const act = on ? "addEventListener" : "removeEventListener";
    doc[act]("pointermove", onMove, { passive: true });
    doc[act]("scroll", markDirty, { capture: true, passive: true });
    win[act]("resize", markDirty, { passive: true });
    win[act]("blur", onLeave);
    doc.documentElement?.[act]("pointerleave", onLeave);
    if (!on) pointer = null;
  }

  doc.addEventListener("visibilitychange", sync);
  reducedQuery.addEventListener("change", sync);

  const observer = new env.IntersectionObserver((entries) => {
    for (const entry of entries) {
      const state = states.get(entry.target);
      if (!state) continue;
      if (entry.isIntersecting) {
        const r = entry.boundingClientRect;
        state.rect = { x: r.left + r.width / 2, y: r.top + r.height / 2 };
        state.size = r.width;
        inView.add(state);
        if (allowed()) start(state);
      } else {
        inView.delete(state);
        stop(state);
      }
    }
  });

  return function watch(face, ...eyes) {
    if (states.has(face)) return;
    states.set(face, { face, eyes, rect: null, size: 0, gaze: { x: 0, y: 0 }, near: false, live: false, looks: 0, timers: {} });
    observer.observe(face);
  };
}

let watcher;

/// Starts the life of one face; nothing happens where the browser cannot observe visibility.
export function watchFace(face, ...eyes) {
  if (watcher === undefined) {
    const env = browserEnv();
    watcher = env ? createFaceEyes(env) : null;
  }
  watcher?.(face, ...eyes);
}
