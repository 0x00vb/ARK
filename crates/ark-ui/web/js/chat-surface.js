import { h, icon } from "./dom.js";
import { usageLine } from "./usage.js";

const NEAR_END = 80;

/// The tray of questions floats over the chats. Every thread keeps room for it at its end, so a
/// question never covers the agent's last lines; a chat read at its end stays at its end.
export function watchAsks(tray) {
  if (typeof ResizeObserver === "undefined") return;
  new ResizeObserver(() => {
    const room = tray.childElementCount ? Math.ceil(tray.getBoundingClientRect().height) + 16 : 0;
    const root = document.documentElement;
    if (root.style.getPropertyValue("--asks-room") === `${room}px`) return;
    const atEnd = [...document.querySelectorAll(".scroller")].filter((s) => s.scrollHeight - s.scrollTop - s.clientHeight < NEAR_END);
    root.style.setProperty("--asks-room", `${room}px`);
    for (const s of atEnd) s.scrollTop = s.scrollHeight;
  }).observe(tray);
}

export function createChatSurface({ kind, capabilities = { files: true, model: true } } = {}) {
  const primary = kind === "primary";
  const id = (name) => primary ? { id: name } : {};
  const scroller = h("section.scroller", id("scroller"));
  const threadEl = h("div.thread", id("thread"));
  scroller.append(threadEl);
  const asks = h("div.asks", { ...id("asks"), "aria-live": "polite", ...(primary ? { role: "region", "aria-label": "Questions from all conversations" } : {}) });
  if (primary) watchAsks(asks);
  const uploads = h("div.uploads");
  const queue = h("div.queue", id("queue"));
  const slash = h("div.palette.slash", { ...id("slash"), hidden: true });
  const input = h("textarea", { ...id("input"), rows: "1", placeholder: "Ask anything", spellcheck: "true" });
  const attach = capabilities.files ? h("button.icon-btn.attach", { ...id("attach"), type: "button", title: "Add files", "aria-label": "Add files" }, icon("plus")) : null;
  const mic = h("button.icon-btn.dictate", { ...id("dictate"), type: "button", "aria-label": "Start dictation" });
  const dictationStatus = h("div.dictation-status", { ...id("dictation-status"), role: "status", "aria-live": "polite", hidden: true });
  const model = capabilities.model ? h("button.chip.model-chip", { ...id("model-chip"), type: "button", title: "Model", "aria-haspopup": "menu" }) : null;
  const actions = h("span.chat-view-actions");
  const place = primary ? h("button.chip.place-chip", { id: "place-chip", type: "button", hidden: true }) : null;
  const context = primary ? h("button.ctx-meter", { id: "ctx-ring", type: "button", title: "Context" }) : null;
  const send = h("button.send", { ...id("send"), type: "submit", "aria-label": "Send", disabled: true });
  // One row: + on the left, the text, then the microphone and Send (the text grows the row).
  const form = h("form.composer", { ...id("composer"), autocomplete: "off" }, dictationStatus,
    h("div.composer-bar", attach, input, mic, model, place, context, actions, send));
  const placeLine = primary ? h("div.place-line", { id: "place-line", role: "status", hidden: true }) : null;
  const plans = primary ? h("div.plans", { id: "plans" }) : null;
  const dock = h("div.dock", placeLine, plans, uploads, queue, slash, form);
  const surface = h(`section.chat-surface.${kind}`, scroller, asks, dock);
  // The tray of questions docks on the composer, whatever its height (a long message, files, queued messages).
  const dockWatch = typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => surface.style.setProperty("--dock-h", `${Math.ceil(dock.getBoundingClientRect().height)}px`)) : null;
  dockWatch?.observe(dock);
  const dropUsage = usageLine(dock);
  const release = () => { dockWatch?.disconnect(); dropUsage(); };
  return { release, surface, scroller, threadEl, asks, uploads, queue, slash, input, attach, mic, dictationStatus, model, send, form, actions, dock };
}
