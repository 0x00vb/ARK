import { h } from "./dom.js";
import { chatView } from "./chat-view.js";
import { emptyState } from "./empty.js";

// The first screen of a window that has only agents and none yet: a question, the chat's message
// box and three examples. The app's `start` makes the agent and takes the message.

const EXAMPLES = ["Make a price list for my bakery", "Write a polite payment reminder", "Every Monday, write my shop’s post"];

/// `start({ location, text, images })` resolves true when the message is taken and false when the
/// person turned back; `location()` is where files go and where the agent is made.
export function firstScreen(api, { location, start }) {
  let busy = false, uploading = 0;
  const host = h("div.first-chat");
  const alert = () => h("p.first-error", { role: "alert" }, "Could not start. Try again.");
  const view = chatView(host, api, {
    placeholder: "Ask anything",
    files: { captureOrigin },
    submit: (text, options) => void send(text, options),
  });
  view.input.setAttribute("aria-label", "Message");
  const chips = EXAMPLES.map((words) => h("button.first-example", { type: "button", onclick: () => { view.set(words); view.focus(); } }, words));
  const examples = h("div.first-examples", chips);
  const status = h("span.sr-only.first-status", { role: "status" });
  const el = h("div.first", emptyState({ pose: "friendly", line: "What do you need?" }), host, status);
  // The order read and tabbed is the order shown: a phone has the examples above the box.
  const phone = matchMedia("(max-width: 600px)");
  const arrange = () => (phone.matches ? host.before(examples) : host.after(examples));
  phone.addEventListener("change", arrange);
  arrange();
  // An example never replaces words the person wrote.
  view.input.addEventListener("input", () => { examples.dataset.hidden = String(!!view.input.value && !EXAMPLES.includes(view.input.value)); });

  function paint() {
    el.setAttribute("aria-busy", String(busy));
    status.textContent = busy ? "Sending" : "";
    view.input.readOnly = busy;
    for (const chip of chips) chip.disabled = busy;
    view.setComposer({ submitDisabled: busy || uploading > 0 });
  }

  function captureOrigin() {
    const target = api.at(location());
    return {
      uploadApi: target,
      attachImages: !!target.taskImages?.(),
      progressTarget: view.uploads,
      started() { uploading++; paint(); },
      finished() { uploading--; paint(); },
      appendDraft(line, images = [], words = false) {
        view.addImages(images);
        if (line) view.addLine(line, { focus: false, words });
      },
    };
  }

  async function send(text, { images = [], named = false } = {}) {
    // The words and pictures stay on screen until the message is taken.
    view.set(named ? "" : text);
    view.addImages(images);
    busy = true;
    el.querySelector(".first-error")?.remove();
    paint();
    try {
      if (await start({ location: location(), text, images })) {
        view.set("");
        for (const image of view.stashImages()) if (image.url) URL.revokeObjectURL(image.url);
      }
    } catch (error) {
      console.error("first message", error);
      host.after(alert());
    } finally {
      busy = false;
      paint();
      view.input.dispatchEvent(new Event("input"));
      view.focus();
    }
  }

  return {
    el,
    focus: () => view.focus(),
    captureOrigin,
    /// Words another screen wrote for the person; what is in the box stays.
    write(text, images) {
      view.addImages(images);
      if (view.input.value.trim()) view.addLine(text); else view.set(text);
      view.focus();
    },
    /// A message on its way, or words and pictures not sent yet: the screen keeps them.
    holds: () => busy || uploading > 0 || host.querySelector("form").dataset.empty === "false",
  };
}
