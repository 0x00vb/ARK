// Now: what needs the person, what is being done, what is next today, and what was done: what was
// asked, what the agent answered and the files it left (ADR 0183). It is the first place to look and
// the only list of what waits: the questions of this computer and of the ones it reaches are
// answered here. A row opens its work beside Now, in the panel Tasks uses: its ticket, else what
// the run says (ADR 0183). Reading a row does not take it away; only Clear does.

import { h, icon, clip, duration, agentFace, waitingWords } from "./dom.js";
import { waitOf } from "./sidebar.js";
import { approvalCard } from "./conversation.js";
import { emptyState } from "./empty.js";
import { dayFrom, dueWords, readDue } from "./due.js";
import { plainFailure } from "./failure.js";
import { KIND_ICON, kindOf, shownName } from "./file.js";
import { markdown } from "./md.js";
import { deliverable } from "./turn-changes.js";
import { viewOf } from "./state.js";
import { runPanel, ticketPanel } from "./ticket-panel.js";
import { liveChat } from "./destination.js";
import { key, whereOf } from "./waiting.js";

/// Rows a day shows before "more", and files a closed row names.
const ROWS = 6, FILES = 3;

/// An answer as one run of words, for a row that is closed: its sentences, without titles and tables.
function gist(text) {
  text = text.split("\n").filter((line) => !/^\s*(#{1,6}\s|\|)/.test(line)).join("\n").trim() || text;
  const box = document.createElement("template");
  box.innerHTML = markdown(text).replace(/<\/(?:p|li|h\d|t[dh]|pre)>|<br>/g, "$& ");
  return box.content.textContent.replace(/\s+/g, " ").trim();
}

/// Finished items by day, newest first, and in a day by chat: `[{ day, rows: [[item, ...]] }]`.
/// The first item of a row is the latest.
export function byDay(items) {
  const days = new Map();
  for (const item of items) {
    const day = dayFrom(0, new Date(item.at_ms));
    if (!days.has(day)) days.set(day, new Map());
    const chat = item.done?.chat ? `${item.runtime || ""}/${item.done.chat}` : key(item);
    const rows = days.get(day);
    if (rows.has(chat)) rows.get(chat).push(item); else rows.set(chat, [item]);
  }
  return [...days].map(([day, rows]) => ({ day, rows: [...rows.values()] }));
}

/// The agent of an item: on another computer, its row here.
const agentOf = (agents, n) => agents.find((a) => a.name === n.agent && (n.runtime ? a.place === n.runtime : !a.place && (!n.project || a.project === n.project)));
export const nameIn = (agents, n) => agentOf(agents, n)?.title || n.who || n.agent || whereOf(n);

export function openItemChat(ark, waiting, agents, n) {
  const a = agentOf(agents, n), chat = n.chat || n.done?.chat;
  if (n.runtime) return void (a?.session ? ark.openAgentChat(a.name, { project: a.project, session: a.session }) : waiting.go(n));
  if (chat) void ark.openSession(chat);
  else if (a) void ark.openAgentChat(a.name, { project: a.project });
}

export function registerNow(ark, deps) {
  ark.view({ id: "now", title: "Now", icon: "bell", nav: "Now", when: () => deps.hasAgents(), render: (el) => now(el, ark, deps) });
}

function now(el, ark, { store, side, waiting, approvals, decide, loadAgents }) {
  el.classList.add("now");
  const col = h("div.now-col");
  el.append(col);
  let alive = true, painted = "", agents = store.agents;
  const groups = new Map();
  // Rows showing their earlier ones, and days showing every row.
  const unfolded = new Set();
  const ticketOf = (project, place, task) => store.items(true).find((w) => w.project === project && (w.place || "") === (place || "") && w.tasks?.includes(task));
  const panel = ticketPanel(el, {
    side, store, ark, loadAgents, redraw: () => { if (alive) draw(); },
    find: (id) => store.items(true).find((w) => w.id === id),
    back: (was) => col.querySelector(`[data-id="${CSS.escape(was?.at || "")}"] .now-open, button[data-id="${CSS.escape(was?.at || "")}"]`)?.focus(),
  });
  const show = (target) => panel.show(target, { focus: "panel" });
  const showTicket = (w) => show({ at: w.id, task: w });

  const face = (project, name, size = 36) => {
    const a = agents.find((x) => x.name === name && (!project || x.project === project));
    return h("span.now-face", name ? agentFace(name, size, a?.look || "") : icon("check"));
  };
  // Under the work: what its agent waits for, then who it is, unless the title says it.
  const saidOf = ({ agent, title }) => {
    const who = agent.title || agent.name, wait = waitOf(agent);
    return [wait && waitingWords(wait), title === who ? "" : wait ? ` · ${who}` : who].filter(Boolean);
  };
  const nameOf = (project, name) => agents.find((x) => x.name === name && (!project || x.project === project))?.title || name || "";

  /// This computer's questions with everything they ask about, then the other computers'.
  const questions = () => [
    ...approvals().map((msg) => ({ id: `here:${msg.id}`, project: msg.project?.id, agent: msg.request?.agent, msg, answer: (decision) => decide(msg.id, decision) })),
    ...waiting.questions.map((q) => ({
      id: `${q.runtime}:${q.id}`, agent: q.agent, where: q.runtime, away: waiting.away.has(q.runtime),
      msg: { id: q.id, title: null, line: q.title, choices: q.choices, request: { agent: q.agent || q.runtime } },
      answer: (decision) => ark.call("attention_answer", { runtime: q.runtime, id: q.id, decision }),
    })),
  ];

  // A question's agent, matched as its finished work is.
  const askedBy = (q) => agentOf(agents, { agent: q.agent, project: q.project, runtime: q.where });
  // What its card shows of them: drawn again when that changes, as when the agents arrive after it.
  const drawnAs = (q) => { const a = askedBy(q); return `${!!q.away} ${!!a?.session} ${a?.title || ""}`; };

  function questionRow(q) {
    const card = approvalCard(q.msg, async (_id, decision) => {
      try { await q.answer(decision); } catch (error) {
        card.classList.remove("decided");
        for (const b of card.querySelectorAll("button")) b.disabled = false;
        const gone = /already answered|no longer (pending|waiting)/i.test(String(error?.message ?? error));
        ark.toast(gone ? "Already answered" : "Not answered. Try again.");
      }
    });
    const a = askedBy(q);
    const who = [(q.where && a?.title) || nameOf(q.project, q.agent) || "ARK", q.where].filter(Boolean).join(" · ");
    card.querySelector(".approval-title").textContent = who;
    if (q.away) for (const b of card.querySelectorAll("button")) b.disabled = true;
    if (a && (!q.where || (a.session && !q.away))) card.querySelector(".approval-actions").append(h("button.btn.ghost", { type: "button", onclick: () => (q.where ? openItemChat(ark, waiting, agents, { agent: q.agent, runtime: q.where }) : void ark.openAgentChat(a.name, { project: a.project, conversation: liveChat(a, true) })) }, "Open chat"));
    return h("div.now-ask", { "data-id": q.id, "data-away": q.away ? "true" : null, "data-drawn": drawnAs(q) }, face((q.where && a?.project) || q.project, q.agent), card);
  }

  const line = ({ id, mark, title, sub, end, open, task }) => h("button.now-row", { type: "button", "data-id": id, "data-task": task ? "" : null, onclick: open }, mark, h("span.now-text", h("span.now-title", title), sub?.length ? h("span.now-sub", sub) : null), end);

  /// What it said. A runtime from before ADR 0183 sends one line, which may only repeat the title.
  const said = (n) => n.done ? n.done.said : /^(Done|Did not finish): /.test(n.line) ? "" : n.line;
  const at = (n) => {
    const a = agentOf(agents, n);
    if (n.runtime) return a?.online === false ? null : a?.location;
    return n.done?.chat ? { ...ark.summary().location, project: n.project, session: n.done.chat } : null;
  };

  const openChat = (n) => openItemChat(ark, waiting, agents, n);

  function flip(id) {
    if (!unfolded.delete(id)) unfolded.add(id);
    draw();
  }

  /// What a finished item answered, in the panel: what is known of it, then all of it.
  function answer(n) {
    const words = h("div.now-full.prose"), away = waiting.away.has(n.runtime);
    const put = (text) => { words.innerHTML = markdown(n.kind === "failed" ? plainFailure(text)?.text || text : text); };
    put(said(n));
    // One that does not read keeps what the row said.
    if (!away) waiting.read(n).then((text) => put(text || said(n)), () => void waiting.refresh());
    return h("div.work-answer", words, filesOf(n, true), n.done?.ran_ms >= 1000 ? h("span.now-took", `Took ${duration(n.done.ran_ms)}`) : null);
  }

  function showDone(n) {
    const at = key(n), chat = () => openChat(n);
    const ticket = n.task && store.items(true).find((w) => (w.place || "") === (n.runtime || "") && (!!n.runtime || w.project === n.project) && w.tasks?.includes(n.task));
    if (ticket) return show({ at, task: ticket, chat, below: () => answer(n) });
    const a = agentOf(agents, n);
    show({ at, build: () => runPanel({ ark, chat, below: answer(n), leave: () => panel.close(), read: () => ({
      title: n.title, look: a?.look || "", away: waiting.away.has(n.runtime), working: null, state: n.kind === "failed" ? "stopped" : "done",
      agent: n.agent ? { name: n.agent, title: nameIn(agents, n) } : null,
    }) }) });
  }

  const chatOf = (a, chat) => () => void ark.openAgentChat(a.name, { project: a.project, conversation: chat && !chat.default ? chat.id : undefined, ...(a.place ? { session: a.session } : {}) });

  /// A working row: its ticket, else the run itself.
  function working({ id, agent: a, ticket, chat, title }) {
    if (ticket) return { at: id, task: ticket, chat: chat && chatOf(a, chat) };
    let said = title;
    return { at: id, run: true, build: () => runPanel({ ark, chat: chatOf(a, chat), leave: () => panel.close(), read: () => {
      const now = panel.agent(a.project, a.name, a.place) || a, busy = now.running?.length || viewOf(now).working;
      said = now.live?.find((c) => c.id === chat?.id)?.title || said;
      return { title: said, look: now.look, away: now.online === false, working: busy ? now : null, state: null, agent: { name: now.name, title: now.title || now.name } };
    } }) };
  }

  /// An agent's works as rows: one for each ticket its running tasks are on, else one for the run.
  /// A chat at work that no ticket accounts for has its own row beside them.
  function worksOf(a) {
    const running = a.running || [];
    const tickets = [...new Set(running.map((task) => ticketOf(a.project, a.place, task)).filter(Boolean))];
    const chats = (a.live || []).filter((c) => !c.asking);
    const row = (ticket, chat) => ({ id: `${a.project}/${a.name}${ticket ? `/${ticket.id}` : ""}`, agent: a, ticket, chat,
      title: ticket?.title || chat?.title || a.preview || a.title || a.name });
    const rows = tickets.map((w) => row(w, chats.find((c) => c.title === w.title) || (tickets.length === 1 && chats.length === 1 ? chats[0] : null)));
    const other = chats.find((c) => !tickets.some((w) => w.title === c.title));
    const loose = running.some((task) => !ticketOf(a.project, a.place, task));
    if (!rows.length || loose && chats.length > tickets.length) rows.push(row(null, rows.length ? other : chats[0]));
    return rows;
  }

  async function clearAll(items) {
    // From the keyboard, Clear goes on to the next row's, or the last one's.
    const rows = [...col.querySelectorAll(".now-clear")], from = rows.indexOf(document.activeElement);
    const next = rows.slice(from + 1).concat(rows.slice(0, Math.max(from, 0)).reverse()).map((b) => b.closest(".now-item")).find((r) => !items.some((n) => key(n) === r.dataset.id));
    if (from >= 0) next?.querySelector(":scope > .now-clear").focus({ preventScroll: true });
    await Promise.all(items.map((n) => waiting.clear(n)));
    // An older runtime cannot put it back.
    if (items.every((n) => n.done)) ark.toast("Cleared", { action: { label: "Undo", run: () => void waiting.restore(items) } });
  }

  async function again(n, button) {
    button.disabled = true;
    try {
      await ark.at(at(n)).call("retry_task", { task: n.task });
      await waiting.refresh();
    } catch (error) {
      button.disabled = false;
      ark.toast(error.message);
    }
  }

  /// The files of an item: what it made to open first, then the rest as a number until it is open.
  function filesOf(n, all, end) {
    const files = n.done?.files || [], made = files.filter((path) => deliverable(path, true));
    const total = files.length + (n.done?.more_files || 0);
    if (!total) return end && h("div.now-files", end);
    const shown = all ? [...made, ...files.filter((path) => !made.includes(path))] : made.slice(0, FILES);
    const left = total - shown.length, names = shown.map(shownName);
    const count = `${left} ${shown.length ? "more " : ""}${left === 1 ? "file" : "files"}`;
    return h("div.now-files",
      shown.map((path, i) => h("button.now-file", { type: "button", title: path, "aria-label": `Open ${path.split("/").pop()}`, onclick: () => {
        const where = at(n);
        if (where) ark.at(where).openFile(path); else openChat(n);
      } }, icon(KIND_ICON[kindOf(path)]),
        // Two files of one name are told apart by their ending.
        h("span", names.indexOf(names[i]) === names.lastIndexOf(names[i]) ? names[i] : path.split("/").pop()))),
      left ? all ? h("span.now-more-files", count) : h("button.now-link.now-more-files", { type: "button", onclick: () => showDone(n) }, count) : null, end);
  }

  /// One finished item. `more`: earlier ones of its chat that day.
  function doneRow(n, more = []) {
    const k = key(n), failed = n.kind === "failed";
    const words = failed ? plainFailure(said(n))?.text || said(n) : gist(said(n));
    const when = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" }).format(new Date(n.at_ms));
    const away = waiting.away.has(n.runtime), unread = !n.done?.seen, items = [n, ...more];
    const earlier = more.length ? h("button.now-link", { type: "button", "aria-expanded": String(unfolded.has(k)), onclick: () => { flip(k); } }, unfolded.has(k) ? "Hide earlier" : `${more.length} earlier`) : null;
    const retry = failed && n.task && at(n) && !away ? h("button.btn.small.primary", { type: "button", onclick: (e) => void again(n, e.currentTarget) }, "Try again") : null;
    return h("article.now-item", { "data-id": k, "data-kind": n.kind, "data-unread": unread ? "true" : null, "data-away": away ? "true" : null },
      n.agent ? face(agentOf(agents, n)?.project, n.agent) : h("span.now-face", icon(failed ? "alert" : "check")),
      h("div.now-body",
        h("button.now-open", { type: "button", onclick: () => showDone(n) },
          h("span.now-head", h("span.now-title", clip(n.title, 160)), h("span.now-meta", nameIn(agents, n), h("time", { datetime: new Date(n.at_ms).toISOString() }, when), unread ? h("span.now-dot", { role: "img", "aria-label": "New" }) : null)),
          words ? h("span.now-said", words) : null),
        filesOf(n, false, retry ? null : earlier),
        retry ? h("div.now-acts", retry, earlier) : null,
        unfolded.has(k) ? h("div.now-earlier", more.map((m) => doneRow(m))) : null),
      away ? null : h("button.icon-btn.small.now-clear", { type: "button", title: "Clear", "aria-label": `Clear: ${n.title}`, onclick: () => void clearAll(items) }, icon("x")));
  }

  function read() {
    const inScope = store.deps.scopeFilter();
    const today = dayFrom(0), items = store.items();
    // What needs the person and what they have not seen show whatever project is picked, as they
    // are counted; the rest follows it.
    const asked = questions().filter((q) => !q.agent || q.where || agents.some((a) => a.name === q.agent));
    const followed = (n) => { const a = agentOf(agents, n); return !a || inScope(a); };
    const atWork = agents.filter((a) => inScope(a) && !a.program && (a.running?.length || viewOf(a).working) && !asked.some((q) => q.agent === a.name));
    return {
      asked,
      waits: store.items(true).filter((w) => w.status === "ask" && !w.question),
      working: atWork.flatMap(worksOf),
      today: items.filter((w) => w.state === "todo" && w.status !== "ask" && readDue(w.due) && readDue(w.due).day <= today).sort((a, b) => readDue(a.due).ms - readDue(b.due).ms),
      failed: waiting.done.filter((n) => n.kind === "failed"),
      days: byDay(waiting.done.filter((n) => n.kind !== "failed" && (!n.done?.seen || followed(n)))),
    };
  }

  function section(key, label, rows) {
    let part = groups.get(key);
    if (!rows.length) { part?.remove(); groups.delete(key); return; }
    if (!part) { part = h("section.now-group", { "aria-label": label }, h("h2.plan-group", label), h("div.now-rows")); groups.set(key, part); }
    part.lastChild.replaceChildren(...rows);
    col.append(part);
  }

  /// The row the panel is about, marked. Work that got its ticket after it was opened shows it.
  function mark(rows) {
    const shown = panel.shown;
    if (shown?.run && !rows.some((r) => r.id === shown.at)) {
      const now = rows.find((r) => r.ticket && `${r.agent.project}/${r.agent.name}` === shown.at);
      if (now) return panel.swap(working(now));
    }
    for (const row of col.querySelectorAll(".now-row, .now-item")) {
      if (shown && row.dataset.id === shown.at) row.setAttribute("aria-current", "true");
      else row.removeAttribute("aria-current");
    }
  }

  function draw() {
    const v = read();
    panel.draw();
    const signature = JSON.stringify([v.asked.map((q) => [q.id, drawnAs(q)]), v.waits.map((w) => [w.id, w.title, w.blocked]), v.working.map((w) => [w.id, w.title, w.agent.title, waitOf(w.agent)]), v.today.map((w) => [w.id, w.title, w.due]), waiting.done.map((n) => [key(n), n.done, agentOf(agents, n)?.title]), v.days.flatMap((d) => d.rows.flat().map(key)), [...unfolded], [...waiting.away], waiting.loaded, store.loaded, !agents.length]);
    if (signature === painted) return mark(v.working);
    painted = signature;
    const focused = col.contains(document.activeElement) ? document.activeElement.closest("[data-id]")?.dataset.id : null;
    const onClear = document.activeElement?.matches(".now-clear");
    const kept = new Map([...col.querySelectorAll(".now-ask")].map((row) => [row.dataset.id, row]));
    // Calm only when there is nothing for the person to do, a task due today or before included.
    const quiet = !v.asked.length && !v.waits.length && !v.failed.length && !v.today.length;
    col.querySelector(":scope > .now-calm")?.remove();
    if (quiet && waiting.loaded) col.prepend(h("div.now-calm", emptyState({ pose: "friendly", line: "Nothing needs you",
      // With no agent yet there is nothing to wait for: the way on is to ask for something.
      action: store.loaded && !agents.length ? { label: "Ask for something", run: () => void ark.showConversation() } : null })));
    // A question being read or answered is not drawn again under the person.
    section("ask", "Needs you", [
      ...v.asked.map((q) => (kept.get(q.id)?.dataset.drawn === drawnAs(q) && kept.get(q.id)) || questionRow(q)),
      ...v.waits.map((w) => line({ id: w.id, task: true, mark: h("span.now-face", icon("alert")), title: w.title, sub: w.blocked, open: () => showTicket(w) })),
      ...v.failed.map((n) => doneRow(n)),
    ]);
    section("work", "Working", v.working.map((row) => line({
      id: row.id, mark: face(row.agent.project, row.agent.name), title: clip(row.title, 90),
      sub: saidOf(row),
      end: h("span.agent-live-state", { "data-state": "working", role: "img", "aria-label": "Working" }), open: () => show(working(row)),
    })));
    section("today", "Today", v.today.map((w) => line({ id: w.id, task: true, mark: h("span.now-time", readDue(w.due).day < dayFrom(0) ? icon("alert") : readDue(w.due).at || icon("schedule")), title: w.title, end: w.owner && w.owner !== "user" ? face(w.project, w.owner, 24) : null, open: () => showTicket(w) })));
    const days = new Set(v.days.map(({ day }) => day));
    for (const name of groups.keys()) if (name.startsWith("done:") && !days.has(name.slice(5))) section(name, "", []);
    for (const { day, rows } of v.days) {
      const all = unfolded.has(day), shown = all ? rows : rows.slice(0, ROWS);
      const words = { [dayFrom(0)]: "Done today", [dayFrom(-1)]: "Done yesterday" }[day] || dueWords(day);
      section(`done:${day}`, words, [...shown.map(([latest, ...more]) => doneRow(latest, more)),
        rows.length > ROWS ? h("button.now-link.now-all", { type: "button", "data-id": day, onclick: () => { flip(day); } }, all ? "Show less" : `${rows.length - ROWS} more`) : null].filter(Boolean));
    }
    const held = focused && onClear && col.querySelector(`[data-id="${CSS.escape(focused)}"] > .now-clear`);
    if (held) held.focus({ preventScroll: true });
    else if (focused) (col.querySelector(`[data-id="${CSS.escape(focused)}"] button, button[data-id="${CSS.escape(focused)}"]`) || col.querySelector("button"))?.focus({ preventScroll: true });
    mark(v.working);
  }

  async function refresh() {
    draw();
    void store.refresh();
    void waiting.refresh();
    try { agents = (await loadAgents()).filter((a) => !a.program); } catch { /* what is known stays */ }
    if (alive) draw();
  }

  const redraw = () => { if (alive && !el.hidden) draw(); };
  const offs = [store.on(() => { agents = store.agents; redraw(); }), waiting.on(redraw)];
  let timer;
  const soon = () => { clearTimeout(timer); timer = setTimeout(() => { if (alive && !el.hidden) void refresh(); }, 300); };
  document.addEventListener("ark:scope", redraw);
  for (const name of ["ark:approval", "ark:approval_closed"]) offs.push(ark.on(name, () => queueMicrotask(redraw)));
  for (const name of ["ark:turn_finished", "ark:working"]) offs.push(ark.on(name, soon));
  // What an agent waits for changes with its calls; the sidebar's read of the agents is shared.
  offs.push(ark.on("ark:agents", () => el.hidden || loadAgents().then((all) => { agents = all.filter((a) => !a.program); redraw(); }, () => {})));
  store.recall();
  agents = store.agents;
  void refresh();

  /// The arrows walk the rows.
  el.addEventListener("keydown", (e) => {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.key === "Escape" && panel.shown) { e.preventDefault(); e.stopPropagation(); return panel.close(); }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      const all = [...col.querySelectorAll("button:not(:disabled)")], at = all.indexOf(document.activeElement);
      if (at < 0) return;
      e.preventDefault();
      all[Math.max(0, Math.min(all.length - 1, at + (e.key === "ArrowDown" ? 1 : -1)))].focus();
    }
  });
  return {
    refresh, show: redraw,
    hide() { panel.hide(); },
    dispose() { alive = false; panel.dispose(); clearTimeout(timer); offs.forEach((off) => off()); document.removeEventListener("ark:scope", redraw); },
  };
}
