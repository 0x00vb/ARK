let asked = 0;
const waits = new Map();
const ask = (op, input) => new Promise((done) => { waits.set(++asked, done); ark.send({ ask: asked, op, input }); });
const key = () => `${Date.now()}-${Math.random().toString(36).slice(2)}`;

const NETWORKS = { instagram: "Instagram", x: "X", facebook: "Facebook", tiktok: "TikTok", linkedin: "LinkedIn" };
/// These take no post without a picture or a video.
const VISUAL = ["instagram", "tiktok"];
const STATES = { draft: ["Draft", "neutral"], ready: ["Ready", "waiting"], published: ["Published", "good"], needs: ["Needs you", "bad"] };

let posts = [], accounts = [], media = {};
/// The post on screen, the account looked at, what was typed and not saved, and why it was not.
let open = null, only = "all", edits = {}, why = "";

async function all(input) {
  const got = { rows: [], files: {} };
  for (;;) {
    const page = (await ask("rows", { ...input, after: got.rows.at(-1)?.id })).value;
    if (!page) return null;
    got.rows.push(...page.rows);
    Object.assign(got.files, page.files);
    if (!page.more) return got;
  }
}

async function read() {
  const who = await all({ role: "accounts", sort: { field: "name" } });
  const what = await all({ role: "posts", sort: { field: "day" } });
  if (who) accounts = who.rows;
  if (what) { posts = what.rows; media = what.files; }
  draw();
}

const short = (words) => (words.length > 80 ? `${words.slice(0, 79)}…` : words);
const accountOf = (id) => accounts.find((a) => a.id === id);
const accountName = (a) => (a ? short([a.values.name?.text, NETWORKS[a.values.network?.choice]].filter(Boolean).join(" · ")) : "");
const dayWords = (day) => (day ? new Date(`${day}T12:00`).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" }) : "");
const count = (post) => media[post.id]?.media ?? 0;
const linkOf = (post) => (/^https:\/\/\S+$/.test(post.values.link?.text ?? "") ? post.values.link.text : "");
/// Published is only what has its link.
const stateOf = (post) => {
  const state = post.values.state?.choice ?? "draft";
  return state === "published" && !linkOf(post) ? "needs" : state;
};
const noteOf = (post) => post.values.note?.text || (post.values.state?.choice === "published" && !linkOf(post) ? "Add its link in Posts" : "");

const saved = (post) => ({ caption: post.values.caption?.text ?? "", account: post.values.account?.link ?? "", day: post.values.day?.date ?? "", time: post.values.time?.text ?? "" });
const typed = (post) => ({ ...saved(post), ...edits[post.id] });
const dirty = (post) => Object.entries(typed(post)).some(([name, value]) => value !== saved(post)[name]);
const badTime = (time) => time !== "" && !/^([01]?\d|2[0-3]):[0-5]\d$/.test(time);

function home() {
  if (!accounts.length) return [{ is: "button", key: "account", text: "Add account", main: true, open: "accounts", new: true }];
  const shown = posts.filter((p) => only === "all" || p.values.account?.link === only);
  // The calendar has every post with a day; only the others are listed under it.
  const undated = shown.filter((p) => !p.values.day);
  return [
    { is: "button", key: "new", text: "New post", main: true, open: "posts", new: true },
    ...(accounts.length > 1 ? [{ is: "choice", key: "only", label: "Account", value: only,
      options: [{ id: "all", label: "All" }, ...accounts.slice(0, 49).map((a) => ({ id: a.id, label: accountName(a) }))] }] : []),
    { is: "calendar", key: "calendar", label: "Posts", press: true, move: true,
      items: shown.filter((p) => p.values.day).slice(-500).map((p) => ({ id: p.id, date: p.values.day.date, tone: STATES[stateOf(p)][1],
        title: short([p.values.time?.text, p.values.caption?.text].filter(Boolean).join(" ")) })) },
    ...(why ? [{ is: "text", key: "why", text: why, as: "quiet" }] : []),
    ...(undated.length ? [{ is: "text", key: "heading", text: "No day", as: "quiet" }, { is: "list", key: "undated", label: "No day", as: "tiles", press: true,
      columns: [{ key: "media", kind: "file" }, { key: "caption" }, { key: "account" }, { key: "state" }],
      rows: undated.slice(0, 200).map((p) => ({ id: p.id, values: {
        media: count(p) ? { file: { row: p.id, field: "media" } } : null,
        caption: { text: short(p.values.caption?.text ?? "") },
        account: { text: accountName(accountOf(p.values.account?.link)) },
        state: { text: STATES[stateOf(p)][0] } } })) }] : []),
  ];
}

function one(post) {
  const state = stateOf(post), now = typed(post), account = accountOf(now.account), changed = dirty(post);
  const lacks = VISUAL.includes(account?.values.network?.choice) && !count(post);
  const top = [
    { is: "button", key: "back", text: "Calendar", as: "back" },
    { is: "text", key: "state", text: STATES[state][0], as: "title" },
    ...(state === "needs" && noteOf(post) ? [{ is: "text", key: "note", text: noteOf(post) }] : []),
    ...(state === "published" ? [{ is: "text", key: "link", text: linkOf(post) }] : []),
    // What was approved does not change under a post that is ready or out.
    { is: "files", key: `files-${post.id}`, label: "Photos and videos", row: post.id, field: "media", edit: state === "draft" || state === "needs" },
  ];
  if (state === "published") {
    return [...top, { is: "text", key: "caption", text: now.caption },
      { is: "text", key: "account", text: [accountName(account), dayWords(now.day), now.time].filter(Boolean).join(" · "), as: "quiet" }];
  }
  const off = !now.caption.trim() || !account || !now.day || badTime(now.time) || lacks;
  return [...top,
    ...(lacks ? [{ is: "text", key: "lacks", text: "Add a photo or video", as: "quiet" }] : []),
    { is: "field", key: "caption", label: "Caption", value: { text: now.caption }, wrong: now.caption.trim() ? "" : "Write a caption" },
    { is: "choice", key: "account", label: "Account", value: now.account, options: accounts.slice(0, 50).map((a) => ({ id: a.id, label: accountName(a) })) },
    { is: "field", key: "day", label: "Day", kind: "date", value: now.day ? { date: now.day } : null, wrong: now.day ? "" : "Choose a day" },
    { is: "field", key: "time", label: "Time", value: { text: now.time }, wrong: badTime(now.time) ? "Write it as 18:30" : "" },
    ...(why ? [{ is: "text", key: "why", text: why, as: "quiet" }] : []),
    // One marked as published is not offered to be published again.
    ...((state === "ready" || post.values.state?.choice === "published") && !changed ? [{ is: "button", key: "draft", text: "Back to draft", as: "quiet" }]
      : [{ is: "button", key: "ready", text: "Ready", main: true, off }]),
    ...(changed ? [{ is: "button", key: "save", text: "Save draft", as: "quiet", off: !now.caption.trim() || badTime(now.time) }] : []),
  ];
}

function draw() {
  const post = posts.find((p) => p.id === open);
  ark.send({ screen: { body: post ? one(post) : home() } });
}

async function set(post, values) {
  const got = await ask("write", { key: key(), ops: [{ op: "set", row: post.id, rev: post.rev, values }] });
  why = got.refused ? "It was not saved. Try again" : "";
  if (!got.refused) delete edits[post.id];
  await read();
}

/// Every save says the state: what was changed is approved again, or is a draft.
function save(post, state) {
  const now = typed(post), text = (words) => (words ? { is: { text: words } } : null);
  return set(post, { caption: text(now.caption.trim()), account: now.account ? { is: { link: now.account } } : null,
    day: now.day ? { is: { date: now.day } } : null, time: text(now.time), state: { is: { choice: state } } });
}

ark.on(async (m) => {
  if (m.answer) { waits.get(m.answer)?.(m); return waits.delete(m.answer); }
  if (m.start || m.changed) return read();
  const { on, key: what, value, row } = m.event;
  if (what === "calendar" && on === "range") return draw();
  if (what === "calendar" && on === "move") {
    const post = posts.find((p) => p.id === row);
    if (stateOf(post) === "published") { why = "A published post stays on its day"; return draw(); }
    return set(post, { day: { is: value }, state: { is: { choice: "draft" } } });
  }
  if ((what === "calendar" || what === "undated") && on === "press") { open = row; why = ""; return draw(); }
  if (what === "only") { only = value?.choice ?? "all"; return draw(); }
  if (what === "back") { open = null; why = ""; return draw(); }
  const post = posts.find((p) => p.id === open);
  if (!post) return;
  const put = { caption: () => value?.text ?? "", time: () => value?.text?.trim() ?? "", day: () => value?.date ?? "", account: () => value?.choice ?? "" }[what];
  if (put) { (edits[post.id] ??= {})[what] = put(); return draw(); }
  if (what === "ready") return save(post, "ready");
  if (what === "save" || what === "draft") return save(post, "draft");
});
