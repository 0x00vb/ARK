let asked = 0;
const waits = new Map();
/// Answers { value } or { refused: { code } }.
const ask = (op, input) => new Promise((done) => { waits.set(++asked, done); ark.send({ ask: asked, op, input }); });
const two = (n) => String(n).padStart(2, "0");
const today = () => { const d = new Date(); return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`; };
/// One key for each thing the person does: the same key sent twice writes once.
const key = () => `${Date.now()}-${Math.random().toString(36).slice(2)}`;

const fresh = () => ({ find: null, who: null, thing: null, sent: null });
let things = [], loans = { rows: [], names: {} }, form = fresh(), wrong = "", unread = false;

/// Every page of a list: an answer has at most 200.
async function all(input) {
  const got = { rows: [], names: {} };
  for (;;) {
    const page = (await ask("rows", { ...input, after: got.rows.at(-1)?.id })).value;
    if (!page) return null;
    got.rows.push(...page.rows);
    Object.assign(got.names, page.names);
    if (!page.more) return got;
  }
}

async function read() {
  const found = await all({ role: "things", sort: { field: "name" } });
  const lent = await all({ role: "loans", sort: { field: "since", down: true } });
  unread = !found || !lent;
  if (!unread) [things, loans] = [found.rows, lent];
  draw();
}

function draw() {
  // A list that could not be read is not an empty one.
  if (unread) return ark.send({ screen: { body: [
    { is: "text", key: "unread", text: "Your lists could not be read" },
    { is: "button", key: "again", text: "Try again", main: true }] } });
  const out = loans.rows.filter((r) => !r.values.back);
  const taken = out.map((r) => r.values.thing?.link);
  const nameOf = (t) => t.values.name?.text || "";
  // What a field gives is a typed value: { text: "dri" }.
  const words = (form.find?.text ?? "").trim().toLowerCase();
  const free = things.filter((t) => !taken.includes(t.id) && nameOf(t).toLowerCase().includes(words));
  const chosen = things.find((t) => t.id === form.thing && !taken.includes(t.id));
  ark.send({ screen: { body: [
    { is: "field", key: "find", label: "Search", value: form.find, focus: true },
    { is: "list", key: "things", label: "Things", press: true, empty: words ? "Nothing found" : "Nothing to lend",
      columns: [{ key: "name", label: "Thing" }], rows: free.map((t) => ({ id: t.id, values: { name: t.values.name } })) },
    ...(things.length ? [] : [{ is: "button", key: "add", text: "Add things", open: "things" }]),
    ...(wrong ? [{ is: "text", key: "why", text: wrong, as: "quiet" }] : []),
    ...(chosen ? [{ is: "text", key: "chosen", text: nameOf(chosen), as: "title" }] : []),
    { is: "field", key: "who", label: "Who", value: form.who },
    { is: "button", key: "lend", text: form.sent ? "Try again" : "Lend", main: true, off: !form.sent && (!form.who?.text?.trim() || !chosen) },
    { is: "list", key: "out", label: "Lent", remove: true, empty: "Nothing is lent",
      columns: [{ key: "thing", label: "Thing" }, { key: "who", label: "Who" }, { key: "since", label: "Since", kind: "date" }],
      rows: out.map((r) => ({ id: r.id, values: { thing: { text: loans.names[r.values.thing?.link] || "" }, who: r.values.who, since: r.values.since } })) }] } });
}

const lending = () => [{ op: "add", role: "loans", values: { who: { is: form.who }, thing: { is: { link: form.thing } }, since: { is: { date: today() } } } }];

/// What is sent stays as it is until it is answered: pressed twice, or after a lost answer, it is kept once.
async function lend() {
  const mine = form;
  mine.sent ||= { key: key(), ops: lending() };
  const { refused } = await ask("write", mine.sent);
  if (mine !== form) return;
  if (!refused) { form = fresh(); wrong = ""; return; }
  wrong = refused.code === "away" ? "Not known if it was saved" : "It was not saved";
  if (refused.code !== "away") mine.sent = null;
}

ark.on(async (m) => {
  if (m.answer) { waits.get(m.answer)?.(m); return waits.delete(m.answer); }
  if (m.start || m.changed) return read();
  const { on, key: what, value, row } = m.event;
  if (what === "again") return read();
  if (what === "lend") await lend();
  else if (form.sent) return draw();
  else if (what === "find") { form.find = value; return draw(); }
  else if (what === "things" && on === "press") { form.thing = row; return draw(); }
  else if (what === "who") { form.who = value; return draw(); }
  else if (what === "out" && on === "remove") {
    const loan = loans.rows.find((r) => r.id === row);
    const got = loan && await ask("write", { key: `back-${row}-${loan.rev}`, ops: [{ op: "set", row, rev: loan.rev, values: { back: { is: { date: today() } } } }] });
    wrong = got?.refused ? "It was not saved" : "";
  }
  read();
});
