import { h, clear } from "./dom.js";
import { emptyState, echo } from "./empty.js";
import { pluginArtwork } from "./plugin-art.js";
import { marketRow, marketHead, marketState, marketFacts, marketGroups } from "./market-row.js";

const key = (location) => location ? JSON.stringify([location.runtime, location.project, location.session]) : "";

/// A skill of a folder has an id for a name.
const spoken = (id) => { const words = id.replaceAll("-", " "); return words.charAt(0).toUpperCase() + words.slice(1); };

/// `tools` is where its search and Import go, `changed()` hears when a page of one skill opens or
/// closes. Alone it puts them over its list.
export function skillsMarketplace(el, ark, { tools = h("div.market-tools"), changed } = {}) {
  let rows = [], query = "", selected = null;
  let loading = true, packageError = "", skillError = "", notice = "";
  let generation = 0, alive = true, targetKey = "", target = ark;
  const busy = new Set();
  let imported = null, importGeneration = 0, importing = false;
  el.classList.add("market-skills");
  const search = h("input.market-search", { type: "search", placeholder: "Search skills", "aria-label": "Search skills", oninput: () => { query = search.value; draw(); } });
  const chooser = h("input", { type: "file", accept: ".json,application/json", hidden: true, "aria-label": "Skill package file" });
  // The same file can be chosen again.
  chooser.addEventListener("change", () => { const file = chooser.files[0]; void readImport(file, current(), target).finally(() => { chooser.value = ""; }); });
  const importButton = h("button.btn.market-import", { type: "button", "aria-label": "Import skill package", onclick: () => chooser.click() }, "Import");
  tools.append(search, importButton, chooser);
  const body = h("div.market-body");
  if (!tools.parentElement) el.append(tools);
  el.append(body);
  const inside = () => !!imported || !!(selected && rows.some((row) => row.id === selected));

  function location() { return ark.summary?.()?.location; }
  function current() { return key(location()); }
  function select(row) { selected = row.id; draw(); }

  async function load() {
    const wanted = current(), at = ark.at && location() ? ark.at({ ...location() }) : ark;
    const request = ++generation;
    if (targetKey !== wanted) { rows = []; selected = null; notice = ""; imported = null; importing = false; importGeneration++; }
    targetKey = wanted; target = at; loading = true;
    draw();
    const [packages, skills] = await Promise.allSettled([at.call("skill_packages"), at.call("skills")]);
    if (!alive || request !== generation || wanted !== current()) return;
    packageError = packages.status === "rejected" ? String(packages.reason?.message || packages.reason) : !Array.isArray(packages.value) ? "Invalid skill package catalog" : "";
    skillError = skills.status === "rejected" ? String(skills.reason?.message || skills.reason) : !Array.isArray(skills.value) ? "Invalid installed skill list" : "";
    const previousPackages = rows.filter(row => row.source === "package");
    const previousSkills = rows.filter(row => row.source !== "package");
    const offered = packageError ? previousPackages : packages.value.map(row => ({ ...row, source: "package" }));
    const existing = skillError ? previousSkills : skills.value.filter(row => !row.package).map(row => ({
      ...row, id: `${row.scope}:${row.name}`, name: spoken(row.name), summary: row.description, installed: true, available: false,
      source: row.scope === "builtin" ? "builtin" : "local",
    }));
    rows = [...offered, ...existing]; loading = false; draw();
  }

  const pending = row => busy.has(`${targetKey}:${row.id}`);

  async function act(row, method) {
    if (pending(row)) return;
    if (targetKey !== current()) { notice = "The destination changed. Review the current skills."; return load(); }
    const at = target, wanted = targetKey;
    const operationKey = `${wanted}:${row.id}`;
    busy.add(operationKey); notice = ""; draw();
    try {
      await at.call(method, { id: row.id, digest: row.digest });
      if (alive && wanted === current() && method === "skill_package_remove") {
        selected = null;
        ark.toast(`Removed ${row.name}`, row.available ? { action: { label: "Undo", run: () => act(row, "skill_package_install") } } : undefined);
      }
    } catch (error) {
      if (alive && wanted === current()) notice = error.message || String(error);
    } finally {
      busy.delete(operationKey);
      if (alive) await load();
    }
  }

  async function readImport(file, wanted, at) {
    if (!file) return;
    const request = ++importGeneration;
    importing = true; imported = null; notice = ''; draw();
    try {
      if (file.size > 1048576) throw Error('Skill package exceeds the 1 MiB import limit');
      const source = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer());
      const preview = await at.call('skill_packages', { source });
      if (!alive || request !== importGeneration || wanted !== current()) return;
      imported = { ...preview, source, wanted, at };
    } catch (error) {
      if (alive && request === importGeneration && wanted === current()) notice = error.message || String(error);
    } finally {
      if (alive && request === importGeneration) { importing = false; draw(); if (imported) body.querySelector('h2')?.focus(); }
    }
  }

  async function installImport() {
    const item = imported;
    if (!item || importing) return;
    if (item.wanted !== current()) { imported = null; notice = 'The destination changed. Import the package again.'; return load(); }
    importing = true; notice = ''; draw();
    try {
      await item.at.call('skill_package_install', { source: item.source, digest: item.digest });
      if (alive && item.wanted === current()) { imported = null; }
    } catch (error) {
      if (alive && item.wanted === current()) notice = error.message || String(error);
    } finally {
      importing = false;
      if (alive) await load();
    }
  }

  async function exportPackage(row) {
    const wanted = current(), at = target;
    try {
      const packageData = await at.call('skill_packages', { id: row.id });
      if (!alive || wanted !== current()) return;
      const url = URL.createObjectURL(new Blob([JSON.stringify(packageData, null, 2)+'\n'], { type:'application/json' }));
      const link = h('a', { href:url, download:`${row.id}.skills.json` });
      el.append(link); link.click(); link.remove(); setTimeout(() => URL.revokeObjectURL(url), 0);
    } catch (error) { if (alive && wanted === current()) { notice = error.message || String(error); draw(); } }
  }

  function action(row, page = false) {
    if (row.source === "builtin") return marketState("Included");
    if (row.error) return marketState("Needs attention");
    if (row.source !== "package" || !row.available || (row.installed && !row.update_available)) return null;
    const inProgress = pending(row), label = row.update_available ? "Update" : "Add";
    return h(`button.btn${page ? ".primary" : ".small.market-add"}`, { type: "button", "aria-label": `${label} ${row.name}`, disabled: inProgress || !!packageError, onclick: () => act(row, "skill_package_install") },
      inProgress ? `${label === "Add" ? "Adding" : "Updating"}…` : label);
  }

  function status() {
    return [
      packageError || skillError ? h("div.market-notice.quiet", { role: "status" }, "Some skills could not be loaded. ", h("button.btn.ghost.small", { type: "button", onclick: load }, "Retry")) : null,
      notice ? h("p.market-notice", { role: "status" }, notice) : null,
    ].filter(Boolean);
  }

  /// Skills go to one computer. Said when it is not this one.
  const away = () => ark.summary?.()?.place?.name;

  function back() {
    const from = selected;
    selected = null; draw();
    [...body.querySelectorAll(".market-row")].find((el) => el.dataset.id === from)?.querySelector(".market-open").focus();
  }

  function drawImport() {
    const item = imported.package;
    const cancel = () => { importGeneration++; imported = null; draw(); importButton.focus(); };
    const head = marketHead({ ...item, art: pluginArtwork(item), back: cancel,
      action: h("button.btn.primary", { type: "button", "aria-label": `Add ${item.name}`, disabled: importing, onclick: installImport }, importing ? "Adding…" : "Add") });
    head.querySelector("h2").tabIndex = -1;
    // Read before it is added: these are words that agents will follow.
    body.append(head, marketFacts([["Computer", away()], ["Publisher", item.publisher], ["Version", item.version]]) || "",
      ...item.skills.map((skill) => h("section.market-import-files", h("h3.market-heading", skill.name),
        Object.entries(skill.files).map(([path, content]) => h("details", h("summary", path), h("pre", content))))), ...status());
  }

  function drawDetail(row) {
    const kept = row.source === "package" && row.installed;
    body.append(...[
      marketHead({ ...row, art: pluginArtwork(row), action: action(row, true), back }),
      row.error ? h("p.market-notice", { role: "alert" }, row.error) : null,
      marketFacts([["Computer", away()], ["Publisher", row.publisher], ["Version", row.version], ["Skills", row.skills?.join(", ")]]),
      kept ? h("div.market-detail-actions",
        h("button.btn", { type: "button", onclick: () => exportPackage(row) }, "Export"),
        h("button.btn.ghost.market-remove-detail", { type: "button", disabled: pending(row) || !!packageError, onclick: () => act(row, "skill_package_remove") }, pending(row) ? "Removing…" : "Remove")) : null,
      ...status(),
    ].filter(Boolean));
  }

  function draw() {
    if (!alive) return;
    clear(body); el.setAttribute("aria-busy", String(loading));
    importButton.disabled = importing || loading;
    if (changed) changed(); else tools.hidden = inside();
    if (imported) return drawImport();
    const detail = selected && rows.find((row) => row.id === selected);
    if (detail) return drawDetail(detail);
    const filtered = rows.filter((row) => `${row.name} ${row.summary} ${(row.skills || []).join(" ")}`.toLowerCase().includes(query.toLowerCase()));
    body.append(h("div.market-catalog", marketGroups(filtered, (row) => row.installed, (row) => marketRow({ ...row, art: pluginArtwork(row), action: action(row), open: () => select(row) }))));
    if (!filtered.length) {
      const clearSearch = () => { query = search.value = ""; draw(); search.focus(); };
      if (loading) body.append(h("p.settings-none", { role: "status" }, "Loading skills…"));
      else if (query) body.append(emptyState({ kind: "quiet", status: true, line: `No skills match ${echo(query)}`, action: { label: "Clear search", ghost: true, run: clearSearch } }));
      else if (!(packageError || skillError)) body.append(emptyState({ kind: "quiet", line: "No skills available." }));
    }
    body.append(...status());
  }
  const offSummary = ark.on?.("ark:summary", () => { if (targetKey !== current()) load(); });
  const offConnected = ark.on?.("ark:connected", load);
  load();
  return { refresh: load, inside, dispose() { alive = false; generation++; importGeneration++; offSummary?.(); offConnected?.(); } };
}
