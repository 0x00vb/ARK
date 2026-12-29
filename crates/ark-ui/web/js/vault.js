// The Vault (ADR 0179): logins and tokens the person keeps. Settings › Vault lists them, and
// the card of a `vault.ask` question takes one in a chat. A value goes to the host by its own
// call and never comes back: nothing here reads one, and the card's fields are not a message,
// a draft or an answer to the question.

import { h, clear, icon, touch } from "./dom.js";
import { emptyState } from "./empty.js";

const KINDS = { login: "Login", token: "Token" };
const SECRET = { login: "Password", token: "Token" };
const MAX_FILE = 5 * 1024 * 1024;
// Why a login is not tried, as its button says it.
const HELD = {
  wrong: "Did not sign in",
  code: "Asked for a code",
  captcha: "Asked for a captcha",
  checkpoint: "Asked to check it was you",
  refused: "The site refused",
  form: "No sign-in form ARK can use",
  unfinished: "Could not tell if it signed in",
};

function input(name, { type = "text", value = "", placeholder = "", max } = {}) {
  return h("input.sched-input", { type, name, value, placeholder, maxlength: max || null, autocomplete: "off", autocorrect: "off", autocapitalize: "off", spellcheck: "false", "aria-label": name });
}

const field = (label, control) => h("label.sect-field", h("span", label), control);

/// A masked field. Show reveals only what is being typed here: there is nothing else to reveal.
/// It is masked by style, not a password field, so that a browser or a password manager does not
/// offer to keep what is typed. Where the style is not known it is a password field.
function secretInput(label) {
  const masks = CSS.supports("-webkit-text-security", "disc");
  const box = input(label, { type: masks ? "text" : "password" });
  box.classList.add("vault-masked");
  for (const mark of ["data-1p-ignore", "data-lpignore", "data-bwignore"]) box.setAttribute(mark, "true");
  const reveal = h("button.btn.ghost.small.vault-reveal", { type: "button", "aria-pressed": "false" }, "Show");
  const show = (on) => {
    box.classList.toggle("vault-masked", !on);
    if (!masks) box.type = on ? "text" : "password";
    reveal.textContent = on ? "Hide" : "Show";
    reveal.setAttribute("aria-pressed", String(on));
  };
  reveal.addEventListener("click", () => { show(box.classList.contains("vault-masked")); box.focus(); });
  const clearIt = () => { box.value = ""; show(false); };
  return { box, el: h("span.vault-secret", box, reveal), clear: clearIt };
}

// ---- the card in a chat ---------------------------------------------------------------------

export function vaultCard(msg, onDecide) {
  const ark = window.ark;
  const { site, kind, why } = msg.request.input;
  const who = msg.request.agent || "ARK";
  const body = h("div.vault-body");
  const card = h("div.approval.vault-card", { "data-id": msg.id, "data-action": "vault.ask", role: "group", "aria-label": `${KINDS[kind]} for ${site}`, tabindex: "-1" },
    h("div.approval-title", `${who} asks for a ${KINDS[kind].toLowerCase()}`),
    h("div.approval-line", site),
    why ? h("div.approval-summary", why) : null,
    body);
  // The answer only says the person is done with the card: the model hears what was saved, so
  // Cancel is the same answer with nothing saved.
  const decide = () => {
    card.classList.add("decided");
    onDecide(msg.id, "allow_once");
  };
  const cancel = () => h("button.btn.ghost", { type: "button", onclick: () => { for (const b of card.querySelectorAll("button, input")) b.disabled = true; decide(); } }, "Cancel");
  // The answer did not reach the runtime.
  card.restore = () => {
    card.classList.remove("decided");
    for (const b of card.querySelectorAll("button, input")) b.disabled = false;
  };
  card.decide = decide;

  // The Vault is on the computer that asks; a phone gives nothing across the network.
  const elsewhere = msg.place ? `Give it on ${msg.place}.` : touch() ? "Give it on your computer." : null;
  if (elsewhere) {
    body.append(h("p.approval-summary", elsewhere), h("div.approval-actions", cancel()));
    return card;
  }

  const user = kind === "login" ? input("User", { max: 200, autocomplete: "off" }) : null;
  const name = kind === "token" ? input("Name", { max: 100, placeholder: "What it is for" }) : null;
  const secret = secretInput(SECRET[kind]);
  const why_ = h("p.sched-why", { role: "alert" });
  const over = h("p.vault-replaces", { role: "status" });
  let item = null;

  const form = (replacing) => {
    const save = h("button.btn.primary", { type: "submit", disabled: true }, replacing ? "Save" : "Save to Vault");
    const fresh = () => { over.textContent = ""; save.textContent = replacing ? "Save" : "Save to Vault"; };
    fresh();
    secret.box.oninput = () => { save.disabled = !secret.box.value; };
    for (const box of [user, name]) if (box) box.oninput = fresh;
    const el = h("form.vault-form", { novalidate: true },
      !replacing && user ? field("User", user) : null,
      !replacing && name ? field("Name", name) : null,
      field(SECRET[kind], secret.el),
      over,
      why_,
      h("div.approval-actions", save,
        replacing ? h("button.btn.ghost", { type: "button", onclick: () => { secret.clear(); saved(); } }, "Cancel") : cancel()));
    el.addEventListener("submit", async (e) => {
      e.preventDefault();
      if (!secret.box.value || save.disabled) return;
      save.disabled = true;
      why_.textContent = "";
      try {
        const got = replacing
          ? await ark.call("vault_replace", { id: item.id, value: secret.box.value })
          : await ark.call("vault_save", { ask: msg.id, site, kind, user: user?.value || "", name: name?.value || "", value: secret.box.value, replace: !!over.textContent });
        // Nothing was written: the person says whether to.
        if (got.replaces) {
          over.textContent = `Replaces ${got.replaces}`;
          save.textContent = "Replace";
          save.disabled = false;
          return;
        }
        item = got;
      } catch (error) {
        why_.textContent = error.message || String(error);
        save.disabled = false;
        return;
      }
      secret.clear();
      saved();
      if (!replacing) decide();
    });
    el.addEventListener("keydown", (e) => {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      e.stopPropagation();
      el.querySelector(".btn.ghost:not(.vault-reveal)").click();
    });
    clear(body).append(el);
    return el;
  };
  const saved = () => {
    card.dataset.saved = "";
    clear(body).append(h("div.vault-saved", { role: "status" },
      icon("check"),
      h("span.vault-saved-name", `Saved ${item.name}`),
      h("button.btn.ghost.small", { type: "button", onclick: () => { form(true); secret.box.focus(); } }, "Replace")));
  };
  card.restore = () => {
    card.classList.remove("decided");
    for (const b of card.querySelectorAll("button, input")) b.disabled = false;
    // Saved, but the question still waits: it can be told again.
    if (item && !body.querySelector(".vault-resend")) body.append(h("div.approval-actions.vault-resend", h("button.btn", { type: "button", onclick: (e) => { e.currentTarget.parentElement.remove(); decide(); } }, "Continue")));
  };
  form(false);
  return card;
}

// ---- import ---------------------------------------------------------------------------------

/// The rows of a CSV file: quoted fields may hold commas, quotes and line breaks.
export function csvRows(text) {
  const rows = [];
  let row = [], cell = "", quoted = false;
  const src = text.replace(/^\uFEFF/, "");
  for (let i = 0; i < src.length; i++) {
    const c = src[i];
    if (quoted) {
      if (c !== '"') cell += c;
      else if (src[i + 1] === '"') { cell += '"'; i++; }
      else quoted = false;
    } else if (c === '"' && !cell) quoted = true;
    else if (c === ",") { row.push(cell); cell = ""; }
    else if (c === "\n" || c === "\r") {
      if (c === "\r" && src[i + 1] === "\n") i++;
      row.push(cell); cell = "";
      if (row.some(Boolean)) rows.push(row);
      row = [];
    } else cell += c;
  }
  row.push(cell);
  if (row.some(Boolean)) rows.push(row);
  return rows;
}

// The column names of 1Password, Chrome, Safari, Firefox, Bitwarden and LastPass. Notes and
// one-time codes stay behind: they can hold secrets, and only the value is kept secret here.
const COLUMNS = {
  name: ["title", "name"],
  site: ["login_uri", "url", "website"],
  user: ["login_username", "username"],
  value: ["login_password", "password"],
};

function hostOf(address) {
  const text = address.trim().split(",")[0];
  if (!text) return null;
  try {
    const url = new URL(text.includes("://") ? text : `https://${text}`);
    return url.protocol === "https:" && url.hostname.includes(".") ? url.hostname : null;
  } catch {
    return null;
  }
}

/// The logins of a password manager's export, each with why it cannot be brought in, if so.
export function readExport(text) {
  const [head, ...rows] = csvRows(text);
  const names = (head || []).map((n) => n.trim().toLowerCase());
  const at = Object.fromEntries(Object.entries(COLUMNS).map(([k, all]) => [k, all.map((n) => names.indexOf(n)).find((i) => i >= 0) ?? -1]));
  if (at.site < 0 || at.value < 0) return null;
  const type = names.indexOf("type");
  return rows.filter((r) => type < 0 || !r[type] || r[type] === "login").map((r) => {
    const get = (k) => (at[k] < 0 ? "" : r[at[k]] || "");
    const site = hostOf(get("site"));
    const value = get("value");
    return { name: get("name").slice(0, 100), site, address: get("site"), user: get("user"), value, why: !site ? "No https address" : !value ? "No password" : "" };
  });
}

// ---- Settings › Vault -------------------------------------------------------------------------

function section(el, ark) {
  const phone = touch();
  const bar = h("div.vault-bar");
  const work = h("div.vault-work");
  const list = h("div.plugin-list.vault-list");
  const rest = h("div");
  el.append(bar, work, list, rest,
    h("p.plugin-detail.vault-limits", "Passwords stay on this computer and go to their site. An agent that runs programs or controls this computer could still reach them."));
  let items = [];

  const words = (e) => e.message || String(e);
  const close = () => { clear(work); draw(); };

  const load = async () => {
    try {
      const got = await ark.call("vault_list");
      items = got.items;
    } catch (e) {
      clear(rest).append(emptyState({ kind: "quiet", line: "Could not read the Vault", detail: words(e), action: { label: "Try again", run: load, ghost: true }, status: true }));
      return;
    }
    draw();
  };

  const draw = () => {
    clear(rest);
    clear(bar);
    if (!phone && !work.firstChild) {
      bar.append(
        h("button.btn.primary.small", { type: "button", onclick: () => form() }, "New"),
        h("button.btn.ghost.small", { type: "button", onclick: () => file.click() }, "Import"));
    }
    const open = work.firstChild?.dataset.id;
    clear(list).append(...items.filter((item) => item.id !== open).map((item) => {
      const sub = [item.site, item.user].filter(Boolean).join(" · ");
      const main = h("div.plugin-main",
        h("div.plugin-name", item.name),
        h("div.plugin-detail", sub),
        item.needs_value ? h("div.plugin-detail.vault-needs", `Needs its ${SECRET[item.kind].toLowerCase()} again`) : null);
      return phone
        ? h("div.plugin-row.setting-row", main)
        : h("button.plugin-row.setting-row.vault-row", { type: "button", "data-id": item.id, onclick: () => form(item) }, main, icon("chevron-right"));
    }));
    if (!items.length && !work.firstChild) rest.append(emptyState({ kind: "quiet", line: "No logins or tokens yet", status: true }));
  };

  /// Who may use a login without being asked, each with a way to take it back.
  const allowedRows = (item) => {
    const rows = h("div.vault-allowed");
    const none = () => { if (!rows.firstChild) rows.append(h("span.vault-asks", "Every agent asks first")); };
    for (const a of item.allowed || []) {
      const row = h("div.vault-who",
        h("span.vault-who-name", a.in ? `${a.name} · ${a.in}` : a.name),
        h("button.btn.ghost.small", { type: "button", "aria-label": `Remove ${a.name}`, onclick: async (e) => {
          const button = e.currentTarget;
          button.disabled = true;
          try {
            await ark.call("vault_revoke", { id: item.id, project: a.project, who: a.who });
          } catch (error) {
            button.disabled = false;
            return ark.toast(words(error));
          }
          row.remove();
          item.allowed = item.allowed.filter((other) => other !== a);
          none();
        } }, "Remove"));
      rows.append(row);
    }
    none();
    return h("div.sect-field", h("span", "May use it"), rows);
  };

  /// A new item, or one the person opened.
  const form = (item = null) => {
    let kind = item?.kind || "login";
    const site = input("Site", { value: item?.site || "", placeholder: "example.com", max: 253 });
    site.readOnly = !!item;
    const name = input("Name", { value: item?.name || "", max: 100 });
    const user = input("User", { value: item?.user || "", max: 200 });
    const note = input("When to use it", { value: item?.note || "", max: 500 });
    let secret = secretInput(SECRET[kind]);
    const why = h("p.sched-why", { role: "alert" });
    const over = h("p.vault-replaces", { role: "status" });
    const userField = field("User", user);
    const secretField = h("div");
    const putKind = () => {
      userField.hidden = kind !== "login";
      const typed = secret.box.value;
      secret = secretInput(SECRET[kind]);
      secret.box.value = typed;
      secret.box.addEventListener("input", ready);
      clear(secretField).append(field(SECRET[kind], secret.el));
    };
    const kinds = h("div.vault-kinds", { role: "radiogroup", "aria-label": "Kind" }, Object.entries(KINDS).map(([id, label]) =>
      h("label.vault-kind", h("input", { type: "radio", name: "vault-kind", value: id, checked: id === kind || null, onchange: () => { kind = id; putKind(); ready(); } }), h("span", label))));
    const changed = () => !item || name.value !== item.name || user.value !== item.user || note.value !== item.note;
    const ready = () => { save.disabled = !site.value.trim() || (!item && !secret.box.value) || !changed(); };
    const save = h("button.btn.primary.small", { type: "submit" }, "Save");
    const run = async (call) => {
      why.textContent = "";
      try {
        await call();
      } catch (e) {
        why.textContent = words(e);
        ready();
        return false;
      }
      return true;
    };

    const replace = () => {
      const next = secretInput(SECRET[item.kind]);
      const keep = h("button.btn.primary.small", { type: "button", disabled: true }, `Save ${SECRET[item.kind].toLowerCase()}`);
      next.box.addEventListener("input", () => { keep.disabled = !next.box.value; });
      const put = async () => {
        if (!next.box.value) return;
        keep.disabled = true;
        if (!(await run(() => ark.call("vault_replace", { id: item.id, value: next.box.value })))) return void (keep.disabled = false);
        next.clear();
        ark.toast(`${SECRET[item.kind]} replaced`);
        close();
        await load();
      };
      keep.addEventListener("click", put);
      next.box.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); void put(); } });
      clear(secretField).append(field(`New ${SECRET[item.kind].toLowerCase()}`, next.el), h("div.vault-replace", keep));
      next.box.focus();
    };

    const remove = async () => {
      let gone;
      if (!(await run(async () => { gone = await ark.call("vault_delete", { id: item.id }); }))) return;
      close();
      await load();
      ark.toast(`Deleted ${gone.name}`, { action: { label: "Undo", run: () => void ark.call("vault_restore", { item: gone }).then(load, (e) => ark.toast(words(e))) } });
    };

    const box = h("form.sched-form.sect-form.vault-form", { novalidate: true, "aria-label": item ? item.name : "New item" },
      item ? null : kinds,
      field("Site", site),
      field("Name", name),
      userField,
      field("Note", note),
      secretField,
      item?.held ? h("button.btn.ghost.small.vault-again", { type: "button", onclick: async (e) => {
        const button = e.currentTarget;
        button.disabled = true;
        if (!(await run(() => ark.call("vault_try_again", { id: item.id })))) return void (button.disabled = false);
        item.held = null;
        button.remove();
        await load();
      } }, `${HELD[item.held]}. Try again`) : null,
      item?.kind === "login" ? allowedRows(item) : null,
      item?.used_ms ? h("div.sect-field", h("span", "Last used"), h("span.vault-used", new Date(item.used_ms).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }))) : null,
      over,
      why,
      h("div.sched-actions",
        item ? h("button.btn.ghost.small.sched-delete", { type: "button", onclick: remove }, "Delete") : h("span"),
        h("span.vault-right", h("button.btn.ghost.small", { type: "button", onclick: close }, "Cancel"), save)));
    box.addEventListener("input", () => { over.textContent = ""; save.textContent = "Save"; ready(); });
    box.addEventListener("keydown", (e) => {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      e.stopPropagation();
      close();
    });
    box.addEventListener("submit", async (e) => {
      e.preventDefault();
      if (save.disabled) return;
      save.disabled = true;
      const what = { kind, site: site.value, name: name.value, user: kind === "login" ? user.value : "", note: note.value };
      const sent = item ? { ...what, id: item.id } : { ...what, value: secret.box.value, replace: !!over.textContent };
      let got;
      if (!(await run(async () => { got = await ark.call("vault_save", sent); }))) return;
      if (got.replaces) {
        over.textContent = `Replaces ${got.replaces}`;
        save.textContent = "Replace";
        save.disabled = false;
        return;
      }
      secret.clear();
      close();
      await load();
    });
    clear(work).append(box);
    if (item) box.dataset.id = item.id;
    draw();
    if (item) {
      clear(secretField).append(h("div.sect-field", h("span", SECRET[item.kind]), h("button.btn.ghost.small.vault-change", { type: "button", onclick: replace }, "Replace")));
      name.focus();
    } else {
      putKind();
      site.focus();
    }
    ready();
  };

  /// Pick the rows of an export to bring in. None is picked to begin with.
  const pick = (rows) => {
    const why = h("p.sched-why", { role: "alert" });
    // What a row would write over. "All" leaves those out: each is the person's own choice.
    const over = rows.map((row) => items.find((i) => i.kind === "login" && !i.needs_value && i.site === row.site && i.user === row.user.trim()));
    const boxes = rows.map((row) => h("input", { type: "checkbox", disabled: row.why ? true : null, onchange: () => count() }));
    const go = h("button.btn.primary.small", { type: "submit", disabled: true }, "Import");
    const picked = () => rows.filter((_, i) => boxes[i].checked);
    const count = () => { const n = picked().length; go.disabled = !n; go.textContent = n ? `Import ${n}` : "Import"; };
    const all = h("button.btn.ghost.small", { type: "button", onclick: () => {
      const plain = boxes.filter((b, i) => !b.disabled && !over[i]);
      const on = plain.some((b) => !b.checked);
      for (const b of plain) b.checked = on;
      count();
    } }, "All");
    const box = h("form.sched-form.vault-form.vault-import", { "aria-label": "Import" },
      h("div.vault-picks", rows.map((row, i) => h("label.vault-pick", boxes[i],
        h("span.plugin-main",
          h("span.plugin-name", row.name || row.site || row.address),
          h("span.plugin-detail", row.why || [row.site, row.user].filter(Boolean).join(" · ")),
          over[i] && !row.why ? h("span.plugin-detail.vault-replaces", `Replaces ${over[i].name}`) : null)))),
      why,
      h("div.sched-actions", all, h("span.vault-right", h("button.btn.ghost.small", { type: "button", onclick: close }, "Cancel"), go)));
    box.addEventListener("submit", async (e) => {
      e.preventDefault();
      go.disabled = true;
      let done = 0;
      const failed = [];
      for (const [i, row] of rows.entries()) {
        if (!boxes[i].checked) continue;
        try {
          const got = await ark.call("vault_save", { kind: "login", site: row.site, name: row.name, user: row.user, value: row.value, replace: !!over[i] });
          if (got.replaces) {
            failed.push(`${row.name || row.site}: would replace ${got.replaces}`);
            continue;
          }
          boxes[i].checked = false;
          boxes[i].disabled = true;
          done++;
        } catch (error) {
          failed.push(`${row.name || row.site}: ${words(error)}`);
        }
      }
      if (failed.length) why.textContent = failed.join(". ");
      else close();
      ark.toast(`Imported ${done}`);
      await load();
    });
    clear(work).append(box);
    draw();
  };

  const file = h("input", { type: "file", accept: ".csv,text/csv", hidden: true, "aria-label": "CSV file" });
  file.addEventListener("change", async () => {
    const chosen = file.files[0];
    file.value = "";
    if (!chosen) return;
    if (chosen.size > MAX_FILE) return ark.toast("That file is over 5 MB.");
    const rows = readExport(await chosen.text());
    if (!rows?.length) return ark.toast("No logins found. Export a CSV from your password manager.");
    pick(rows);
  });
  el.append(file);
  load();
  return { refresh: load, dispose: () => clear(work) };
}

export function registerVault(ark) {
  ark.setting({ id: "vault", title: "Vault", icon: "shield", builtin: true, render: (el) => section(el, ark) });
}
