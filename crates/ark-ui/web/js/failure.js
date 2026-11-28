// A turn that failed shows what happened in plain words, and the one thing to do about it. The
// runtime's own text ("provider: http: error sending request for url (...)") names pieces a
// person never sees; it is replaced only for the failures that have a plain reading.

// `http: ...` is how the runtime words a model request that never got an answer.
const UNREACHABLE = /\bhttp: .*(error sending request|connection refused|tcp connect error|dns error|failed to connect)/i;
const LOCAL = /\b(localhost|127\.0\.0\.1|\[::1\])\b/i;

/// `{ text, action }` for a failure with a plain reading, else null. `action` is "model": the
/// person's next step is to pick another model.
export function plainFailure(raw) {
  const text = String(raw || "");
  if (!UNREACHABLE.test(text)) return null;
  return LOCAL.test(text)
    ? { text: "That model is not available here. Pick another.", action: "model" }
    : { text: "Could not reach the model. Try again, or pick another.", action: "model" };
}
