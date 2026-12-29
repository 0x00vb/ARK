// Plugins are a global destination. Reviewed provider offers and the runtime's connectable
// capabilities are available by default. Connecting an account, or turning on a capability the
// app offers with a switch (the Computer, ADR 0045), is the only enabling action and never grants
// an agent silent access.

import { h, clear } from "./dom.js";
import { registry } from "./ext.js";
import { pluginArtwork } from "./plugin-art.js";
import { skillsMarketplace } from "./marketplace-skills.js";
import { openOutside } from "./links.js";
import { emptyState as emptyBlock, echo } from "./empty.js";
import { marketRow, marketHead, marketState, marketFacts, marketGroups } from "./market-row.js";

function marketplace(el, ark) {
  el.classList.add("marketplace");
  let offers = [];
  let alive = true;
  let generation = 0;
  let detailControl = null;
  let mountedAppId = null;
  let selected = null;
  let chosen = 0;
  let query = "";
  let loading = true;
  let account = null;
  let catalogError = null;
  let connectionsError = null;
  let capabilityError = null;
  const connecting = new Set();
  const body = h("div.market-body");
  const notice = h("div.market-notice", { role: "status" });
  const skillBody = h("div", { hidden: true, id: "market-skills", role: "tabpanel", "aria-labelledby": "market-skills-tab" });
  const search = h("input.market-search", { type: "search", placeholder: "Search plugins", "aria-label": "Search plugins", oninput: () => { query = search.value; draw(); } });
  // What a plugin of the app says the person has of it, by id.
  const states = new Map();
  body.id = "market-plugins";
  body.setAttribute("role", "tabpanel"); body.setAttribute("aria-labelledby", "market-plugins-tab");
  let skillControl = null;
  const tabs = ["Plugins", "Skills"].map((title, index) => h("button", {
    type: "button", role: "tab", id: index === 0 ? "market-plugins-tab" : "market-skills-tab", "aria-selected": String(index === 0), tabindex: index === 0 ? "0" : "-1",
    "aria-controls": index === 0 ? "market-plugins" : "market-skills",
    onclick: () => choose(index),
  }, title));
  function choose(index) {
    chosen = index;
    tabs.forEach((tab, at) => { tab.setAttribute("aria-selected", String(at === index)); tab.tabIndex = at === index ? 0 : -1; });
    body.hidden = index !== 0; skillBody.hidden = index !== 1;
    if (index === 1 && !skillControl) skillControl = skillsMarketplace(skillBody, ark, { tools: skillTools, changed: heads });
    heads();
  }
  /// The tabs and the search belong to the lists; the page of one thing has its own head.
  function heads() {
    search.hidden = chosen !== 0; skillTools.hidden = chosen !== 1;
    bar.hidden = chosen === 0 ? !!selected : !!skillControl?.inside();
  }
  const kinds = h("div.market-types", { role: "tablist", "aria-label": "Catalog type" }, tabs);
  kinds.addEventListener("keydown", event => {
    const at = tabs.indexOf(document.activeElement);
    const next = event.key === "Home" ? 0 : event.key === "End" ? 1 : ["ArrowLeft", "ArrowRight"].includes(event.key) ? 1 - at : null;
    if (at < 0 || next === null) return;
    event.preventDefault(); choose(next); tabs[next].focus();
  });
  const skillTools = h("div.market-tools", { hidden: true });
  const bar = h("div.market-bar", kinds, search, skillTools);

  const result = (promise) => promise.then((value) => ({ value }), (error) => ({ error }));
  const load = async () => {
    const current = ++generation;
    loading = true;
    draw();
    const [accountResult, catalogResult, linkedResult, capabilityResult] = await Promise.all([
      ark.ext ? result(ark.ext("desktop.account")) : Promise.resolve({ value: null }),
      ark.ext ? result(ark.ext("desktop.plugins_catalog")) : Promise.resolve({ value: null }),
      ark.ext ? result(ark.ext("desktop.plugins_connections")) : Promise.resolve({ value: null }),
      result(ark.call("capabilities")),
    ]);
    if (!alive || current !== generation) return;
    account = accountResult.value;
    catalogError = catalogResult.error || null;
    connectionsError = linkedResult.error || null;
    capabilityError = capabilityResult.error || null;
    const connections = new Map((linkedResult.value?.connections || []).map((connection) => [connection.offer, connection]));
    const managed = Array.isArray(catalogResult.value?.offers) ? catalogResult.value.offers.map((offer) => ({
      id: offer.id,
      source: "managed",
      name: offer.name,
      mark: offer.name?.slice(0, 1).toUpperCase() || "•",
      summary: offer.summary,
      category: offer.categories?.[0] || "Plugins",
      operations: offer.operations,
      disclosure: offer.disclosure,
      connection: connections.get(offer.id),
    })) : [];
    const local = Array.isArray(capabilityResult.value) ? capabilityResult.value
      .filter((capability) => !capability.added && (capability.switch || capability.account || capability.state === "connect" || (capability.state === "unavailable" && capability.provider)))
      .map((capability) => ({
        id: `capability:${capability.id}`,
        capabilityId: capability.id,
        source: "local",
        name: capability.label,
        mark: capability.label?.slice(0, 1).toUpperCase() || "•",
        summary: capability.says.charAt(0).toUpperCase() + capability.says.slice(1),
        category: "On this computer",
        switch: !!capability.switch,
        on: capability.state === "ready",
        connection: !capability.switch && capability.state === "ready" ? { id: capability.id, state: "connected", accountLabel: capability.account } : null,
        unavailable: capability.state === "unavailable",
        unavailableReason: capability.why,
      })) : [];
    const appPlugins = [...registry.plugins.values()].map(entry => ({ ...entry, id: `app:${entry.id}`, source: "app" }));
    await Promise.all(appPlugins.filter((entry) => entry.state).map(async (entry) => {
      // One that cannot say is not taken for one they have.
      const state = await Promise.resolve().then(() => entry.state(ark)).catch((error) => { console.error(error); return { installed: false, label: "Set up" }; });
      states.set(entry.id, state);
    }));
    if (!alive || current !== generation) return;
    offers = [...appPlugins, ...managed, ...local];
    loading = false;
    draw();
  };

  const connect = async (entry) => {
    if (connecting.has(entry.id)) return;
    connecting.add(entry.id);
    notice.textContent = "";
    draw();
    try {
      if (entry.source === "local") {
        const { url } = await ark.call("capability_connect", { id: entry.capabilityId });
        openOutside(url);
      } else {
        await ark.ext("desktop.plugins_connect", { offer: entry.id });
      }
      notice.textContent = "Finish in your browser.";
      const until = Date.now() + 300000;
      while (alive && Date.now() < until) {
        await new Promise((resolve) => setTimeout(resolve, 2000));
        if (!alive) return;
        await load();
        const updated = offers.find((offer) => offer.id === entry.id);
        if (updated?.connection?.state === "connected") {
          ark.toast(`${entry.name} connected`);
          return;
        }
      }
    } catch (error) { notice.textContent = error.message || String(error); }
    finally {
      connecting.delete(entry.id);
      draw();
    }
  };

  const disconnect = async (entry) => {
    if (!entry.connection) return;
    notice.textContent = "";
    try {
      if (entry.source === "local") await ark.call("capability_disconnect", { id: entry.capabilityId });
      else await ark.ext("desktop.plugins_disconnect", { id: entry.connection.id });
      await load();
    } catch (error) { notice.textContent = error.message || String(error); }
  };

  const turn = async (entry) => {
    if (connecting.has(entry.id)) return;
    connecting.add(entry.id);
    notice.textContent = "";
    draw();
    try { await ark.call("capability_turn", { id: entry.capabilityId, on: !entry.on }); }
    catch (error) { notice.textContent = error.message || String(error); }
    finally {
      connecting.delete(entry.id);
      await load();
    }
  };

  const switchButton = (entry, look) => {
    const label = entry.on ? "Turn off" : "Turn on";
    return h(`button.btn${look}`, {
      type: "button", "aria-label": `${label} ${entry.name}`, disabled: connecting.has(entry.id), onclick: () => turn(entry),
    }, label);
  };

  const show = (entry) => { selected = entry; draw(); };
  const leave = () => {
    const from = selected?.id;
    selected = null;
    draw();
    [...body.querySelectorAll(".market-row")].find((el) => el.dataset.id === from)?.querySelector(".market-open").focus();
  };

  /// The one thing to do with an entry, the same in its row and on its page; there it is the
  /// main button, unless it takes something away.
  const action = (entry, page = false) => {
    const look = page ? ".primary" : ".small.market-add";
    if (entry.source === "app") {
      const state = states.get(entry.id), label = state?.label || "Open";
      // With nothing to run, its page holds the first step.
      if (page && !state?.run) return null;
      return h(`button.btn${look}`, { type: "button", "aria-label": `${label} ${entry.name}`, disabled: !!state?.off, onclick: () => (state?.run ? run(entry, state) : show(entry)) }, label);
    }
    if (entry.switch) return switchButton(entry, page && entry.on ? "" : look);
    if (entry.connection?.state === "connected") return marketState("Connected");
    if (entry.unavailable) return marketState("Not available");
    const pending = connecting.has(entry.id);
    return h(`button.btn${look}`, {
      type: "button", "aria-label": `Connect ${entry.name}`, onclick: () => connect(entry),
      disabled: pending || (entry.source === "managed" && !!connectionsError),
    }, pending ? "Connecting…" : "Connect");
  };

  /// What it did may change what the person has.
  const run = async (entry, state) => {
    try { await state.run(); }
    catch (error) { notice.textContent = error.message || String(error); return; }
    if (alive) await load();
  };

  const row = (entry) => marketRow({ ...entry, art: pluginArtwork(entry), action: action(entry), open: () => show(entry) });

  const emptyState = () => {
    if (loading) return h("p.settings-none", { role: "status" }, "Loading plugins…");
    if (query) return emptyBlock({ kind: "quiet", status: true, line: `No plugins match ${echo(query)}`, action: { label: "Clear search", ghost: true, run: clearSearch } });
    if (catalogError && account?.state === "signed_out") {
      return emptyBlock({ kind: "quiet", line: "Sign in to see plugins.", action: { label: "Open Account", run: () => ark.openSettings("account") } });
    }
    if (catalogError) return emptyBlock({ kind: "quiet", status: true, line: "Plugins could not be loaded.", action: { label: "Retry", ghost: true, run: load } });
    return emptyBlock({ kind: "quiet", line: "No plugins available." });
  };

  /// Being signed out is no failure: what needs an account is simply not listed.
  const catalogStatus = () => ((account?.state !== "signed_out" && ((catalogError && offers.length) || connectionsError)) || capabilityError
    ? [h("div.market-notice.quiet", { role: "status" }, "Some plugins could not be loaded. ", h("button.btn.ghost.small", { type: "button", onclick: load }, "Retry"))]
    : []);

  const clearSearch = () => {
    query = search.value = "";
    draw();
    search.focus();
  };

  /// What the person has already: on, connected, or an app's own unless it says it is not.
  const has = (entry) => (entry.source === "app" ? states.get(entry.id)?.installed !== false : entry.switch ? entry.on : entry.connection?.state === "connected");

  const drawCatalog = () => {
    const filtered = offers.filter((entry) => `${entry.name} ${entry.summary} ${entry.category}`.toLowerCase().includes(query.toLowerCase()));
    const catalog = h("div.market-catalog", marketGroups(filtered, has, row));
    if (!filtered.length) catalog.append(emptyState());
    clear(body).append(catalog, ...catalogStatus(), notice);
  };

  const head = (entry) => marketHead({ ...entry, art: pluginArtwork(entry), action: action(entry, true), back: leave });

  const drawDetail = (entry) => {
    clear(body).append(head(entry));
    if (entry.source === "app") {
      const host = h("div.market-plugin-settings");
      body.append(...(entry.skills?.length ? [marketFacts([["Skills", entry.skills.map((skill) => skill.name).join(", ")]])] : []), host, notice);
      mountedAppId = entry.id;
      try { detailControl = entry.render(host, ark) || null; }
      catch (error) { host.append(h("p.market-notice", { role: "alert" }, error.message || String(error))); }
      return;
    }
    const facts = marketFacts([
      ["Account", entry.connection?.accountLabel],
      ["Data goes through", entry.disclosure?.payloadProcessors?.map((processor) => processor.name).join(", ")],
    ]);
    const connected = entry.connection?.state === "connected";
    body.append(...[
      entry.unavailable ? h("p.market-state", entry.unavailableReason) : null,
      facts,
      connected ? h("button.btn.ghost.market-remove-detail", { type: "button", onclick: () => disconnect(entry) }, "Disconnect") : null,
      ...catalogStatus(),
      notice,
    ].filter(Boolean));
  };

  const draw = () => {
    if (!alive) return;
    heads();
    // What the person types on the page of an app's plugin stays; its head follows.
    if (selected?.source === "app" && mountedAppId === selected.id) {
      const entry = offers.find((offer) => offer.id === selected.id) || selected;
      const old = body.querySelector(".market-detail"), focused = old.contains(document.activeElement) && document.activeElement.getAttribute("aria-label");
      old.replaceWith(head(entry));
      if (focused) (body.querySelector(`.market-detail [aria-label="${CSS.escape(focused)}"]`) || body.querySelector(".market-detail .btn"))?.focus();
      return;
    }
    detailControl?.dispose?.();
    detailControl = null;
    mountedAppId = null;
    if (selected) drawDetail(offers.find(entry => entry.id === selected.id) || selected);
    else drawCatalog();
  };
  const visibility = new MutationObserver(() => {
    if (!el.closest("[hidden]")) return;
    detailControl?.dispose?.();
    detailControl = null;
    selected = null;
    mountedAppId = null;
    clear(body);
  });
  visibility.observe(el, { attributes: true, attributeFilter: ["hidden"] });
  if (el.parentElement) visibility.observe(el.parentElement, { attributes: true, attributeFilter: ["hidden"] });
  el.append(bar, body, skillBody);
  draw();
  load();
  return { refresh: () => Promise.all([load(), skillControl?.refresh()]), dispose() { alive = false; skillControl?.dispose(); generation += 1; visibility.disconnect(); detailControl?.dispose?.(); detailControl = null; } };
}

export function registerMarketplace(ark) {
  ark.view({ id: "marketplace", title: "Plugins", icon: "workspace", nav: "Plugins", render: (el) => marketplace(el, ark) });
}
