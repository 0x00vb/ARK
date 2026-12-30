// Settings › Computers (ADR 0052): the person's own computers a chat can run on. Adding one
// sets it up over the person's own `ssh` (the hosts of ~/.ssh/config, or user@host typed); each
// step shows as it runs, and a step that needs the person (ssh asking about a new host, sudo)
// opens a terminal on this computer for it. Removing one takes ARK off it.

import { h, icon, clear, askInPlace } from "./dom.js";
import { pick } from "./pick.js";
import { settingRow } from "./settings.js";
import { terminalSheet } from "./places.js";

const STEPS = [
  ["connect", "Connect"],
  ["look", "Check"],
  ["install", "Install"],
  ["start", "Start"],
  ["pair", "Link"],
  ["tunnel", "Connect the chat"],
];

const STATE = {
  ok: "Ready",
  starting: "Connecting",
  down: "Not answering",
  refused: "Signed this computer out",
  too_old: "Runs an older version",
};

// What a failed setup says for each cause ark-reach names, and the one button that helps: none
// where only the person can, away from here. A changed identity is a safety stop.
const FAILED = {
  host_key_changed: [(name) => `The identity of ${name} changed, so ARK stopped. Check with whoever looks after it before you connect again.`, null],
  needs_terminal: [(name) => `This computer does not know ${name} yet. Check its identity to go on.`, "terminal"],
  auth_refused: [(name) => `${name} did not accept this computer's key.`, "terminal"],
  name_not_found: [(name) => `No computer called ${name} was found. Check the name.`, "rename"],
  unreachable: [(name) => `${name} does not answer. Check that it is on and online.`, "again"],
  unsupported: [(name) => `ARK cannot run on the system ${name} has.`, null],
  forwarding_refused: [(name) => `${name} does not allow the connection ARK needs.`, "again"],
  build_mismatch: [() => "The copy of ARK to install was not the right one, so nothing was sent.", "again"],
  not_started: [(name) => `ARK was installed on ${name} but did not start.`, "again"],
  failed: [(name) => `Could not set up ${name}.`, "again"],
};

function section(el, ark) {
  el.classList.add("plugins");
  const list = h("div.plugin-list");
  const add = h("div.plugin-list.computer-add");
  const invite = h("div.computer-invite", { hidden: true });
  const why = h("p.plugin-why", { role: "status" });
  // Where the person's agents are kept: one stored choice.
  const keep = h("div.plugin-list.keep-agents", { hidden: true });
  // The signed-in account lists the computers itself (ADR 0147).
  let accountHub = false;
  // The setup running, if any: `{target, step, failure}`.
  let setup = null;
  // A computer behind a router joins by running one command there (ADR 0138): what the app
  // says that command is, when this runtime takes computers that dial out to it.
  let joinCommand = null;
  let inviteEnds = null;

  const drawKeep = async (chosen, here, stays) => {
    const places = (await ark.call("places").catch(() => null))?.places || [];
    const names = places.map((p) => p.name);
    if (chosen && !names.includes(chosen)) names.push(chosen);
    clear(keep);
    keep.hidden = !names.length;
    if (keep.hidden) return;
    const choice = pick("Keep agents on", [["", "This computer"], ...names.map((name) => [name, name])], chosen || "");
    // The agents made before the choice can go too: one press, then the button goes.
    let move = null;
    const offer = (count) => {
      move?.remove();
      move = null;
      if (!chosen || !(count > 0)) return;
      const button = h("button.btn.small", { type: "button" }, count === 1 ? "Move 1 agent" : `Move ${count} agents`);
      button.onclick = async () => {
        button.disabled = true;
        try {
          const said = await ark.call("home_computer", { place: chosen, all: true });
          button.remove();
          move = null;
          tell(said?.stays);
          why.textContent = "";
        } catch (e) {
          button.disabled = false;
          why.textContent = e.message || String(e);
        }
      };
      move = button;
      choice.before(button);
    };
    // Who the choice does not send, and why: a press shows them under the row.
    let told = null;
    let rows = [];
    const shut = () => {
      for (const row of rows) row.remove();
      rows = [];
      told?.setAttribute("aria-expanded", "false");
    };
    const tell = (stays = []) => {
      shut();
      told?.remove();
      told = null;
      if (!stays.length) return;
      const button = h("button.btn.ghost.small", { type: "button", "aria-expanded": "false" },
        stays.length === 1 ? "1 stays here" : `${stays.length} stay here`);
      button.onclick = () => {
        if (rows.length) return shut();
        rows = stays.map((s) => settingRow(s.title || s.agent, s.why));
        keep.append(...rows);
        button.setAttribute("aria-expanded", "true");
        button.focus(); // WebKit does not focus a pressed button, and Escape needs it.
      };
      told = button;
      (move || choice).before(button);
    };
    keep.onkeydown = (e) => {
      if (e.key !== "Escape" || !rows.length) return;
      e.stopPropagation();
      shut();
      told.focus();
    };
    choice.onchange = async () => {
      try {
        const said = await ark.call("home_computer", { place: choice.value || null });
        chosen = choice.value;
        offer(said?.here);
        tell(said?.stays);
        why.textContent = "";
      } catch (e) {
        choice.value = chosen || "";
        why.textContent = e.message || String(e);
      }
    };
    keep.append(settingRow("Keep agents on", null, choice));
    offer(here);
    tell(stays);
  };

  const drawList = async () => {
    let v;
    try {
      v = await ark.call("computers");
    } catch {
      clear(list);
      list.hidden = false;
      list.append(settingRow("Could not read the computers", null,
        h("button.btn.small", { type: "button", onclick: () => drawList() }, "Try again")));
      return;
    }
    joinCommand = v.can_invite && v.join_command ? v.join_command : null;
    // The signed-in account lists the computers and the team in its own place (ADR 0147).
    accountHub = Boolean(v.account_hub);
    await drawKeep(v.home, v.here, v.stays);
    el.hidden = accountHub && keep.hidden;
    if (accountHub) {
      clear(list);
      clear(add);
      return;
    }
    clear(list);
    // With no computer linked there is nothing to list: the way to add one says so.
    list.hidden = !v.computers.length;
    for (const c of v.computers) {
      const detail = [STATE[c.state] || "Not set up"];
      const controls = [];
      if (!c.linger) {
        detail.push(`Stops when you log out of ${c.name}`);
        controls.push(h("button.btn.small", { type: "button", onclick: () => answer(c.target, () => drawList()) }, "Keep running"));
      }
      const remove = h("button.btn.ghost.small.plugin-remove", { type: "button", "aria-label": `Remove ${c.name}` }, "Remove");
      controls.push(remove);
      const row = settingRow(c.name, detail.join(" · "), ...controls);
      list.append(row);
      removable(c, row, remove);
    }
  };

  // Removing asks once, in place: ARK's data there stays unless the person says otherwise.
  const removable = (c, row, remove) => {
    let shown = row;
    const go = async (deleteStore, hereOnly = false) => {
      for (const b of shown.querySelectorAll("button")) b.disabled = true;
      try {
        await ark.call("computer_remove", { name: c.name, delete_store: deleteStore, here_only: hereOnly });
        ark.toast(`${c.name} removed`);
        drawList();
      } catch (e) {
        // It could not be done there (gone, rebuilt, refused): it can be forgotten here alone.
        const words = String(e.message || e);
        const failed = settingRow(`Could not remove ${c.name}`,
          /here only/.test(words) ? words : `${words}. Remove here only forgets it on this computer; ARK stays on ${c.name}.`,
          h("button.btn.small", { type: "button", onclick: () => go(false, true) }, "Remove here only"),
          h("button.btn.ghost.small", { type: "button", onclick: () => drawList() }, "Cancel"));
        shown.replaceWith(failed);
        shown = failed;
      }
    };
    const said = c.address
      ? `Its chats leave this computer's list. This computer stays signed in on ${c.name} until you sign it out there.`
      : "Its chats leave this computer's list.";
    const wipe = h("button.btn.ghost.small.plugin-remove", { type: "button" }, "Remove and delete its data there");
    // Nothing brings that data back, so it has a question of its own.
    askInPlace(wipe, () => go(true));
    // What removing does takes the row's line while it asks.
    const detail = row.querySelector(".plugin-detail");
    const state = detail.textContent;
    detail.setAttribute("role", "status");
    askInPlace(remove, () => go(false), {
      also: wipe,
      asked: (on) => { detail.textContent = on ? said : state; },
    });
  };

  // One line to paste on the computer, with a code that ends in ten minutes.
  const closeInvite = (opener) => {
    clearTimeout(inviteEnds);
    invite.hidden = true;
    clear(invite);
    opener?.focus();
  };
  const openInvite = async (opener) => {
    let made;
    try {
      made = await ark.call("computer_invite");
    } catch (e) {
      why.textContent = e.message || String(e);
      return;
    }
    clearTimeout(inviteEnds);
    const line = joinCommand.replaceAll("{url}", location.origin).replaceAll("{code}", made.code);
    const command = h("code.computer-command", { title: line }, line);
    const copy = h("button.btn.small.primary", { type: "button" }, "Copy");
    const done = h("button.btn.ghost.small", { type: "button", onclick: () => closeInvite(opener) }, "Done");
    copy.onclick = async () => {
      try {
        await navigator.clipboard.writeText(line);
      } catch {
        getSelection()?.selectAllChildren(command);
        return;
      }
      copy.textContent = "Copied";
      why.textContent = "Copied";
      setTimeout(() => { copy.textContent = "Copy"; }, 1500);
    };
    clear(invite);
    invite.hidden = false;
    invite.onkeydown = (e) => { if (e.key === "Escape") closeInvite(opener); };
    invite.append(command, h("div.computer-actions", copy, done));
    copy.focus();
    inviteEnds = setTimeout(() => {
      command.classList.add("ended");
      copy.disabled = true;
      done.replaceWith(h("button.btn.small", { type: "button", onclick: () => openInvite(opener) }, "New command"));
      why.textContent = "The command ended";
    }, Math.max(0, made.ends_ms - Date.now()));
  };

  // A step that needs the person: its command in a terminal here, then the setup again.
  const answer = (target, then) =>
    terminalSheet(ark, "Answer the question", `for ${target}`, (cols, rows) => ark.call("computer_terminal", { target, cols, rows }), then);

  const start = async (target) => {
    target = target.trim();
    if (!target) return;
    why.textContent = "";
    setup = { target, step: "connect", failure: null };
    drawAdd();
    try {
      await ark.call("computer_add", { target });
    } catch (e) {
      setup = { target, step: "connect", failure: { words: e.message || String(e) } };
      drawAdd();
    }
  };

  const drawAdd = async (typed = "") => {
    if (accountHub) return;
    clear(add);
    if (setup) {
      const at = STEPS.findIndex(([k]) => k === setup.step);
      const steps = h("ol.computer-steps", ...STEPS.map(([k, label], i) =>
        h("li", { "data-state": setup.failure && i === at ? "failed" : i < at ? "done" : i === at ? "now" : "next" }, label)));
      add.append(h("div.computer-setup", h("div.computer-setup-head", icon("server"), h("span", setup.target)), steps));
      if (setup.failure) {
        const f = setup.failure;
        const target = setup.target;
        // Without a cause the call itself was refused, in words written for the person.
        const [say, button] = f.cause ? FAILED[f.cause] || FAILED.failed : [() => f.words, "again"];
        const press = (label, onclick) => h("button.btn.small.primary", { type: "button", onclick }, label);
        const help = button === "terminal" && f.terminal ? press("Answer in a terminal", () => answer(target, () => start(target)))
          : button === "rename" ? press("Change the name", () => { setup = null; drawAdd(target); })
            : button ? press("Try again", () => start(target))
              : null;
        const cancel = h("button.btn.ghost.small", { type: "button", onclick: () => { setup = null; drawAdd(); } }, "Cancel");
        add.append(h("div.computer-failure", h("p", say(target.split("@").pop())), h("div.computer-actions", help, cancel)));
      }
      return;
    }
    // `user@host` sets it up over ssh; an address (https://…) needs a code made there instead.
    const code = h("input.menu-input.computer-code", {
      type: "text", placeholder: "Code", "aria-label": "Code", autocomplete: "one-time-code", autocapitalize: "characters", spellcheck: "false", maxlength: "12", hidden: true,
      onkeydown: (e) => e.key === "Enter" && submit(),
    });
    const field = h("input.menu-input.computer-target", {
      type: "text", placeholder: "user@host", "aria-label": "Computer", autocomplete: "off", autocapitalize: "off", spellcheck: "false",
      oninput: () => (code.hidden = !/^https?:/i.test(field.value.trim())),
      onkeydown: (e) => e.key === "Enter" && submit(),
    });
    const submit = async () => {
      if (code.hidden) return start(field.value);
      go.disabled = true;
      why.textContent = "";
      try {
        const r = await ark.call("computer_add", { target: field.value.trim(), code: code.value });
        ark.toast(`${r.name} is ready`);
        drawList();
        drawAdd();
      } catch (e) {
        why.textContent = e.message || String(e);
        go.disabled = false;
      }
    };
    const go = h("button.btn.small.primary", { type: "button", onclick: () => submit() }, "Add");
    const hosts = await ark.call("computer_hosts").catch(() => []);
    const known = hosts.length
      ? h("div.computer-hosts", ...hosts.map((k) =>
        h("button.btn.small.computer-host", { type: "button", title: `${k.user ? `${k.user}@` : ""}${k.hostname}`, onclick: () => start(k.name) }, icon("server"), h("span", k.name))))
      : null;
    const byCommand = joinCommand
      ? h("button.btn.small", { type: "button", onclick: (e) => openInvite(e.currentTarget) }, "Add with a command")
      : null;
    add.append(settingRow("Add a computer", null, field, code, go, byCommand), invite, ...(known ? [known] : []));
    if (typed) {
      field.value = typed;
      field.focus();
    }
    // Tailscale may take a few seconds to answer: its computers join the row when it does.
    // Missing or off is one button that fixes it: ARK does not install a network (ADR 0178).
    ark.call("computer_tailnet").then((net) => {
      if (!field.isConnected) return;
      if (net.state === "missing") {
        return add.append(h("div.computer-hosts", h("a.btn.small.computer-host", { href: "https://tailscale.com/download" }, "Get Tailscale")));
      }
      if (net.state === "off") {
        const on = h("button.btn.small", { type: "button", onclick: async () => {
          on.disabled = true;
          on.textContent = "Turning on…";
          why.textContent = "";
          try {
            await ark.call("computer_tailnet_on");
            drawAdd();
          } catch (e) {
            why.textContent = e.message || String(e);
            on.disabled = false;
            on.textContent = "Turn on Tailscale";
          }
        } }, "Turn on Tailscale");
        return add.append(h("div.computer-hosts", on));
      }
      if (!net.computers?.length) return;
      add.append(h("div.computer-hosts", ...net.computers.map((p) =>
        h("button.btn.small.computer-host", {
          type: "button",
          title: p.address,
          onclick: () => {
            field.value = p.address;
            field.dispatchEvent(new Event("input"));
            field.focus();
          },
        }, icon("server"), h("span", p.name), h("span.computer-system", p.system)))));
    }).catch(() => {});
  };

  const offJoined = ark.on("ark:computer_joined", (m) => {
    if (!invite.hidden) closeInvite(null);
    ark.toast(`${m.name} is ready`);
    why.textContent = `${m.name} is ready`;
    drawList();
  });
  const off = ark.on("ark:computer_setup", (m) => {
    if (!setup || m.target !== setup.target) return;
    if (m.done) {
      if (!setup) return;
      setup = null;
      ark.toast(`${m.name} is ready`);
      drawList();
    } else if (m.failure) setup.failure = m.failure;
    else if (m.step) setup.step = m.step;
    drawAdd();
  });

  el.append(keep, list, add, why);
  // The add row knows whether a command can be offered once the list was read.
  drawList().then(() => { if (!el.hidden) drawAdd(); });
  return { refresh: () => drawList(), dispose: () => { off(); offJoined(); clearTimeout(inviteEnds); } };
}

/// Offer the section when the app lets the person add computers.
export async function registerComputers(ark) {
  const v = await ark.call("computers").catch(() => null);
  if (!v?.can_add) return;
  // Signed in to the account there is nothing to add here: only where agents are kept.
  if (v.account_hub && !v.home && !(await ark.call("places").catch(() => null))?.places?.length) return;
  ark.setting({ id: "computers", title: "Computers", icon: "server", builtin: true, render: (el) => section(el, ark) });
}
