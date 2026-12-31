// The ARK that serves this page reads every recording (`api.dictate`), wherever the chat is held.
// A recording belongs to the draft it started in: leaving that draft stops the microphone, and
// its words still go there.
import { icon } from "./dom.js";
import { holder } from "./hold.js";

const OUT_RATE = 16000;
const MAX_SAMPLES = 8 * 60 * OUT_RATE;
const CHUNK = 256 * 1024;
const FLUSH_MS = 700;
const PREVIEW_MS = 500;
const MIN_PREVIEW = OUT_RATE / 2;
let lease = null;

function reason(error) {
  const name = error?.name || "";
  if (name === "NotAllowedError" || name === "SecurityError") return "Microphone access is off. Allow it in system settings.";
  if (name === "NotFoundError" || name === "DevicesNotFoundError") return "No microphone was found.";
  if (name === "NotReadableError" || name === "AbortError") return "The microphone stopped. Try again.";
  const message = error?.message || String(error || "");
  if (/not included|unavailable/i.test(message)) return message;
  if (/network|reach|fetch|answering|connection|linked/i.test(message)) return "Audio could not reach ARK. Try again.";
  if (/prepare|model|download|checksum/i.test(message)) return "Speech recognition could not be prepared. Try again.";
  return "That recording could not be transcribed. Try again.";
}

function b64(bytes) {
  let out = "";
  for (let i = 0; i < bytes.length; i += 0x8000) out += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(out);
}

export class DictationController {
  constructor({ api, button, status, insert, live, beginLive, endLive, origin }) {
    Object.assign(this, { api, button, status });
    this.options = { insert, live, beginLive, endLive, origin };
    this.holding = holder();
    this.recording = null; // The one of the draft on screen.
    this.checkToken = 0;
    this.onClick = () => void this.toggle();
    this.onPageHidden = () => this.cancel();
    this.onVisibility = () => { if (document.hidden) this.cancel(); };
    button.addEventListener("click", this.onClick);
    addEventListener("pagehide", this.onPageHidden);
    document.addEventListener("visibilitychange", this.onVisibility);
    this.paint("checking");
    void this.check();
  }

  async check() {
    const check = ++this.checkToken;
    // Construction precedes hello.
    await this.api.ready?.();
    if (this.disposed || check !== this.checkToken) return false;
    let unavailable = null;
    if (!globalThis.isSecureContext && !["localhost", "127.0.0.1", "::1", "[::1]"].includes(location.hostname)) {
      unavailable = "Dictation needs a secure HTTPS page.";
    } else if (!navigator.mediaDevices?.getUserMedia || !(globalThis.AudioContext || globalThis.webkitAudioContext)) {
      unavailable = "Dictation is not available in this browser.";
    } else {
      try {
        const state = await this.api.dictate("dictation_status");
        if (state.status === "unavailable") unavailable = "Dictation is not included in this app.";
      } catch (error) { unavailable = reason(error); }
    }
    if (this.disposed || check !== this.checkToken) return false;
    this.unavailable = unavailable;
    this.paint(unavailable ? "unavailable" : "ready");
    return !unavailable;
  }

  /// The button is the only sign of dictation: the microphone, or a square while it listens.
  /// Words appear only for what the person must know: the speech model downloading, a failure.
  paint(phase, line = "") {
    if (this.disposed) return;
    this.phase = phase;
    const active = ["requesting", "recording", "finishing"].includes(phase);
    this.holding(active);
    this.button.replaceChildren(icon(active ? "stop" : "mic"));
    this.button.setAttribute("aria-label", phase === "recording" ? "Stop dictation" : active ? "Cancel dictation" : phase === "unavailable" ? "Dictation unavailable" : "Start dictation");
    this.button.setAttribute("aria-pressed", String(phase === "recording"));
    this.button.disabled = phase === "checking";
    this.button.dataset.state = phase;
    this.status.textContent = line;
    this.status.hidden = !line;
    this.status.setAttribute("aria-live", "polite");
  }

  async toggle() {
    if (this.disposed || this.phase === "checking") return;
    if (this.phase === "recording") return this.stop();
    if (["requesting", "finishing"].includes(this.phase)) return this.cancel();
    if (this.unavailable) {
      this.paint("checking");
      const available = await this.check();
      if (this.disposed) return;
      if (!available) return this.paint("unavailable", this.unavailable);
    }
    if (!this.disposed) await this.start();
  }

  async start() {
    if (lease) return this.paint("error", "Another chat is listening.");
    const rec = { parts: [], samples: 0, sent: 0, index: 0, preview: true, flushing: Promise.resolve(), deliver: this.options.origin?.() };
    lease = this.recording = rec; // Reserve before the permission prompt, not after it resolves.
    this.paint("requesting");
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true }, video: false });
      if (rec.dead) return stream.getTracks().forEach((track) => track.stop());
      rec.stream = stream;
      const Audio = globalThis.AudioContext || globalThis.webkitAudioContext;
      rec.context = new Audio({ sampleRate: OUT_RATE });
      rec.source = rec.context.createMediaStreamSource(stream);
      rec.node = rec.context.createScriptProcessor(4096, 1, 1);
      rec.node.onaudioprocess = (event) => this.capture(rec, event.inputBuffer.getChannelData(0));
      rec.source.connect(rec.node);
      rec.node.connect(rec.context.destination);
      await rec.context.resume?.();
      if (rec.dead) return;
      rec.begin = this.api.dictate("dictation_begin").then(async (upload) => {
        if (rec.dead) {
          await this.api.dictate("dictation_cancel", { id: upload.id }).catch(() => {});
          return null;
        }
        rec.upload = upload.id;
        return upload;
      }).catch((error) => {
        this.fail(rec, error);
        return null; // Begin failure must release capture even without Stop.
      });
      rec.statusTimer = setInterval(() => void this.providerLine(rec), 700);
      rec.flushTimer = setInterval(() => {
        // A button no longer drawn (by `hidden` or by CSS) does not keep the microphone open.
        if (!this.button.getClientRects().length) this.leave();
        else void this.flush(rec);
      }, FLUSH_MS);
      this.options.beginLive?.();
      this.paint("recording");
      void this.preview_loop(rec);
    } catch (error) { this.fail(rec, error); }
  }

  async providerLine(rec) {
    try {
      const state = await this.api.dictate("dictation_status");
      if (rec.dead) return;
      const downloading = state.status === "downloading";
      if (downloading === !!rec.downloading) return;
      rec.downloading = downloading;
      if (rec === this.recording && ["recording", "finishing"].includes(this.phase)) this.paint(this.phase, downloading ? "Downloading speech model" : "");
    } catch {}
  }

  /// Send what was heard since the last call. Calls queue, so chunks arrive in order.
  flush(rec) {
    const run = rec.flushing.then(async () => {
      if (rec.dead || !rec.parts.length) return;
      const upload = await rec.begin;
      if (!upload || rec.dead) return;
      const parts = rec.parts;
      rec.parts = [];
      const pcm = new Int16Array(parts.reduce((all, part) => all + part.length, 0));
      let offset = 0;
      for (const part of parts) { pcm.set(part, offset); offset += part.length; }
      const bytes = new Uint8Array(pcm.buffer);
      for (let at = 0; at < bytes.length; at += CHUNK) {
        if (rec.dead) return;
        await this.api.dictate("dictation_chunk", { id: upload.id, index: rec.index++, data: b64(bytes.subarray(at, at + CHUNK)) });
      }
      rec.sent += pcm.length;
    });
    rec.flushing = run.catch((error) => this.fail(rec, error));
    return rec.flushing;
  }

  /// While recording, ask for the words so far and show them where the transcript will land.
  async preview_loop(rec) {
    let failures = 0;
    const listening = () => !rec.dead && rec === this.recording && this.phase === "recording";
    while (listening()) {
      await new Promise((resolve) => setTimeout(resolve, PREVIEW_MS));
      const upload = await rec.begin;
      if (!upload || !listening() || !rec.preview || rec.sent < MIN_PREVIEW) continue;
      try {
        const result = await this.api.dictate("dictation_preview", { id: upload.id });
        failures = 0;
        if (listening() && typeof result?.text === "string") this.options.live?.(result.text);
      } catch {
        // The words come at Stop, and the draft is editable again.
        if (listening() && ++failures >= 3) {
          rec.preview = false;
          this.options.endLive?.();
        }
      }
    }
  }

  capture(rec, input) {
    if (rec !== this.recording || this.phase !== "recording" || !rec.context) return;
    const ratio = rec.context.sampleRate / OUT_RATE;
    const count = Math.min(Math.floor(input.length / ratio), MAX_SAMPLES - rec.samples);
    const part = new Int16Array(count);
    for (let i = 0; i < count; i++) {
      const from = Math.floor(i * ratio);
      const to = Math.min(input.length, Math.max(from + 1, Math.floor((i + 1) * ratio)));
      let sum = 0;
      for (let at = from; at < to; at++) sum += input[at];
      const value = Math.max(-1, Math.min(1, sum / Math.max(1, to - from)));
      part[i] = value < 0 ? value * 32768 : value * 32767;
    }
    rec.parts.push(part);
    rec.samples += part.length;
    if (rec.samples >= MAX_SAMPLES) void this.stop();
  }

  releaseCapture(rec) {
    clearInterval(rec.flushTimer);
    clearInterval(rec.statusTimer);
    rec.node?.disconnect();
    rec.source?.disconnect();
    rec.stream?.getTracks().forEach((track) => track.stop());
    void rec.context?.close().catch(() => {});
    rec.node = rec.source = rec.stream = rec.context = null;
  }

  /// The recording is over, whatever became of it: an upload still there is removed.
  drop(rec) {
    rec.dead = true;
    this.releaseCapture(rec);
    // Begin still in flight removes its late upload itself.
    if (rec.upload) void this.api.dictate("dictation_cancel", { id: rec.upload }).catch(() => {});
    rec.upload = null;
    rec.parts = [];
    rec.holding?.(false);
    if (lease === rec) lease = null;
  }

  async stop() {
    const rec = this.recording;
    if (this.phase !== "recording" || !rec) return;
    this.releaseCapture(rec);
    this.paint("finishing", rec.downloading ? "Downloading speech model" : "");
    rec.statusTimer = setInterval(() => void this.providerLine(rec), 700);
    try {
      await this.flush(rec);
      if (rec.dead) return;
      const upload = await rec.begin;
      if (!upload || rec.dead) return;
      if (rec.sent < 3200 / 2) throw new Error("No speech was detected");
      const result = await this.api.dictate("dictation_finish", { id: upload.id });
      if (rec.dead) return;
      rec.upload = null; // Finishing removed it.
      if (!result.text?.trim()) throw new Error("No speech was detected");
      this.drop(rec);
      if (rec !== this.recording) return rec.deliver(result.text.trim(), [], true);
      this.recording = null;
      this.options.insert(result.text);
      this.paint("ready");
    } catch (error) { this.fail(rec, error); }
  }

  /// A recording that was left behind says so too, unless another one is under way.
  fail(rec, error) {
    if (rec.dead) return;
    this.drop(rec);
    if (rec === this.recording) {
      this.recording = null;
      this.options.endLive?.();
    } else if (this.recording) return;
    this.paint("error", reason(error));
  }

  cancel() {
    const rec = this.recording;
    this.recording = null;
    if (rec) this.drop(rec);
    this.options.endLive?.();
    if (this.phase !== "checking") this.paint("ready");
  }

  /// The draft on screen is about to be saved or changed: take the heard words out of it, stop
  /// the microphone and let the transcript find that draft by itself.
  leave() {
    const rec = this.recording;
    if (!rec) return;
    // Nothing heard yet, or no way back to the draft: there is nothing to keep.
    if (this.phase === "requesting" || !rec.samples || !rec.deliver) return this.cancel();
    if (this.phase === "recording") void this.stop();
    this.options.endLive?.();
    rec.holding = holder();
    rec.holding(true); // Still in course: no restart until its words are delivered.
    this.recording = null;
    this.paint("ready");
  }

  beforeSubmit() {
    if (this.phase === "recording") { void this.stop(); return true; }
    return ["requesting", "finishing"].includes(this.phase);
  }

  dispose() {
    this.leave();
    this.disposed = true;
    ++this.checkToken;
    this.button.removeEventListener("click", this.onClick);
    removeEventListener("pagehide", this.onPageHidden);
    document.removeEventListener("visibilitychange", this.onVisibility);
    this.button.remove();
    this.status.remove();
  }
}
