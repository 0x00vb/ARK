// Runs in the frame that holds a plugin's worker (ADR 0174). It says to the page only `ready`,
// `said` with what the code sent, and `ended` with why: the code cannot speak for it.

/// What the code may send in a second. The page reads each on the thread that draws ARK.
const MESSAGES = 200, SIZE = 1024 * 1024;
let worker = null, sent = 0, size = 0;
const say = (message) => parent.postMessage(message, "*");

setInterval(() => { sent = 0; size = 0; }, 1000);

function end(why, said) {
  if (!worker) return;
  worker.onmessage = null;
  worker.onerror = null;
  worker.terminate();
  worker = null;
  say({ ended: why, said: String(said || "").slice(0, 500) });
}

addEventListener("message", ({ source, data }) => {
  if (source !== parent) return;
  if (data.stop) return end("stopped");
  if (!data.code) return void worker?.postMessage(data.to);
  if (worker) return;
  worker = new Worker(URL.createObjectURL(new Blob([data.code])));
  // Text only: nothing is read here but its length.
  worker.onmessage = ({ data: said }) => {
    if (typeof said !== "string" || ++sent > MESSAGES || (size += said.length) > SIZE) return end("too much");
    say({ said });
  };
  worker.onerror = (event) => { event.preventDefault(); end("failed", event.message); };
});
say({ ready: true });
