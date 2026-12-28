// A turn that failed shows what happened in plain words, and the one thing to do about it. The
// runtime's own text ("provider: anthropic returned 401: {...}") names pieces a person never
// sees, so a failure in a raw shape is always replaced; words already written for the person
// ("Your balance is used up. Add credit to continue.") pass through.

// `http: ...` is how the runtime words a model request that never got an answer.
const UNREACHABLE = /\bhttp: .*(error sending request|connection refused|tcp connect error|dns error|failed to connect)/i;
const LOCAL = /\b(localhost|127\.0\.0\.1|\[::1\])\b/i;

// A status number counts only where the text says it is one: `returned 401`, `status 429`, `HTTP 500`, `(401)`.
const status = (codes) => new RegExp(`(?:\\b(?:returned|status|http)[ :]*|\\()(?:${codes})\\b`, "i");

const LIMIT = new RegExp(`${status("429").source}|usage limit|limit reached|hit your (usage )?limit|rate[ _-]?limit|too many requests`, "i");
const SIGN_IN = new RegExp(`${status("401|403").source}|(sign|log)(ged)?[ -]?in\\b|\\blogin\\b|unauthori[sz]ed|authenticat|missing credential|invalid[ _-]?(x-)?api[ _-]?key`, "i");
const TROUBLE = new RegExp(`${status("5\\d\\d").source}|overloaded|bad gateway|service unavailable|internal server error`, "i");
const MALFORMED = /malformed reply|^serde:|expected value at line|EOF while parsing/i;
// The runtime's error prefixes ("provider: ...", "anthropic returned 500: ...") and any JSON body.
const RAW = /^(provider|serde|io|store|adapter|http|claude code)\b.*?:|^missing credential\b|^[\w .-]+ (returned \d{3}|is overloaded|sent a malformed reply|refused the request)\b|[{}]/i;
// The runtime words these for the person already (ark-model `NoModel`, `Retired`); the next step is a model.
const PICK_MODEL = /^Choose a model\.?$|\bwas retired by .*\bPick another model\.?$|\bmodel\b.*\b(does not exist|not found|is not available)\b/i;
// The run was ended by one of its limits (`BudgetExceeded`).
const OVER = /^budget exceeded: (.+)/i;
// `ProviderError::Api` words a refusal "<provider> error: <detail>"; the detail may be plain words.
const API_PREFIX = /^[\w .-]+ error: /i;

/// `{ text, action }` for a failure to show, else null (words already for the person, shown as
/// they are). The runtime prefixes its text with `provider: `: that is dropped first, and what
/// remains passes through when it is already plain words. `action` is "model": the person's next
/// step is to pick another model. `calm`: the run stopped early, which is not a failure.
export function plainFailure(raw) {
  const given = String(raw || "").trim();
  const wrapped = /^provider: /i.test(given);
  const text = wrapped ? given.replace(/^provider: /i, "").replace(API_PREFIX, "") : given;
  const over = OVER.exec(text)?.[1];
  if (over) return { text: /^silence\b/i.test(over) ? "Nothing new was happening, so it stopped here." : "It stopped here before it was done.", calm: true };
  if (/^Daily token limit reached/i.test(text)) return { text: "It has done its work for today. It goes on tomorrow.", calm: true };
  if (/\bsay which provider\b/i.test(text)) return { text: "Choose a model.", action: "model" };
  if (PICK_MODEL.test(text)) return { text, action: "model" };
  if (UNREACHABLE.test(text)) {
    return LOCAL.test(text)
      ? { text: "That model is not available here. Pick another.", action: "model" }
      : { text: "Could not reach the model. Try again, or pick another.", action: "model" };
  }
  if (!RAW.test(text)) return text === given ? null : { text };
  if (LIMIT.test(text)) return { text: "This AI is busy or at its limit. Try again soon or pick another model.", action: "model" };
  if (SIGN_IN.test(text)) return { text: "This AI needs you to sign in again." };
  if (TROUBLE.test(text)) return { text: "This AI is having trouble right now. Try again in a moment.", action: "model" };
  if (MALFORMED.test(text)) return { text: "This AI sent a reply ARK could not read. Try again." };
  return { text: "Something went wrong with this AI. Try again." };
}

// A computer words a failure of its own as "<computer>: <what the runtime there said>". The runtime's
// raw words are replaced and the computer's name stays; words already plain pass through.
const OF_COMPUTER = /^(?!(?:provider|serde|io|store|adapter|http|claude code)\b)([^:{}\n]{1,40}): ([\s\S]+)$/i;

/// `{ text }` for a failure that a computer reported in raw words, else null (shown as it came, or
/// not a computer's: use `plainFailure`).
export function plainComputerFailure(raw) {
  const given = String(raw || "").trim();
  const [, name, said] = OF_COMPUTER.exec(given) || [];
  if (!name || !plainFailure(said)) return null;
  if (LIMIT.test(said)) return { text: `${name} is busy or at its limit. Try again soon.` };
  if (SIGN_IN.test(said)) return { text: `${name} needs you to sign in again.` };
  if (TROUBLE.test(said)) return { text: `${name} is having trouble right now. Try again in a moment.` };
  if (MALFORMED.test(said)) return { text: `${name} sent a reply ARK could not read. Try again.` };
  return { text: `Something went wrong on ${name}. Try again.` };
}
