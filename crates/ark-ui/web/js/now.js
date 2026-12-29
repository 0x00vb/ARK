// Now: what needs the person, what is being done, what is next today, and what was finished. It
// is the first place to look and the only list of what waits: the questions of this computer and
// of the ones it reaches are answered here.

import { h, clear, icon, clip, agentFace } from "./dom.js";
import { approvalCard } from "./conversation.js";
import { emptyState } from "./empty.js";
import { dayFrom, readDue } from "./due.js";
import { viewOf } from "./state.js";
import { liveChat } from "./destination.js";
import { whereOf } from "./waiting.js";

export function registerNow(ark, deps) {
  ark.view({ id: "now", title: "Now", icon: "bell", nav: "Now", when: () => deps.hasAgents(), render: (el) => now(el, ark, deps) });
}

function now(el, ark, { store, waiting, approvals, decide, loadAgents }) {
  el.classList.add("now");
  const col = h("div.now-col");
  el.append(col);
  let alive = true, painted = "", agents = store.agents;
  const groups = new Map();

  const face = (project, name, size = 36) => {
    const a = agents.find((x) => x.name === name && (!project || x.project === project));
    return h("span.now-face", name ? agentFace(name, size, a?.look || "") : icon("check"));
  };
  const nameOf = (project, name) => agents.find((x) => x.name === name && (!project || x.project === project))?.title || name || "";

  /// This computer's questions with everything they ask about, then the other computers'.
  const questions = () => [
    ...approvals().map((msg) => ({ id: `here:${msg.id}`, project: msg.project, agent: msg.request?.agent, msg, answer: (decision) => decide(msg.id, decision) })),
    ...waiting.questions.map((q) => ({
      id: `${q.runtime}:${q.id}`, agent: q.agent, where: q.runtime, away: waiting.away.has(q.runtime),
      msg: { id: q.id, title: null, line: q.title, choices: q.choices, request: { agent: q.agent || q.runtime } },
      answer: (decision) => ark.call("attention_answer", { runtime: q.runtime, id: q.id, decision }),
    })),
  ];

  function questionRow(q) {
    const card = approvalCard(q.msg, async (_id, decision) => {
      try { await q.answer(decision); } catch (error) {
        card.classList.remove("decided");
        for (const b of card.querySelectorAll("button")) b.disabled = false;
        ark.toast("Not answered. Try again.");
      }
    });
    const who = [nameOf(q.project, q.agent) || "ARK", q.where].filter(Boolean).join(" · ");
    card.querySelector(".approval-title").textContent = who;
    if (q.away) for (const b of card.querySelectorAll("button")) b.disabled = true;
    const chat = agents.find((a) => a.name === q.agent && !a.place);
    if (chat) card.querySelector(".approval-actions").append(h("button.btn.ghost", { type: "button", onclick: () => void ark.openAgentChat(chat.name, { project: chat.project, conversation: liveChat(chat, true) }) }, "Open chat"));
    return h("div.now-ask", { "data-id": q.id, "data-away": q.away ? "true" : null }, face(q.project, q.agent), card);
  }

  const line = ({ id, mark, title, sub, end, open }) => h("button.now-row", { type: "button", "data-id": id, onclick: open }, mark, h("span.now-text", h("span.now-title", title), sub ? h("span.now-sub", sub) : null), end);

  function read() {
    const inScope = store.deps.scopeFilter();
    const today = dayFrom(0), items = store.items();
    const asked = questions().filter((q) => !q.agent || q.where || agents.some((a) => a.name === q.agent && inScope(a)));
    const working = agents.filter((a) => inScope(a) && !a.program && (a.running?.length || viewOf(a).working) && !asked.some((q) => q.agent === a.name));
    return {
      asked,
      waits: items.filter((w) => w.status === "ask" && !w.question),
      working: working.map((a) => ({ agent: a, doing: items.find((w) => w.owner === a.name && w.project === a.project && w.status === "doing")?.title || a.live?.find((c) => c.mark !== "asking")?.title || a.preview || "" })),
      today: items.filter((w) => w.state === "todo" && w.status !== "ask" && readDue(w.due) && readDue(w.due).day <= today).sort((a, b) => readDue(a.due).ms - readDue(b.due).ms),
      news: waiting.items,
    };
  }

  function section(key, label, rows) {
    let part = groups.get(key);
    if (!rows.length) { part?.remove(); groups.delete(key); return; }
    if (!part) { part = h("section.now-group", { "aria-label": label }, h("h2.plan-group", label), h("div.now-rows")); groups.set(key, part); }
    part.lastChild.replaceChildren(...rows);
    col.append(part);
  }

  function draw() {
    const v = read();
    const signature = JSON.stringify([v.asked.map((q) => [q.id, q.away]), v.waits.map((w) => [w.id, w.title, w.blocked]), v.working.map((w) => [w.agent.name, w.agent.project, w.doing]), v.today.map((w) => [w.id, w.title, w.due]), v.news.map((n) => [n.runtime, n.id]), waiting.loaded, store.loaded, !agents.length]);
    if (signature === painted) return;
    painted = signature;
    const focused = col.contains(document.activeElement) ? document.activeElement.closest("[data-id]")?.dataset.id : null;
    const kept = new Map([...col.querySelectorAll(".now-ask")].map((row) => [row.dataset.id, row]));
    // Calm only when there is nothing for the person to do, a task due today or before included.
    const quiet = !v.asked.length && !v.waits.length && !v.today.length;
    col.querySelector(":scope > .now-calm")?.remove();
    if (quiet && waiting.loaded) col.prepend(h("div.now-calm", emptyState({ pose: "friendly", line: "Nothing needs you",
      // With no agent yet there is nothing to wait for: the way on is to ask for something.
      action: store.loaded && !agents.length ? { label: "Ask for something", run: () => void ark.showConversation() } : null })));
    // A question being read or answered is not drawn again under the person.
    section("ask", "Needs you", [
      ...v.asked.map((q) => (kept.get(q.id)?.dataset.away === (q.away ? "true" : undefined) && kept.get(q.id)) || questionRow(q)),
      ...v.waits.map((w) => line({ id: w.id, mark: h("span.now-face", icon("alert")), title: w.title, sub: w.blocked, open: () => ark.openView("plan", { task: w.id }) })),
    ]);
    section("work", "Working", v.working.map(({ agent: a, doing }) => line({
      id: `${a.project}/${a.name}`, mark: face(a.project, a.name), title: clip(doing || a.title || a.name, 90), sub: doing ? a.title || a.name : "", end: h("span.task-live", { role: "img", "aria-label": "Working" }),
      open: () => void ark.openAgentChat(a.name, { project: a.project, conversation: liveChat(a), ...(a.place ? { session: a.session } : {}) }),
    })));
    section("today", "Today", v.today.map((w) => line({ id: w.id, mark: h("span.now-time", readDue(w.due).day < dayFrom(0) ? icon("alert") : readDue(w.due).at || icon("schedule")), title: w.title, end: w.owner && w.owner !== "user" ? face(w.project, w.owner, 24) : null, open: () => ark.openView("plan", { task: w.id }) })));
    section("news", "Done", v.news.map((n) => h("div.now-news", { "data-id": n.id, "data-kind": n.kind },
      line({ id: n.id, mark: n.agent ? face(null, n.agent) : h("span.now-face", icon(n.kind === "failed" ? "alert" : "check")), title: clip(n.title, 90), sub: n.kind === "failed" ? `Did not finish · ${whereOf(n)}` : whereOf(n), open: () => void waiting.go(n) }),
      h("button.icon-btn.small", { type: "button", title: "Clear", "aria-label": `Clear: ${n.title}`, onclick: () => void waiting.clear(n) }, icon("x")))));
    if (focused) (col.querySelector(`[data-id="${CSS.escape(focused)}"] button, button[data-id="${CSS.escape(focused)}"]`) || col.querySelector("button"))?.focus({ preventScroll: true });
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
  store.recall();
  agents = store.agents;
  void refresh();

  /// The arrows walk the rows.
  el.addEventListener("keydown", (e) => {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      const all = [...col.querySelectorAll("button:not(:disabled)")], at = all.indexOf(document.activeElement);
      if (at < 0) return;
      e.preventDefault();
      all[Math.max(0, Math.min(all.length - 1, at + (e.key === "ArrowDown" ? 1 : -1)))].focus();
    }
  });
  return {
    refresh, show: redraw,
    dispose() { alive = false; clearTimeout(timer); offs.forEach((off) => off()); document.removeEventListener("ark:scope", redraw); },
  };
}
