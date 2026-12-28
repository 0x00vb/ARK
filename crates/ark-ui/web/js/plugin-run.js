// Runs a plugin's code where it can reach nothing (ADR 0174): a worker with no page, started in an
// opaque frame. Two layers, each tested alone in `plugin-wall.test.mjs`: the frame's policy, and
// the lines before the code that delete every name but these.

const KEEP = `globalThis self Object Function Array Number parseFloat parseInt Infinity NaN undefined
Boolean String Symbol Date Promise RegExp Error AggregateError EvalError RangeError ReferenceError
SyntaxError TypeError URIError JSON Math Intl ArrayBuffer DataView Uint8Array Int8Array Uint16Array
Int16Array Uint32Array Int32Array Float32Array Float64Array Uint8ClampedArray BigUint64Array
BigInt64Array Map Set WeakMap WeakSet WeakRef FinalizationRegistry BigInt Proxy Reflect Iterator
decodeURI decodeURIComponent encodeURI encodeURIComponent isFinite isNaN structuredClone setTimeout
clearTimeout setInterval clearInterval queueMicrotask`.split(/\s+/);

/// Leaves the code one name of ours, `ark`: `ark.send(value)` and `ark.on(fn)`. It does not start
/// where something of the browser's could not be taken away. What it heard is answered for it, so
/// code that hangs shows.
function clean(names) {
  const keep = new Set(names), text = JSON.stringify, read = JSON.parse;
  const post = self.postMessage.bind(self), listen = self.addEventListener.bind(self);
  for (let at = self; at && at !== Object.prototype; at = Object.getPrototypeOf(at)) {
    for (const name of Reflect.ownKeys(at)) {
      if (keep.has(name) || name === "constructor") continue;
      if (!Reflect.deleteProperty(at, name)) Reflect.defineProperty(at, name, { value: undefined });
      if (Object(self[name]) === self[name]) throw new Error("not clean");
    }
  }
  // A failure while it waits for something is one too.
  const later = self.setTimeout.bind(self);
  listen("unhandledrejection", ({ reason }) => later(() => { throw reason; }));
  const ark = Object.freeze({ send: (value) => post(text(value)), on: (fn) => listen("message", (event) => { fn(read(event.data)); post('{"heard":true}'); }) });
  Object.defineProperty(self, "ark", { value: ark });
}

/// Starts `code`. `onSaid(value)` for what it sends, `onEnded(why)` once: "stopped", "too much" or
/// "failed". Returns `{ send, stop }`.
export function runPlugin(code, { onSaid, onEnded }) {
  const script = new URL("./plugin-frame.js", import.meta.url).href;
  const frame = document.createElement("iframe");
  frame.setAttribute("sandbox", "allow-scripts");
  frame.hidden = true;
  frame.srcdoc = `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src ${script}; worker-src blob:"><script src="${script}"></script>`;
  let over = false, early = [];
  const pass = (value) => frame.contentWindow.postMessage({ to: JSON.stringify(value) }, "*");
  const finish = (why) => {
    if (over) return;
    over = true;
    removeEventListener("message", hear);
    frame.remove();
    onEnded(why);
  };
  const hear = ({ source, data }) => {
    if (over || source !== frame.contentWindow) return;
    if (data.ready) {
      if (!early) return;
      source.postMessage({ code: `(${clean})(${JSON.stringify(KEEP)});\n${code}` }, "*");
      early.forEach(pass);
      early = null;
    }
    else if (data.ended) finish(data.ended);
    else {
      let said;
      try { said = JSON.parse(data.said); } catch { return finish("failed"); }
      onSaid(said);
    }
  };
  addEventListener("message", hear);
  document.body.append(frame);
  return {
    // What is sent before the frame is there waits for it.
    send: (value) => { if (!over) early ? early.push(value) : pass(value); },
    // Taking the frame away ends its worker too, also when the frame itself does not answer.
    stop: () => finish("stopped"),
  };
}
