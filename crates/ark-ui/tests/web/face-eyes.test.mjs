// The life of a face's eyes (ADR 0145), driven with a stand-in browser: a clock, a pointer, an
// observer and a media query the test controls.

import assert from "node:assert/strict";
import { test } from "node:test";
import { createFaceEyes } from "../../web/js/face-eyes.js";

function target() {
  const listeners = new Map();
  return {
    listeners,
    hidden: false,
    addEventListener(type, fn) { (listeners.get(type) ?? listeners.set(type, new Set()).get(type)).add(fn); },
    removeEventListener(type, fn) { listeners.get(type)?.delete(fn); },
    fire(type, event = {}) { for (const fn of [...(listeners.get(type) ?? [])]) fn(event); },
    count(type) { return listeners.get(type)?.size ?? 0; },
  };
}

function browser({ reduced = false, fine = true, random = () => 0.5 } = {}) {
  let clock = 0;
  let next = 1;
  const timers = new Map();
  const frames = [];
  const media = {
    "(prefers-reduced-motion: reduce)": { matches: reduced, ...target() },
    "(hover: hover) and (pointer: fine)": { matches: fine, ...target() },
  };
  const doc = target();
  doc.documentElement = target();
  const win = target();
  let observer;
  class Observer {
    constructor(callback) { this.callback = callback; this.targets = new Set(); observer = this; }
    observe(el) { this.targets.add(el); }
  }
  const env = {
    doc, win,
    IntersectionObserver: Observer,
    matchMedia: (query) => media[query],
    raf: (fn) => frames.push(fn),
    now: () => clock,
    setTimeout: (fn, ms) => { timers.set(next, { at: clock + ms, fn }); return next++; },
    clearTimeout: (id) => timers.delete(id),
    random,
    shown: (eye) => eye.shown !== false,
  };
  return {
    env, doc, win, media,
    pending: () => timers.size,
    advance(ms) {
      const end = clock + ms;
      for (;;) {
        const due = [...timers].filter(([, t]) => t.at <= end).sort((a, b) => a[1].at - b[1].at)[0];
        if (!due) break;
        clock = due[1].at;
        timers.delete(due[0]);
        due[1].fn();
      }
      clock = end;
    },
    frame() { while (frames.length) frames.shift()(); },
    see(face, isIntersecting = true) {
      observer.callback([{ target: face, isIntersecting, boundingClientRect: face.getBoundingClientRect() }]);
    },
    move(x, y, pointerType = "mouse") { doc.fire("pointermove", { clientX: x, clientY: y, pointerType }); this.frame(); },
  };
}

function face(x = 100, y = 100, size = 64) {
  const eyes = [{ style: {} }, { style: {} }];
  return {
    eyes,
    isConnected: true,
    getBoundingClientRect: () => ({ left: x - size / 2, top: y - size / 2, width: size, height: size }),
  };
}

function watched(options, f = face()) {
  const page = browser(options);
  const watch = createFaceEyes(page.env);
  watch(f, ...f.eyes);
  page.see(f);
  return { page, f };
}

const translate = (f) => f.eyes.map((eye) => eye.style.translate ?? "");
const scale = (f) => f.eyes.map((eye) => eye.style.scale ?? "");

test("both eyes blink on their own and open again", () => {
  const { page, f } = watched();
  assert.deepEqual(scale(f), ["", ""]);
  let closed = false;
  for (let t = 0; t < 8000 && !closed; t += 10) {
    page.advance(10);
    closed = scale(f).every((s) => s === "1 0.1");
  }
  assert.ok(closed, "a blink within 8 s");
  page.advance(120);
  assert.deepEqual(scale(f), ["", ""], "open again");
});

test("the eyes glance a little and come back", () => {
  const { page, f } = watched();
  let away = false;
  for (let t = 0; t < 10000 && !away; t += 10) {
    page.advance(10);
    away = translate(f).every((v) => v !== "");
  }
  assert.ok(away, "a glance within 10 s");
  const [x, y] = translate(f)[0].split(" ").map(parseFloat);
  assert.ok(Math.abs(x) <= 64 * 0.045 && Math.abs(y) <= 64 * 0.025, `small: ${x} ${y}`);
  page.advance(1000);
  assert.deepEqual(translate(f), ["", ""], "back at rest");
});

test("a pointer near the face pulls the eyes toward it, and away lets them go", () => {
  const { page, f } = watched();
  page.move(190, 100);
  const [x, y] = translate(f)[0].split(" ").map(parseFloat);
  assert.ok(x > 0 && x <= 64 * 0.05, `right, within reach: ${x}`);
  assert.equal(y, 0);
  page.move(100, 20);
  const [, up] = translate(f)[0].split(" ").map(parseFloat);
  assert.ok(up < 0, "up");
  page.move(600, 100);
  assert.deepEqual(translate(f), ["", ""], "beyond 200 px they rest");
  page.move(150, 100);
  assert.notEqual(translate(f)[0], "");
  page.doc.documentElement.fire("pointerleave");
  assert.deepEqual(translate(f), ["", ""], "a pointer that leaves the window lets go");
});

test("reduced motion keeps the eyes still and costs nothing", () => {
  const { page, f } = watched({ reduced: true });
  assert.equal(page.pending(), 0, "no timers");
  assert.equal(page.doc.count("pointermove"), 0, "no listeners");
  page.advance(20000);
  page.move(150, 100);
  assert.deepEqual(translate(f), ["", ""]);
  assert.deepEqual(scale(f), ["", ""]);
});

test("asking for reduced motion while it runs stops it at once", () => {
  const { page, f } = watched();
  page.move(150, 100);
  assert.notEqual(translate(f)[0], "");
  page.media["(prefers-reduced-motion: reduce)"].matches = true;
  page.media["(prefers-reduced-motion: reduce)"].fire("change");
  assert.deepEqual(translate(f), ["", ""]);
  assert.equal(page.pending(), 0);
  page.media["(prefers-reduced-motion: reduce)"].matches = false;
  page.media["(prefers-reduced-motion: reduce)"].fire("change");
  assert.ok(page.pending() > 0, "alive again");
});

test("a hidden tab does no work and resumes when shown", () => {
  const { page, f } = watched();
  page.doc.hidden = true;
  page.doc.fire("visibilitychange");
  assert.equal(page.pending(), 0);
  assert.equal(page.doc.count("pointermove"), 0);
  page.advance(30000);
  assert.deepEqual(scale(f), ["", ""]);
  page.doc.hidden = false;
  page.doc.fire("visibilitychange");
  assert.ok(page.pending() > 0);
  assert.equal(page.doc.count("pointermove"), 1);
});

test("a face out of view has no timers and the listeners go with the last one", () => {
  const { page, f } = watched();
  assert.equal(page.doc.count("pointermove"), 1);
  page.see(f, false);
  assert.equal(page.pending(), 0);
  assert.equal(page.doc.count("pointermove"), 0);
  assert.equal(page.doc.count("scroll"), 0);
  page.see(f, true);
  assert.equal(page.doc.count("pointermove"), 1);
});

test("a face whose eyes the app keeps hidden is never brought to life", () => {
  const plain = face();
  plain.eyes.forEach((eye) => { eye.shown = false; });
  const { page } = watched({}, plain);
  page.advance(5000);
  assert.equal(page.pending(), 0, "it looks a few times, then leaves it be");
  assert.equal(page.doc.count("pointermove"), 0);
});

test("eyes an app shows after the face was seen still come alive", () => {
  const late = face();
  late.eyes.forEach((eye) => { eye.shown = false; });
  const { page } = watched({}, late);
  assert.equal(page.doc.count("pointermove"), 0);
  late.eyes.forEach((eye) => { eye.shown = true; });
  page.advance(1100);
  assert.equal(page.doc.count("pointermove"), 1);
  assert.ok(page.pending() > 0);
});

test("watching a face twice keeps one life, and leaving view stops every timer", () => {
  const page = browser();
  const watch = createFaceEyes(page.env);
  const f = face();
  watch(f, ...f.eyes);
  watch(f, ...f.eyes);
  page.see(f);
  const timers = page.pending();
  assert.equal(timers, 2, "one blink and one glance");
  page.see(f, false);
  assert.equal(page.pending(), 0);
});

test("a face under 24 px only blinks", () => {
  const small = face(100, 100, 20);
  const { page, f } = watched({}, small);
  page.move(150, 100);
  assert.deepEqual(translate(f), ["", ""], "no follow");
  let blinked = false;
  for (let t = 0; t < 12000; t += 10) {
    page.advance(10);
    assert.deepEqual(translate(f), ["", ""], "no glance");
    blinked ||= scale(f)[0] === "1 0.1";
  }
  assert.ok(blinked);
});

test("a touch pointer or a device without a mouse never follows, but still blinks", () => {
  const { page, f } = watched();
  page.move(150, 100, "touch");
  assert.deepEqual(translate(f), ["", ""]);
  const coarse = watched({ fine: false });
  coarse.page.move(150, 100);
  assert.deepEqual(translate(coarse.f), ["", ""]);
  assert.ok(coarse.page.pending() > 0, "blink and glance timers run");
});

test("pointer moves are coalesced to one frame and a settled pointer writes nothing", () => {
  const { page, f } = watched();
  let writes = 0;
  const eye = f.eyes[0];
  let value = "";
  Object.defineProperty(eye.style, "translate", { get: () => value, set: (v) => { writes++; value = v; } });
  page.doc.fire("pointermove", { clientX: 150, clientY: 100, pointerType: "mouse" });
  page.doc.fire("pointermove", { clientX: 151, clientY: 100, pointerType: "mouse" });
  page.doc.fire("pointermove", { clientX: 152, clientY: 100, pointerType: "mouse" });
  page.frame();
  assert.equal(writes, 1);
  page.move(152, 100);
  assert.equal(writes, 1, "same place, no write");
});
