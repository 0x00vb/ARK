// Runs in the frame that holds a plugin's worker (ADR 0174). It says to the page only `ready`,
// `said` with what the code sent, and `ended` with why: the code cannot speak for it.

const MESSAGES = 200, SIZE = 256 * 1024;
let worker = null, sent = 0;
const say = (message) => parent.postMessage(message, "*");

setInterval(() => { sent = 0; }, 1000);

function end(why) {
  if (!worker) return;
  worker.onmessage = null;
  worker.onerror = null;
  worker.terminate();
  worker = null;
  say({ ended: why });
}

addEventListener("message", ({ source, data }) => {
  if (source !== parent) return;
  if (data.stop) return end("stopped");
  if (!data.code) return void worker?.postMessage(data.to);
  worker = new Worker(URL.createObjectURL(new Blob([data.code])));
  // Text only: nothing is read here but its length.
  worker.onmessage = ({ data: said }) => {
    if (++sent > MESSAGES || typeof said !== "string" || said.length > SIZE) return end("too much");
    say({ said });
  };
  worker.onerror = (event) => { event.preventDefault(); end("failed"); };
});
say({ ready: true });
