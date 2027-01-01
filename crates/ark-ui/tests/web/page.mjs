// Drives the real ark-ui page in WebKit (the engine behind the macOS desktop window) against a
// host that `tests/page.rs` starts with a scripted mock model. `ARK_UI_BROWSER=chromium` uses
// Chromium instead, the engine behind WebView2 on Windows.
//
//   node page.mjs <scenario> <url>
//
// Each scenario guards a rendering bug found while dogfooding. Exit code 0 means it held.

import { engine } from "./browser.mjs";
import assert from "node:assert/strict";
import { readFile, writeFile } from "node:fs/promises";

const [scenario, url] = process.argv.slice(2);

// What a turn shows, in order, as plain strings. Replayed and live turns must agree on this.
async function shape(page) {
  return page.evaluate(() => {
    const turn = [...document.querySelectorAll(".turn")].pop();
    const out = [];
    for (const el of turn.querySelector(".agent").children) {
      const cls = el.classList;
      if (cls.contains("working-line") || cls.contains("turn-foot")) continue;
      const text = el.innerText.trim().replace(/\s+/g, " ");
      if (cls.contains("steered")) out.push(`steer: ${text}`);
      else if (cls.contains("answer")) out.push(`answer: ${text}`);
      else if (cls.contains("prose")) out.push(`text: ${text}`);
      // "Worked for 8s": its time differs between a live and a replayed turn.
      else if (cls.contains("worked")) out.push("worked");
      else if (cls.contains("work")) { if (el.dataset.summary != null) out.push(`work: ${el.querySelector(".work-summary").innerText.trim()}`); }
      else out.push(`${el.className}: ${text}`);
    }
    return out;
  });
}

// A choice of the shared list: press it, then the row with these words.
async function chooseFrom(control, words) {
  await control.click();
  await control.page().getByRole("menuitem", { name: words, exact: true }).click();
}

// A picture of the page for a person to check, when `ARK_UI_SHOTS` names a folder.
async function shot(page, name) {
  const dir = process.env.ARK_UI_SHOTS;
  if (!dir) return;
  await page.waitForTimeout(500); // What was moving has arrived.
  await page.screenshot({ path: `${dir}/${name}.png` });
}

async function finished(page, send) {
  const done = page.evaluate(() => new Promise((ok) => window.ark.on("ark:turn_finished", ok)));
  await send();
  await done;
  // The page redraws streamed text on the next frame.
  await page.waitForTimeout(150);
}

/// A new chat starts in Auto and runs project writes without a question. A scenario that tests the
/// question itself sets Manual first, as the model does when asked in words.
async function manual(page) {
  await page.locator("#app.ready").waitFor();
  await page.waitForFunction(() => window.ark.summary()?.execution_mode === "auto");
  await page.evaluate(() => window.ark.setExecutionMode("manual"));
}

/// The model is chosen in the chat's details; the composer carries no model chip.
async function openModelMenu(page) {
  if (!(await page.locator('.identity-row[data-row="model"]').isVisible())) await page.locator("#chat-identity").click();
  await page.locator('.identity-row[data-row="model"]').click();
}

/// The scenarios read numbers as written in one country, whatever this computer is set to. What the
/// runtime said is kept in `saidRegion`.
const inTheStates = () => {
  const pin = () => {
    const root = document.documentElement;
    if (!root?.hasAttribute("data-region") || window.saidRegion !== undefined) return;
    window.saidRegion = root.dataset.region;
    root.dataset.region = "US";
    seen.disconnect();
  };
  const seen = new MutationObserver(pin);
  seen.observe(document, { childList: true });
  pin();
};

const scenarios = {
  async "product-followups"(page) {
    const calls=[];page.on('request',request=>{if(request.method()==='POST'&&new URL(request.url()).pathname==='/rpc') calls.push(request.postDataJSON());});
    await page.evaluate(()=>window.ark.openView('marketplace'));
    await page.getByRole('tab',{name:'Skills',exact:true}).click();
    const data={id:'private.notes',name:'Private notes',summary:'Private workflow',publisher:'Local author',version:'1',skills:[{name:'private-notes',files:{'SKILL.md':'---\nname: private-notes\ndescription: Keep private notes\n---\nRead references/checklist.md.','references/checklist.md':'Use actual evidence. '+ 'x'.repeat(500)}}]};
    await page.getByLabel('Skill package file').setInputFiles({name:'private.skills.json',mimeType:'application/json',buffer:Buffer.from(JSON.stringify(data))});
    await page.getByRole('heading',{name:'Private notes',level:2}).waitFor();
    assert.equal(await page.getByRole('heading',{name:'Private notes',level:2}).evaluate(el=>el===document.activeElement),true);
    await page.getByText('references/checklist.md',{exact:true}).click();
    await page.setViewportSize({width:390,height:850});
    assert.ok(await page.locator('.market-skills').evaluate(el=>el.scrollWidth<=el.clientWidth));
    await shot(page,'real-private-import-narrow');
    await page.getByRole('button',{name:'Add Private notes',exact:true}).click();
    await page.getByRole('button',{name:'View Private notes',exact:true}).click();
    const downloading=page.waitForEvent('download');await page.getByRole('button',{name:'Export',exact:true}).click();
    const download=await downloading;const stream=await download.createReadStream();let source='';for await(const chunk of stream)source+=chunk;
    assert.deepEqual(JSON.parse(source),data);
    await page.getByRole('button',{name:'Remove',exact:true}).click();
    await page.getByRole('button',{name:'View Private notes',exact:true}).waitFor({state:'detached'});
    const retained=await page.evaluate(()=>window.ark.call('skill_packages',{id:'private.notes'}));assert.deepEqual(retained,data);
    assert.equal(calls.filter(call=>call.method==='send').length,0);
  },

  // Projects left the sidebar (ADR 0110): the old extension point says so by name, and the
  // sidebar lists ARK.
  async "project-sections"(page) {
    const error = await page.evaluate(() => {
      try { window.ark.projectSection({ id: "project-notes", label: "Project notes", render() {} }); return null; }
      catch (error) { return error.name; }
    });
    assert.equal(error, "RemovedExtensionPoint");
    await page.locator('#agents .agent-btn[data-key="ark"]').waitFor();
    assert.equal(await page.locator("#projects, .project-row").count(), 0);
  },
  async "devices-startup"(page) {
    const result = await page.evaluate(async () => {
      const { registerDevices } = await import('./js/devices.js');
      const originalFetch = window.fetch, originalTauri = window.__TAURI__;
      const originalSecure = Object.getOwnPropertyDescriptor(window, 'isSecureContext');
      const sections = [], ark = { setting: section => sections.push(section.id) };
      let requests = 0;
      try {
        // An insecure page cannot subscribe, but Devices still lists and signs out devices,
        // so a bad session reply keeps the section without pairing. No native bridge is used.
        Object.defineProperty(window, 'isSecureContext', { configurable: true, value: false });
        window.fetch = async () => { requests++; throw Error('Unexpected native session request'); };
        window.__TAURI__ = { core: {} };
        await registerDevices(ark);
        const native = { requests, sections: sections.splice(0) };
        delete window.__TAURI__;
        window.fetch = async () => new Response('<!doctype html>', { status: 200, headers: { 'content-type': 'text/html' } });
        let malformedError = null;
        try { await registerDevices(ark); } catch (error) { malformedError = error.message; }
        const malformed = { error: malformedError, sections: sections.splice(0) };
        window.fetch = async () => { throw Error('Offline'); };
        let networkError = null;
        try { await registerDevices(ark); } catch (error) { networkError = error.message; }
        const network = { error: networkError, sections: sections.splice(0) };
        window.fetch = async () => new Response(JSON.stringify({ pairing: true }), { status: 200, headers: { 'content-type': 'application/json' } });
        await registerDevices(ark);
        return { native, malformed, network, pairing: sections.splice(0) };
      } finally {
        window.fetch = originalFetch;
        if (originalTauri === undefined) delete window.__TAURI__; else window.__TAURI__ = originalTauri;
        if (originalSecure) Object.defineProperty(window, 'isSecureContext', originalSecure); else delete window.isSecureContext;
      }
    });
    assert.deepEqual(result, { native: { requests: 0, sections: [] }, malformed: { error: null, sections: ['devices'] },
      network: { error: null, sections: ['devices'] }, pairing: ['devices'] });
  },
  async "draft-isolation"(page) {
    const input = page.locator("#input");
    const a = await page.evaluate(() => window.ark.summary().session.id);
    const first = "Earlier draft 👋 reunión.";
    const second = "Separate draft 🐈.";
    const open = async (id) => {
      await page.evaluate(id => window.ark.openSession(id), id);
      await page.evaluate(id => window.ark.shown(id), id);
    };
    await input.fill(first);
    await page.evaluate(() => window.ark.newSession());
    await page.waitForFunction(a => window.ark.summary().session.id !== a, a);
    const b = await page.evaluate(() => window.ark.summary().session.id);
    await page.evaluate(id => window.ark.shown(id), b);
    assert.equal(await input.inputValue(), "", "a new chat starts with its own empty draft");
    await input.fill(second);
    await open(a);
    assert.equal(await input.inputValue(), first);
    await open(b);
    assert.equal(await input.inputValue(), second);
    await input.fill("");
    await open(a);
    await open(b);
    assert.equal(await input.inputValue(), "", "an intentionally cleared draft stays empty");
    await input.fill(second);
    await input.evaluate(el => { el.focus(); el.setSelectionRange(2, 2); });
    await page.evaluate(() => window.ark.call("rename_session", { title: "Draft B" }));
    await page.waitForFunction(() => window.ark.summary().session.title === "Draft B");
    assert.equal(await input.inputValue(), second, "same-chat summaries preserve text");
    assert.equal(await input.evaluate(el => el.selectionStart), 2, "same-chat summaries preserve selection");
    assert.equal((await page.evaluate(() => window.ark.call("transcript"))).length, 0);
    await shot(page, "draft-isolation");
  },
  async "file-viewer-consumer"(page) {
    await page.evaluate(() => window.ark.openFile('sites.geojson'));
    const frame = page.frameLocator('iframe[title="Map"]');
    await frame.getByRole('button', { name: 'Fit', exact: true }).waitFor({ timeout: 5000 });
    await frame.getByText('Features', { exact: true }).click();
    await frame.getByRole('button', { name: 'Site one', exact: true }).click();
    await frame.locator('#selection').filter({ hasText: 'Site one' }).waitFor();
    await page.getByRole('button', { name: 'Source', exact: true }).click();
    await page.locator('textarea.wb-editor').waitFor();
    await page.getByRole('button', { name: 'Map', exact: true }).click();
    await frame.getByRole('button', { name: 'Fit', exact: true }).waitFor();
    await page.evaluate(() => window.ark.openFile('part.stl'));
    const model = page.getByRole('region', { name: '3D model', exact: true });
    await model.getByRole('button', { name: 'Fit', exact: true }).waitFor();
    await model.getByRole('button', { name: 'Wireframe', exact: true }).click();
    await shot(page, 'consumer-file-viewer');
    await page.reload();
    await page.getByRole('button', { name: 'Retry', exact: true }).waitFor();
    await page.bringToFront();
    await page.waitForTimeout(200);
    assert.equal(await page.getByRole('region', { name: '3D model', exact: true }).count(), 0, 'recovery must wait for Retry');
    const bookmark = await page.evaluate(() => JSON.parse(sessionStorage.getItem('ark-file-recovery')));
    assert.deepEqual(Object.keys(bookmark).sort(), ['location', 'path', 'version']);
    assert.equal(bookmark.path, 'part.stl');
    await page.getByRole('button', { name: 'Retry', exact: true }).click();
    await model.getByRole('button', { name: 'Fit', exact: true }).waitFor();
    await page.getByRole('button', { name: 'Close part.stl', exact: true }).click();
    assert.equal(await page.evaluate(() => sessionStorage.getItem('ark-file-recovery')), null);
    await page.reload();
    await page.locator('#app.ready').waitFor();
    assert.equal(await page.getByRole('button', { name: 'Retry', exact: true }).count(), 0);
    assert.equal(await page.evaluate(async () => {
      const { fileRecovery } = await import('/js/file.js');
      const here = window.ark.summary().location;
      for (const key of ['runtime', 'project', 'session']) {
        fileRecovery(here, 'sites.geojson', 'remember');
        if (fileRecovery({ ...here, [key]: 'another' }) !== null || sessionStorage.getItem('ark-file-recovery') !== null) return false;
        fileRecovery({ ...here, [key]: 'x'.repeat(513) }, 'sites.geojson', 'remember');
        if (sessionStorage.getItem('ark-file-recovery') !== null) return false;
      }
      sessionStorage.setItem('ark-file-recovery', '{broken');
      return fileRecovery(here) === null && sessionStorage.getItem('ark-file-recovery') === null;
    }), true);
  },
  async "advanced-files"(page) {
    const probe = await page.evaluate(async () => {
      const run = path => new Promise(resolve => {
        const worker = new Worker(path, { type: 'module' });
        worker.onmessage = ({ data }) => { worker.terminate(); resolve(data); };
        worker.onerror = () => { worker.terminate(); resolve('error'); };
      });
      return { wasm: await run('/ext/wasm-probe.js'), plain: await run('/ext/plain-probe.js') };
    });
    assert.equal(probe.wasm.compiled, true);
    assert.equal(probe.plain.fetched, true);
    assert.equal(typeof probe.wasm.fetched, 'string', 'the registered worker cannot fetch');
    assert.equal(typeof probe.plain.compiled, 'string', 'an ordinary asset worker cannot compile WASM');
    await page.evaluate(() => {
      window.__viewerCalls = 0;
      window.__viewerReads = 0;
      window.ark.fileViewer({ id: 'proof', kinds: ['map', 'model'], async render(el, file, api) {
        window.__viewerCalls++;
        if (file.format === 'stl') {
          const refused = label => api.confirm(label).then(() => 'opened', error => error.message);
          window.__confirmRefusals = await Promise.all(['', '  ', 'x'.repeat(81), 5].map(refused));
          const opening = api.confirm('Open model');
          window.__confirmRefusals.push(await refused('Again'));
          await opening;
        }
        window.__viewerReads++;
        const bytes = await api.read(0);
        el.append(api.h('button', { type: 'button', onclick: () => api.setFocus({ id: 'site-1', label: 'Site one', properties: { name: 'Site one' } }) }, 'Select site'));
        el.append(api.h('span.proof-model', `${file.kind}:${file.size}:${bytes.length}`));
        return { dispose() { window.__viewerDisposed = (window.__viewerDisposed || 0) + 1; } };
      } });
      window.ark.openFile('sites.geojson');
    });
    await page.getByRole('button', { name: 'Select site', exact: true }).click();
    await page.getByRole('button', { name: 'Source', exact: true }).click();
    await page.locator('textarea.wb-editor').waitFor();
    assert.match(await page.locator('textarea.wb-editor').inputValue(), /FeatureCollection/);
    await page.getByRole('button', { name: 'Map', exact: true }).click();
    await page.getByRole('button', { name: 'Select site', exact: true }).waitFor();
    assert.equal(await page.evaluate(() => window.__viewerDisposed), 1);
    await page.evaluate(() => window.ark.openFile('bad.geojson'));
    await page.getByRole('button', { name: 'Source', exact: true }).click();
    assert.equal(await page.locator('textarea.wb-editor').inputValue(), '{broken');
    await page.evaluate(() => window.ark.openFile('bad.ifc'));
    await page.getByText('This IFC file has an invalid header', { exact: true }).waitFor();
    await page.getByRole('button', { name: 'Source', exact: true }).click();
    const source = page.getByRole('textbox', { name: 'bad.ifc', exact: true });
    await source.waitFor();
    assert.equal(await source.inputValue(), 'invalid IFC source');
    assert.equal(await source.evaluate(el => el.readOnly), true);
    assert.equal(await page.getByRole('button', { name: 'Save', exact: true }).count(), 0);
    await page.getByRole('button', { name: 'Model', exact: true }).click();
    await page.getByRole('button', { name: 'Source', exact: true }).waitFor();
    await page.evaluate(() => window.ark.openFile('large.stl'));
    const open = page.getByRole('button', { name: 'Open model', exact: true });
    await open.waitFor();
    const reads = await page.evaluate(() => window.__viewerReads);
    await open.evaluate(el => { window.__oldFileAllow = el; });
    await page.getByRole('button', { name: 'Cancel', exact: true }).click();
    await page.evaluate(() => window.__oldFileAllow.click());
    assert.equal(await page.evaluate(() => window.__viewerReads), reads);
    await page.getByRole('button', { name: 'Retry', exact: true }).click();
    await open.click();
    assert.deepEqual(await page.evaluate(() => window.__confirmRefusals), Array(5).fill('Invalid file view confirmation'));
    await page.waitForFunction(() => [...document.querySelectorAll('.proof-model')].some(el => el.textContent === 'model:30000084:1048576'));
    await page.setViewportSize({ width: 420, height: 780 });
    await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' });
    await shot(page, 'advanced-files');
  },
  // Closing while the target runtime is still opening leaves no sheet or terminal behind. If
  // the late reply contains a terminal, the UI closes it immediately.
  async "terminal-close-race"(page) {
    await page.evaluate(async () => {
      const { terminalSheet } = await import("/js/places.js");
      window.__lateCloses = [];
      const api = {
        resource: async (ref, kind, input) => window.__lateCloses.push({ ref, kind, input }),
      };
      const opened = new Promise((resolve) => { window.__resolveLateTerminal = resolve; });
      window.__lateSheet = terminalSheet(
        api,
        "Install Grok",
        "on this Mac",
        () => opened,
      );
    });
    const sheet = page.locator(".program-sheet");
    await sheet.waitFor();
    await sheet.getByRole("button", { name: "Close", exact: true }).last().click();
    await sheet.waitFor({ state: "detached" });
    await page.evaluate(() => window.__resolveLateTerminal({
      session: "late-terminal",
      ref: { runtime: "remote", project: "project", session: "chat" },
    }));
    await page.evaluate(() => window.__lateSheet);
    await page.waitForFunction(() => window.__lateCloses.length === 1);
    const closes = await page.evaluate(() => window.__lateCloses);
    assert.deepEqual(closes, [{
      ref: { runtime: "remote", project: "project", session: "chat" },
      kind: "terminal_close",
      input: { session: "late-terminal" },
    }]);
    assert.equal(await page.locator(".program-overlay").count(), 0);
  },

  // Another computer's terminal is fitted again when its sheet changes size, its shell is told,
  // also for a change made while it was opening, and closing stops the watching.
  async "terminal-refit"(page) {
    await page.setViewportSize({ width: 900, height: 700 });
    await page.evaluate(async () => {
      const watching = (window.__watching = new Set());
      const Real = window.ResizeObserver;
      window.ResizeObserver = class extends Real {
        observe(el) { if (el.matches(".term-box")) watching.add(this); super.observe(el); }
        disconnect() { watching.delete(this); super.disconnect(); }
      };
      const { terminalSheet } = await import("/js/places.js");
      window.__sizes = [];
      const api = {
        resource: async (ref, kind, input) => { if (kind === "terminal_resize") window.__sizes.push(input); },
      };
      terminalSheet(api, "Shell", "on vps", (cols) => new Promise((resolve) => {
        window.__openedAt = cols;
        window.__answer = () => resolve({ session: "far", ref: { id: "far" } });
      }));
    });
    await page.waitForFunction(() => window.__openedAt);
    const opened = await page.evaluate(() => window.__openedAt);
    const narrowerThan = async (width, cols) => {
      await page.setViewportSize({ width, height: 700 });
      await page.waitForFunction((cols) => window.__sizes.at(-1)?.cols < cols, cols, { timeout: 5000 });
      return page.evaluate(() => window.__sizes.at(-1));
    };
    await page.setViewportSize({ width: 600, height: 700 });
    await page.waitForTimeout(200);
    await page.evaluate(() => window.__answer());
    await page.waitForFunction((cols) => window.__sizes.at(-1)?.cols < cols, opened, { timeout: 5000 });
    const first = await page.evaluate(() => window.__sizes.at(-1));
    const second = await narrowerThan(420, first.cols);
    assert.equal(second.session, "far");
    assert.ok(second.rows > 0);
    assert.equal(await page.evaluate(() => window.__watching.size), 1);
    await page.locator(".program-sheet").getByRole("button", { name: "Close", exact: true }).last().click();
    await page.locator(".program-overlay").waitFor({ state: "detached" });
    assert.equal(await page.evaluate(() => window.__watching.size), 0);
  },

  // A setup program that ends is not a setup that worked: the sheet reads the computer's state
  // again, and offers Done only when the step is no longer pending there.
  async "setup-sheet-checks"(page) {
    const run = (after) => page.evaluate(async (after) => {
      const { programSheet } = await import("/js/places.js");
      const api = {
        summary: () => ({ place: null }),
        resource: async () => ({}),
        call: async (method) => method === "place_setup"
          ? { session: "s1", ref: { location: { runtime: "far", project: "p", session: "c" }, kind: "terminal", id: "s1" }, ended: true, history: "" }
          : [{ provider: "grok", label: "Grok", ...after }],
      };
      window.__ended = [];
      programSheet(api, { provider: "grok", label: "Grok", step: "install" }, "vps", (ok) => window.__ended.push(ok));
    }, after);
    const sheet = page.locator(".program-sheet");
    await run({ step: "install" });
    await sheet.waitFor();
    await sheet.getByText("Could not confirm Grok was installed").waitFor();
    assert.equal(await sheet.getByRole("button", { name: "Retry", exact: true }).isVisible(), true);
    assert.equal(await sheet.getByRole("button", { name: "Done", exact: true }).isVisible(), false);
    await sheet.getByRole("button", { name: "Close", exact: true }).last().click();
    await sheet.waitFor({ state: "detached" });
    assert.deepEqual(await page.evaluate(() => window.__ended), [false]);
    await run({ step: "sign_in" });
    await sheet.waitFor();
    await sheet.getByRole("button", { name: "Done", exact: true }).waitFor();
    assert.equal(await sheet.getByRole("button", { name: "Retry", exact: true }).isVisible(), false);
    await sheet.getByRole("button", { name: "Done", exact: true }).click();
    assert.deepEqual(await page.evaluate(() => window.__ended), [true]);
  },

  // The existing Terminal panel opens a project shell. No project action or main-column view is
  // added, and opening it does not create, select or read a chat.
  async "project-terminal"(page) {
    const before = await page.evaluate(() => ({
      session: window.ark.summary().session.id,
      project: window.ark.summary().project,
    }));
    await page.evaluate(() => {
      const original = window.ark.windowCall.bind(window.ark);
      window.__projectTerminalCalls = [];
      window.ark.windowCall = (method, params) => {
        window.__projectTerminalCalls.push({ method, params });
        return original(method, params);
      };
    });
    await page.locator("#session-title .identity-title-btn").click();
    await page.locator('#pane .identity-row[data-row="folder"]').click();
    assert.equal(await page.getByRole("menuitem", { name: "Open Terminal" }).count(), 0);
    await page.keyboard.press("Escape");
    await page.locator("#session-title .identity-title-btn").click();
    assert.equal(await page.locator('[data-view="project-terminal"]').count(), 0);
    await page.evaluate(() => window.ark.openPanel("terminal"));
    const view = page.locator(".wb-terminal");
    await view.waitFor();
    await view.locator(".xterm-helper-textarea").waitFor();
    assert.equal(await page.evaluate(() => window.ark.summary().session.id), before.session);
    const calls = await page.evaluate(() => window.__projectTerminalCalls);
    const opened = calls.find((call) => call.method === "project_terminal_open");
    assert.equal(opened.params.project, before.project.id);
    assert.equal(opened.params.place, "");
    for (const forbidden of ["open_project", "open_session", "new_session", "transcript", "send"]) {
      assert.ok(!calls.some((call) => call.method === forbidden), `${forbidden} must not run`);
    }
    assert.match(await page.locator(".pane-tab[aria-selected='true']").getAttribute("title"), new RegExp(`Terminal · ${before.project.name}`));
    await page.evaluate(() => window.ark.openPanel("terminal"));
    assert.equal(await page.locator(".wb-terminal").count(), 1, "one Terminal pane per project");
    // A project panel reports its focus to the chat the window shows.
    const focused = [];
    page.on("request", (r) => {
      const body = r.url().endsWith("/rpc") ? r.postData() || "" : "";
      if (body.includes('"kind":"focus"')) focused.push(JSON.parse(body).params.ref.location.session);
    });
    await page.evaluate(() => window.ark.reportFocus());
    await new Promise((r) => setTimeout(r, 300));
    assert.deepEqual(focused, [before.session]);

    const textarea = view.locator(".xterm-helper-textarea");
    const answer = view.locator(".xterm-rows", { hasText: "CHATLESS_42" });
    for (let i = 0; ; i++) {
      await textarea.type("echo CHATLESS_$((40+2))\n");
      try {
        await answer.waitFor({ timeout: 5000 });
        break;
      } catch (e) {
        if (i === 3) throw e;
      }
    }
    await page.setViewportSize({ width: 390, height: 760 });
    // The layout settles over a few frames after a resize; a lasting overflow still fails here.
    await page.waitForFunction(() => document.documentElement.scrollWidth <= innerWidth, null, { timeout: 2000 });
    await shot(page, "project-terminal-narrow");

    await page.evaluate(() => {
      window.ark.closePanel("terminal");
      window.__projectTerminalCalls = [];
      window.ark.openPanel("terminal", { place: "Missing computer" });
    });
    await page.waitForFunction(() => window.__projectTerminalCalls.some((call) => call.method === "project_terminal_open"));
    const remoteCalls = await page.evaluate(() => window.__projectTerminalCalls.filter((call) => call.method === "project_terminal_open"));
    assert.deepEqual(remoteCalls.map((call) => call.params.place), ["Missing computer"], "a failed remote open must not fall back locally");

    await page.evaluate(() => window.ark.addProject({ name: "Terminal disposal check" }));
    await page.waitForFunction((id) => window.ark.summary().project.id !== id, before.project.id);
    await page.waitForFunction(() => !document.querySelector(".wb-terminal"));
    assert.equal(await page.locator(".wb-terminal").count(), 0, "switching projects disposes the old Terminal pane");
  },

  // Narration written just before a tool call keeps its last chunk, and the answer shows once.
  // An app's conversation drawn with ark.chatView is the chat: the same turn the chat drew
  // comes out with the same elements and the same computed styles, and its composer has none
  // of the chat's own controls (ADR 0076).
  async "chat-view"(page) {
    await finished(page, () => page.locator("#input").fill("What do the notes say?").then(() => page.keyboard.press("Enter")));
    const result = await page.evaluate(async () => {
      const ark = window.ark;
      const read = await ark.call("chat_read", { session: ark.summary().session.id, limit: 5 });
      const turns = read.transcript.map((t) => ({ ...t, key: String(t.index) }));
      const sent = [];
      let view;
      ark.panel({ id: "parity", title: "Parity", fill: true, render(el) { view = ark.chatView(el, { submit: (text) => sent.push(text) }); view.render(turns); } });
      ark.openPanel("parity");
      await new Promise((ok) => setTimeout(ok, 400));
      document.activeElement?.blur();
      await new Promise((ok) => setTimeout(ok, 300));
      const main = document.querySelector("main");
      const pane = document.querySelector(".chat-view");
      const shape = (root) => [...root.querySelector(".turn .agent").children].map((el) => el.className.replace(/\s+/g, " ").trim());
      const props = ["font-family", "font-size", "line-height", "font-weight", "letter-spacing", "color", "background-color", "padding", "border-radius", "max-width", "box-shadow"];
      const style = (el) => el && Object.fromEntries(props.map((p) => [p, getComputedStyle(el).getPropertyValue(p)]));
      const drift = {};
      for (const sel of [".turn .bubble", ".prose.answer", ".prose pre.md-code", ".prose code", ".work-head", ".act", ".turn-foot", ".composer", ".composer textarea", ".composer .send"]) {
        const a = style(main.querySelector(sel)), b = style(pane.querySelector(sel));
        if (!a || !b) { drift[sel] = `missing in ${a ? "view" : "chat"}`; continue; }
        const d = props.filter((p) => a[p] !== b[p]).map((p) => `${p}: ${a[p]} / ${b[p]}`);
        if (d.length) drift[sel] = d;
      }
      const before = pane.querySelector(".turn");
      view.render(turns);
      const kept = pane.querySelector(".turn") === before;
      view.render([...turns, { key: "run", input: "Keep going", note: "From planner", activity: [{ kind: "tool", label: "Reading notes", call: "x", action: "notes.read" }], working: { label: "Working", since: Date.now() - 3000 } }]);
      await new Promise((ok) => setTimeout(ok, 700));
      const run = [...pane.querySelectorAll(".turn")].pop();
      const input = pane.querySelector("textarea");
      input.focus();
      input.value = "Next step";
      input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
      const chatShape = shape(main), viewShape = shape(pane);
      // The states a run can be in, and a composer that cannot take a message now.
      view.reset();
      const many = Array.from({ length: 12 }, (_, i) => ({ key: `t${i}`, input: `Task ${i}`, activity: [], answer: `Answer ${i}\n\n${"Line. ".repeat(60)}` }));
      view.render([...many,
        { key: "failed", input: "Fail", activity: [], unfinished: "Provider unavailable" },
        { key: "cancelled", input: "Stop", activity: [], cancelled: true },
        { key: "waiting", input: "Wait", activity: [], status: "Paused" }]);
      const stored = pane.querySelector(".turn").classList.contains("stored");
      const notices = [...pane.querySelectorAll(".notice")].map((n) => `${n.className}: ${n.textContent}`);
      view.setComposer({ placeholder: "Writer is paused", disabled: true });
      view.actions.append(Object.assign(document.createElement("button"), { className: "btn primary", textContent: "Resume" }));
      const refused = { placeholder: input.placeholder, disabled: input.disabled, send: getComputedStyle(pane.querySelector(".composer .send")).display };
      // Scrolled up, a turn drawn again keeps its place. The draw ends at the bottom in a frame;
      // the page learns that position from the scroll event of the frame after, and only then
      // does going up read as the person leaving the bottom.
      const scroller = pane.querySelector(".scroller");
      for (let frame = 0; frame < 2; frame++) await new Promise((ok) => requestAnimationFrame(ok));
      // WebKit keeps a place by itself (scroll anchoring); older web views do not. The view's
      // own anchoring is what is checked.
      scroller.style.overflowAnchor = "none";
      const target = pane.querySelectorAll(".turn")[3];
      scroller.scrollTop = target.offsetTop + 20;
      scroller.dispatchEvent(new Event("scroll"));
      const offset = target.offsetTop - scroller.scrollTop;
      many[2] = { ...many[2], answer: `${many[2].answer}\n\n${"Grown above. ".repeat(80)}` };
      many[3] = { ...many[3], answer: `${many[3].answer}\n\nMore.` };
      view.render([...many]);
      const again = pane.querySelectorAll(".turn")[3];
      const anchored = again === target && again.textContent.includes("More.") && Math.abs(again.offsetTop - scroller.scrollTop - offset) <= 1;
      return {
        stored, notices, refused, anchored,
        same: JSON.stringify(chatShape) === JSON.stringify(viewShape), chat: chatShape, view: viewShape, drift, kept,
        note: run.querySelector(".user-note")?.textContent, open: run.querySelector(".work")?.dataset.open,
        elapsed: run.querySelector(".working-line .elapsed")?.textContent, inspectable: !!run.querySelector(".act.inspectable"),
        controls: [...pane.querySelectorAll(".composer .model-chip, .composer .attach")].length,
        sent,
      };
    });
    assert.ok(result.same, `chat ${JSON.stringify(result.chat)} view ${JSON.stringify(result.view)}`);
    assert.deepEqual(result.drift, {});
    assert.equal(result.kept, true, "an unchanged turn is not drawn again");
    assert.equal(result.note, "From planner");
    assert.equal(result.open, "false", "work still going: the working line says what runs, its steps stay folded");
    assert.match(result.elapsed, /^\d+s$/, "elapsed time without an Esc hint");
    assert.equal(result.inspectable, false);
    assert.equal(result.controls, 0);
    assert.deepEqual(result.sent, ["Next step"]);
    assert.equal(result.stored, true, "after reset, turns do not rise in");
    assert.deepEqual(result.notices, ["notice tone-error: Provider unavailable", "notice tone-muted: Stopped.", "notice tone-muted: Paused"]);
    assert.deepEqual(result.refused, { placeholder: "Writer is paused", disabled: true, send: "none" });
    assert.equal(result.anchored, true, "a turn in view that changed is the node it was, in its place");
    await shot(page, "chat-view");
  },

  async stream(page) {
    await finished(page, () => page.locator("#input").fill("What do the notes say?").then(() => page.keyboard.press("Enter")));
    const live = await shape(page);
    assert.deepEqual(live, [
      "text: Reading the notes now.",
      "answer: The notes mention a locket.",
      "worked",
    ]);
    // A finished turn shows its answer, not its steps: no line for work that went right.
    assert.equal(await page.locator(".turn .work").first().isVisible(), false);
    assert.equal(await page.getByText(/more step/).count(), 0);
  },

  // A model call that breaks off after some text is tried again: its text leaves the page, the
  // retry's shows once, and the turn replays as it was shown (ADR 0049).
  async withdrawn(page) {
    await finished(page, () => page.locator("#input").fill("What do the notes say?").then(() => page.keyboard.press("Enter")));
    const live = await shape(page);
    const all = live.join("\n");
    assert.ok(!all.includes("then I wi"), all);
    assert.equal(live.filter((s) => s === "text: Reading the notes now.").length, 1, all);
    assert.equal(live.filter((s) => s.startsWith("answer: ")).length, 1, all);
    // The retry is a quiet step (ADR 0131): kept in the page, no line of its own.
    assert.equal(await page.locator('.turn .act[data-label*="retrying" i]').count() > 0, true, all);
    assert.ok(!all.includes("retrying"), all);
    await page.reload();
    await page.locator(".turn.stored").first().waitFor();
    assert.deepEqual(await shape(page), live);
  },

  // A provider can stream whitespace after a false success claim. The trusted external-effect
  // guard withdraws the whole streamed claim before showing the unconfirmed result.
  async "guarded-effect"(page) {
    await finished(page, () => page.locator("#input").fill("Send the test message.").then(() => page.keyboard.press("Enter")));
    const live = await shape(page);
    const all = live.join("\n");
    assert.ok(!all.includes("The message was sent."), all);
    assert.equal(live.filter((s) => s.startsWith("answer: ")).length, 1, all);
    assert.ok(all.includes("could not confirm"), all);
  },

  // A reply the model could not use is taken back and redone: one quiet row, no failure, the
  // answer once (ADR 0050).
  async repair(page) {
    await finished(page, () => page.locator("#input").fill("What do the notes say?").then(() => page.keyboard.press("Enter")));
    const live = await shape(page);
    const all = live.join("\n");
    assert.ok(!all.includes("Writing the edit now."), all);
    assert.equal(live.filter((s) => s.startsWith("answer: ")).length, 1, all);
    const text = await page.locator(".turn").last().innerText();
    // The redo is a quiet step (ADR 0131): kept in the page, not shown.
    assert.equal(await page.locator('.turn .act[data-label*="Redoing its last step"]').count(), 1);
    assert.ok(!/not JSON|malformed|retrying|Redoing/i.test(text), text);
    await shot(page, "repair");
  },

  // One it never gets right ends the turn in plain words, with no runtime terms, and Continue.
  async unusable(page) {
    await finished(page, () => page.locator("#input").fill("What do the notes say?").then(() => page.keyboard.press("Enter")));
    const text = await page.locator(".turn").last().innerText();
    assert.ok(text.includes("The model's reply could not be used."), text);
    assert.ok(!/not JSON|malformed|provider|column 1573/i.test(text), text);
    assert.equal((await page.locator(".turn .resume").innerText()).trim(), "Continue");
    await shot(page, "unusable");
    await page.reload();
    await page.locator(".turn.stored").first().waitFor();
    const stored = await page.locator(".turn").last().innerText();
    assert.ok(stored.includes("The model's reply could not be used."), stored);
    assert.ok(!/not JSON|malformed|column 1573/i.test(stored), stored);
  },

  // A chat opens at its newest message, also after the person read it from the top. Away from
  // the end, a round arrow over the composer goes back to it.
  async "scroll-end"(page) {
    for (const ask of ["First question.", "Second question.", "Third question.", "Fourth question."]) {
      await finished(page, () => page.locator("#input").fill(ask).then(() => page.keyboard.press("Enter")));
    }
    const scroller = page.locator("#scroller");
    const gap = () => scroller.evaluate((s) => s.scrollHeight - s.scrollTop - s.clientHeight);
    const arrow = page.locator(".chat-surface.primary .jump-end");
    assert.ok(await scroller.evaluate((s) => s.scrollHeight > s.clientHeight * 2), "long enough to scroll");
    // The page follows the last answer a frame or more after the turn ends.
    const settled = () => page.waitForFunction(() => { const s = document.querySelector("#scroller"); return s.scrollHeight - s.scrollTop - s.clientHeight < 4; }, null, { timeout: 2000 });
    await settled();
    // Content that shrinks and grows again (a step closes, an answer is drawn) moves the thread by
    // itself: that is not the person going up, and the end stays in view.
    await scroller.evaluate(async (s) => {
      const turn = s.querySelector(".turn");
      // WebKit's own scroll anchoring would hide the move; older web views have none.
      s.style.overflowAnchor = "none";
      const before = s.scrollTop;
      turn.style.display = "none";
      if (s.scrollTop >= before) throw new Error("the thread did not move");
      turn.style.display = "";
      const more = document.createElement("div");
      more.style.height = "200px";
      turn.parentElement.append(more);
      for (let frame = 0; frame < 3; frame++) await new Promise((ok) => requestAnimationFrame(ok));
    });
    await settled();
    // A key that goes up while the answer grows is the person: the end lets go.
    const away = await scroller.evaluate(async (s) => {
      document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "PageUp", bubbles: true }));
      s.scrollTop -= 300;
      const more = document.createElement("div");
      more.style.height = "200px";
      s.querySelector(".turn").parentElement.append(more);
      for (let frame = 0; frame < 3; frame++) await new Promise((ok) => requestAnimationFrame(ok));
      s.style.overflowAnchor = "";
      return s.scrollHeight - s.scrollTop - s.clientHeight;
    });
    assert.ok(away > 400, `a key up lets go of the end: gap ${away}`);
    // Read from the top, then open the chat again.
    await scroller.hover();
    await page.mouse.wheel(0, -100000);
    await page.waitForFunction(() => document.querySelector("#scroller").scrollTop === 0);
    await page.waitForTimeout(200);
    await page.reload();
    await page.locator(".turn.stored").first().waitFor();
    await page.waitForTimeout(400);
    assert.ok(await gap() < 4, `opens at the newest message: gap ${await gap()}`);
    assert.equal(await page.locator("#input").inputValue(), "", "a sent message does not come back as a draft");
    assert.equal(await arrow.isVisible(), false);
    await shot(page, "scroll-end-open");
    await scroller.hover();
    await page.mouse.wheel(0, -900);
    await arrow.waitFor({ state: "visible" });
    await page.waitForTimeout(250);
    const box = await arrow.boundingBox();
    const dock = await page.locator("#composer").boundingBox();
    assert.ok(box.y + box.height < dock.y, "above the composer");
    await shot(page, "scroll-end-arrow");
    await page.emulateMedia({ colorScheme: "dark" });
    await page.waitForTimeout(250);
    await shot(page, "scroll-end-arrow-dark");
    await arrow.click();
    await page.waitForFunction(() => { const s = document.querySelector("#scroller"); return s.scrollHeight - s.scrollTop - s.clientHeight < 4; });
    await arrow.waitFor({ state: "hidden" });
    // A chat opened again starts at its newest message.
    await page.emulateMedia({ colorScheme: "light" });
    const a = await page.evaluate(() => window.ark.summary().session.id);
    await page.evaluate(() => window.ark.newSession());
    await page.waitForFunction((a) => window.ark.summary().session.id !== a, a);
    await page.evaluate((id) => window.ark.shown(id), await page.evaluate(() => window.ark.summary().session.id));
    await page.evaluate((id) => window.ark.openSession(id), a);
    await page.waitForFunction((a) => window.ark.summary().session.id === a, a);
    await page.evaluate((id) => window.ark.shown(id), a);
    await page.locator(".turn.stored").first().waitFor();
    await page.waitForTimeout(300);
    assert.ok(await gap() < 4, `opened again at the newest message: gap ${await gap()}`);
    await scroller.hover();
    await page.mouse.wheel(0, -700);
    await arrow.waitFor({ state: "visible" });
  },

  // A row that arrives after the streamed answer (a failed self-check) does not make the page
  // draw the answer a second time.
  async selfcheck(page) {
    // Long enough (over 14 words) that the runtime does not treat it as a trivial question.
    const ask = "Go through all of the notes carefully and tell me every object that they mention, in the order it appears.";
    await finished(page, () => page.locator("#input").fill(ask).then(() => page.keyboard.press("Enter")));
    const live = await shape(page);
    assert.equal(live.filter((s) => s.startsWith("answer: ")).length, 1, live.join("\n"));
    assert.ok(!live.some((s) => s.startsWith("work: ")), `a self-check note is no step line: ${live.join("\n")}`);
    const agent = await page.locator(".turn .agent").last().innerText();
    assert.equal(agent.split("a locket").length - 1, 1, agent);
  },

  // A stopped turn says so once, and replays as it was shown live.
  async cancel(page) {
    await finished(page, async () => {
      await page.locator("#input").fill("What do the notes say?");
      await page.keyboard.press("Enter");
      await page.locator(".prose.streaming").waitFor();
      await page.keyboard.press("Escape");
    });
    const live = await shape(page);
    assert.equal(live.filter((s) => s.includes("Stopped")).length, 1, live.join("\n"));
    await page.reload();
    await page.locator(".turn.stored").first().waitFor();
    assert.deepEqual(await shape(page), live);
  },

  // A turn a crash cut short (ADR 0048): reopened, it shows what it did, says it was
  // interrupted, and offers one Continue on the chat's last turn. Continue is the person's next
  // message; once it is sent the offer is gone.
  async interrupted(page) {
    const chat = await page.evaluate(() => window.ark.call("sessions", { general: true }).then((chats) => chats.find((c) => c.title.includes("Read the notes, then summarize them"))?.id));
    assert.ok(chat, "the interrupted chat is listed");
    await page.evaluate((id) => window.ark.openSession(id), chat);
    const resume = page.locator(".turn .resume");
    await resume.waitFor();
    assert.equal(await resume.count(), 1);
    assert.equal((await resume.innerText()).trim(), "Continue");
    const notice = await page.locator(".turn .notice").last().innerText();
    assert.equal(notice.trim(), "Interrupted before it finished.");
    assert.equal(await page.locator(".turn .tone-error").count(), 0, "not shown as a failure");
    assert.equal(await page.locator('.turn .act[data-status="ok"]').count(), 1, "the read is done");
    assert.equal(await page.locator(".turn .turn-foot").count(), 0, "no counts for a turn that kept none");
    await finished(page, () => resume.click());
    assert.equal(await page.locator(".turn .resume").count(), 0);
    const turns = page.locator(".turn");
    assert.equal(await turns.count(), 2);
    assert.match(await turns.last().innerText(), /Continue[\s\S]*Picked up where it stopped/);
  },

  // A narrow window folds the sidebar into a drawer the reveal button opens; it closes on a
  // pick, and the width never scrolls sideways.
  async narrow(page) {
    const wide = () => page.evaluate(() => {
      const sidebar = document.querySelector(".sidebar");
      const main = document.querySelector(".main");
      const style = getComputedStyle(sidebar);
      const panel = document.querySelector(".side-panel");
      return {
        sidebarWidth: Math.round(sidebar.getBoundingClientRect().width),
        sidebarPadding: Math.round(parseFloat(style.paddingLeft)),
        railWidth: Math.round(document.querySelector(".rail").getBoundingClientRect().width),
        panelPadding: Math.round(parseFloat(getComputedStyle(panel).paddingLeft)),
        panelShown: panel.checkVisibility({ visibilityProperty: true }),
        mainLeft: Math.round(main.getBoundingClientRect().left),
        hscroll: document.documentElement.scrollWidth > innerWidth,
      };
    });
    // The sidebar is the rail (52) and the list beside it (272).
    assert.deepEqual(await wide(), { sidebarWidth: 324, sidebarPadding: 0, railWidth: 52, panelPadding: 10, panelShown: true, mainLeft: 324, hscroll: false });
    assert.equal(await page.locator(".destinations, #toggle-sidebar").count(), 0, "no hide button");
    await page.keyboard.press(process.platform === "darwin" ? "Meta+b" : "Control+b");
    await page.waitForTimeout(350);
    assert.deepEqual(await wide(), { sidebarWidth: 52, sidebarPadding: 0, railWidth: 52, panelPadding: 10, panelShown: false, mainLeft: 52, hscroll: false });
    assert.ok(await page.locator("#reveal-sidebar").isVisible(), "the title bar shows it again");

    await page.setViewportSize({ width: 720, height: 800 });
    // Wait for the layout to switch rather than a fixed time (flaky on a busy machine).
    await page.waitForFunction(() => document.getElementById("app").dataset.compact === "true");
    const state = () => page.evaluate(() => ({
      compact: document.getElementById("app").dataset.compact,
      drawer: document.getElementById("app").dataset.drawer || "",
      sidebarLeft: Math.round(document.querySelector(".sidebar").getBoundingClientRect().left),
      sidebarWidth: Math.round(document.querySelector(".sidebar").getBoundingClientRect().width),
      sidebarPadding: Math.round(parseFloat(getComputedStyle(document.querySelector(".sidebar")).paddingLeft)),
      railWidth: Math.round(document.querySelector(".rail").getBoundingClientRect().width),
      panelPadding: Math.round(parseFloat(getComputedStyle(document.querySelector(".side-panel")).paddingLeft)),
      mainBottom: Math.round(document.querySelector(".main").getBoundingClientRect().bottom),
      hscroll: document.documentElement.scrollWidth > innerWidth,
    }));
    assert.equal((await state()).compact, "true");
    assert.ok(await page.locator("#reveal-sidebar").isVisible(), "the sidebar can be reached");
    await page.click("#reveal-sidebar");
    await page.waitForTimeout(350);
    const open = await state();
    assert.deepEqual(open, { compact: "true", drawer: "open", sidebarLeft: 0, sidebarWidth: 324, sidebarPadding: 0, railWidth: 52, panelPadding: 10, mainBottom: 800, hscroll: false });
    for (const button of await page.locator("#search-chats, #new-agent").all()) {
      const box = await button.boundingBox();
      assert.ok(box.width >= 32 && box.height >= 32, JSON.stringify(box));
    }
    await page.click("#new-agent");
    await page.waitForTimeout(350);
    const closed = await state();
    assert.equal(closed.drawer, "closed");
    assert.ok(closed.sidebarLeft < 0, JSON.stringify(closed));
    await page.setViewportSize({ width: 1200, height: 800 });
    await page.waitForTimeout(100);
    const restored = await state();
    assert.equal(restored.compact, "false");
    assert.equal(restored.drawer, "");
    assert.equal(restored.sidebarLeft, 0);
    assert.equal(restored.sidebarWidth, 52);
    assert.equal(restored.sidebarPadding, 0);
    assert.equal(restored.railWidth, 52);
    assert.equal(restored.panelPadding, 10);
    assert.equal(restored.hscroll, false);
  },

  // The model chip names the model only. Its menu groups models by backend: a signed-in
  // subscription offers its models, a missing one shows the command that fixes it.
  async models(page) {
    const chip = page.locator("#model-chip");
    assert.ok(!(await chip.textContent()).includes("single tier"), await chip.textContent());
    await openModelMenu(page);
    await page.waitForSelector(".model-group .model-name");
    const menu = await page.locator(".popover").textContent();
    assert.ok(!menu.includes("Model for the next turn"), menu);
    const claude = page.locator(".model-group", { hasText: "Claude subscription" });
    assert.equal(await claude.locator(".model-dot").getAttribute("data-ok"), "true");
    const codex = page.locator(".model-group", { hasText: "ChatGPT subscription" });
    assert.equal(await codex.locator(".model-dot").getAttribute("data-ok"), "false");
    assert.ok((await codex.locator(".model-fix code").textContent()).includes("npm install"));
    const opencode = page.locator(".model-group", { hasText: "OpenCode" });
    assert.equal(await opencode.locator(".model-dot").getAttribute("data-ok"), "false");
    assert.equal(await opencode.locator(".model-fix code").textContent(), "opencode auth login");
    // A click applies the model with its default level (ADR 0144); the level is a second step.
    await claude.locator(".model-item", { hasText: "Opus" }).click();
    await page.waitForFunction(() => document.getElementById("model-chip").textContent === "claude opus");
    await openModelMenu(page);
    await page.locator(".models-pop .model-group", { hasText: "Claude subscription" }).getByRole("button", { name: "Opus reasoning level" }).first().click();
    await page.locator(".models-pop .model-item", { hasText: "Medium" }).click();
    await page.waitForFunction(() => document.getElementById("model-chip").textContent === "claude opus@medium");
  },

  // A message sent mid-turn waits above the composer, joins the thread where the agent read
  // it, and a reload replays the turn exactly as it was shown live.
  async steer(page) {
    await finished(page, async () => {
      await page.locator("#input").fill("What do the notes say?");
      await page.keyboard.press("Enter");
      await page.locator(".prose.streaming").first().waitFor();
      await page.locator("#input").fill("Also check for a key.");
      await page.keyboard.press("Enter");
      await page.locator(".queued.steer").waitFor();
      assert.equal(await page.locator(".queued.steer .queued-k").innerText(), "Sending");
      // ⌘↩ queues for after the turn instead; removing it keeps the thread as it was.
      await page.locator("#input").fill("Later, please.");
      await page.keyboard.press("Meta+Enter");
      const later = page.locator(".queued:not(.steer)");
      await later.waitFor();
      assert.equal(await later.locator(".queued-k").innerText(), "Queued");
      await later.locator("button[title=Remove]").click();
      assert.equal(await later.count(), 0);
      // Streaming continues in one piece while the message waits.
      assert.equal(await page.locator(".turn .agent .steered").count(), 0);
    });
    const live = await shape(page);
    assert.equal(await page.locator(".queued.steer").count(), 0, "the pending steer was cleared");
    const at = (prefix) => live.findIndex((s) => s.startsWith(prefix));
    assert.ok(at("text: Reading the notes first") === 0, live.join("\n"));
    assert.ok(at("steer: Also check for a key.") > 0, live.join("\n"));
    assert.ok(at("answer: ") > at("steer: "), live.join("\n"));
    assert.equal(live.filter((s) => s.startsWith("answer: ")).length, 1, live.join("\n"));

    await page.reload();
    await page.locator(".turn.stored").first().waitFor();
    const stored = await shape(page);
    assert.deepEqual(stored, live);
  },

  // A window that reloads in the middle of a turn rebuilds the turn from its events so far and
  // then follows it: the narration shows once and whole, the answer once.
  async rejoin(page) {
    await page.locator("#input").fill("What do the notes say?");
    await page.keyboard.press("Enter");
    await page.waitForTimeout(900);
    await page.reload();
    await page.locator("#input").waitFor();
    await page.locator(".answer", { hasText: "The notes mention a locket." }).waitFor({ timeout: 20000 });
    await page.waitForTimeout(250);
    const after = await shape(page);
    assert.deepEqual(after, [
      `text: ${NARRATION}`,
      "answer: The notes mention a locket.",
      "worked",
    ]);
    assert.equal(await page.locator(".turn").count(), 1, "one turn, not a copy");
  },

  // A stream that keeps failing: reconnects back off (1 s doubling to 30 s), stop after ten,
  // and say so with a way to try again.
  async backoff(page) {
    await page.waitForFunction(() => window.__es.opened >= 11, null, { timeout: 10000 });
    await page.waitForTimeout(200);
    const { opened, delays } = await page.evaluate(() => window.__es);
    assert.equal(opened, 11, "the first try and ten reconnects");
    assert.equal(delays.length, 10, delays.join(","));
    delays.forEach((d, i) => {
      const cap = Math.min(30000, 1000 * 2 ** i);
      assert.ok(d >= cap / 2 && d <= cap, `delay ${i} = ${d}, cap ${cap}`);
    });
    const toast = page.locator("#toast");
    assert.match(await toast.innerText(), /Disconnected/);
    await toast.locator("button", { hasText: "Retry" }).click();
    await page.waitForFunction(() => window.__es.opened >= 12, null, { timeout: 5000 });
  },
};

// An app view marked `nav` is a tab in the top bar: it replaces the conversation, and the "Chat"
// tab gives it back. An orchestrated agent's question waits in the tray outside any turn, and
// esc does not deny it.
async function agents(page) {
  await page.evaluate(() => window.ark.view({ id: "board", title: "Board", nav: true, render: (el) => el.append("the board") }));
  const tab = page.locator('#sidebar-views [data-view="board"]');
  await tab.click();
  assert.equal(await page.locator("#stage").isVisible(), true);
  assert.equal(await page.locator("#scroller").isVisible(), false);
  // The tab names the view, so the title names the project.
  const project = await page.evaluate(async () => (await window.ark.call("projects")).find((p) => p.current).name);
  assert.equal(await page.locator("#session-title").innerText(), project);
  assert.equal(await tab.getAttribute("aria-current"), "page");

  const done = page.evaluate(() => new Promise((ok) => window.ark.on("ark:orch", (m) => m.event.type === "task_finished" && ok(m.event.state))));
  await page.evaluate(async () => {
    await window.ark.call("spawn_agent", { spec: { name: "scribe", tools: ["notes.*"] } });
    // A chat set to ask before every change (a new chat is Auto, ADR 0107 and 0123).
    const { conversation } = await window.ark.call("agent_conversation_start", { agent: "scribe" });
    await window.ark.call("chat_execution_mode", { session: conversation, mode: "manual", revision: 0 });
    await window.ark.call("submit_task", { agent: "scribe", task: { objective: "save the notes", thread: conversation } });
  });
  const card = page.locator(".asks .approval");
  await card.waitFor();
  assert.match(await card.innerText(), /scribe wants to:/);
  await page.keyboard.press("Escape");
  await page.waitForTimeout(200);
  assert.equal(await card.isVisible(), true, "esc leaves an agent's question alone");
  await card.locator('button[data-decision="allow_once"]').click();
  assert.equal(await done, "done");
  await card.waitFor({ state: "detached" });

  await page.evaluate(() => window.ark.showConversation());
  assert.equal(await page.locator("#stage").isVisible(), false);
  assert.equal(await page.locator("#scroller").isVisible(), true);
  assert.equal(await tab.getAttribute("aria-current"), null);
}
scenarios.agents = agents;

/// An app's conversation of one agent, drawn with `ark.chatView` as an app does: one chat of the
/// agent, set to ask before every change. `probe` is the window's handle on it.
async function mountAgentChat(page, spec) {
  await page.evaluate(async (spec) => {
    const ark = window.ark;
    const probe = (window.probe = { stops: 0 });
    const streams = new Map();
    const approvals = new Map(ark.approvals().map((m) => [m.id, m]));
    let turns = [];
    let view;
    const paint = () => {
      view.render(turns.map((t) => ({ ...t, streaming: t.live ? streams.get(t.key) || "" : "", approvals: [...approvals.values()].filter((m) => m.request?.task === t.key) })));
      view.setComposer({ running: turns.some((t) => t.live) });
    };
    let busy = null;
    const draw = async () => {
      if (busy) return busy.then(draw);
      busy = (async () => {
        const graph = await ark.call("graph");
        const mine = graph.tasks.filter((t) => t.owner === spec.name).sort((a, b) => a.created_ms - b.created_ms);
        const next = [];
        for (const t of mine) {
          const { feed } = await ark.call("task", { task: t.task });
          const turn = { key: t.task, input: t.objective, activity: feed.filter((m) => m.activity).map((m) => m.activity) };
          turn.live = t.state === "running" || t.state === "waiting";
          if (turn.live) turn.working = { label: "Working", since: t.started_ms || t.created_ms };
          else if (t.state === "done") turn.answer = t.result;
          else if (t.state === "cancelled") turn.cancelled = true;
          next.push(turn);
        }
        turns = next;
        paint();
      })();
      await busy;
      busy = null;
    };
    probe.draw = draw;
    // The live turn drawn again as a new view (a step came, say), its question still waiting.
    probe.redraw = () => {
      turns = turns.map((t) => (t.live ? { ...t, working: { ...t.working, since: t.working.since - 1 } } : t));
      paint();
    };
    ark.on("ark:orch_text", (m) => {
      streams.set(m.task, (streams.get(m.task) || "") + m.text);
      paint();
    });
    ark.on("ark:orch", (m) => {
      if (m.event?.type === "agent" && m.event.event?.type === "tool_call") streams.delete(m.event.task);
      draw();
    });
    ark.on("ark:approval", (m) => { approvals.set(m.id, m); paint(); });
    ark.on("ark:approval_closed", (m) => { approvals.delete(m.id); paint(); });
    ark.panel({ id: "agent-chat", title: spec.name, fill: true, render(el) {
      view = ark.chatView(el, {
        submit: (text) => ark.call("submit_task", { agent: spec.name, task: { objective: text, thread: probe.chat } }),
        stop: () => {
          probe.stops++;
          const t = turns.find((x) => x.live);
          if (t) ark.call("cancel_task", { task: t.key });
        },
        call: (key, id) => ark.call("task_call", { task: key, call: id }),
      });
      probe.view = view;
    } });
    ark.openPanel("agent-chat");
    await ark.call("spawn_agent", { spec });
    // A chat set to ask before every change (a new chat is Auto, ADR 0107 and 0123).
    probe.chat = (await ark.call("agent_conversation_start", { agent: spec.name })).conversation;
    await ark.call("chat_execution_mode", { session: probe.chat, mode: "manual", revision: 0 });
  }, spec);
}

// An app draws an agent's tasks with the chat's view, the way an app projects its runs (ADR
// 0076), and the view behaves as the chat: streamed text grows in place, the agent's question
// shows once, in its turn (the tray keeps none that a view shows), a tool row opens on
// `task_call`, a turn drawn from `task`'s feed keeps its work block, and Stop cancels the
// running task.
async function agentChat(page) {
  await mountAgentChat(page, { name: "scribe", tools: ["notes.*"] });
  const pane = page.locator(".chat-view");
  await pane.locator("textarea").fill("Save the notes");
  await pane.locator("textarea").press("Enter");

  // The agent's question shows in its turn, and only there: one question, one card.
  const card = pane.locator(".turn .agent > .approval");
  await card.waitFor();
  const id = await card.getAttribute("data-id");
  assert.match(await card.innerText(), /scribe wants to:/);
  await page.waitForTimeout(300);
  assert.equal(await page.locator(`.approval[data-id="${id}"]`).count(), 1, "one card for the question");
  assert.equal(await page.locator(`#asks .approval[data-id="${id}"]`).count(), 0, "the tray does not repeat what the view shows");
  await shot(page, "agent-chat-approval");
  await card.locator('button[data-decision="allow_once"]').click();
  await page.locator(`.approval[data-id="${id}"]`).first().waitFor({ state: "detached" });
  assert.equal(await page.locator(`.approval[data-id="${id}"]`).count(), 0, "answered in the view, the card goes");

  // The answer streams, and the work block above it is not drawn again per chunk.
  await page.waitForFunction(() => document.querySelector(".chat-view .turn .prose.streaming")?.textContent.includes("Saved."));
  const kept = await page.evaluate(async () => {
    const work = document.querySelector(".chat-view .turn .work");
    const text = document.querySelector(".chat-view .turn .prose.streaming");
    const before = text.textContent.length;
    await new Promise((ok) => setTimeout(ok, 400));
    const now = document.querySelector(".chat-view .turn .prose.streaming");
    return { work: work === document.querySelector(".chat-view .turn .work"), text: text === now, grew: (now?.textContent.length || 0) > before };
  });
  assert.deepEqual(kept, { work: true, text: true, grew: true });
  await pane.locator(".turn .prose.answer").waitFor();

  // Drawn afresh from `task`, the finished task keeps its work block; a tool row opens on its call.
  await page.evaluate(async () => { window.probe.view.reset(); await window.probe.draw(); });
  // Its steps are folded and out of sight; an app's inspector still loads a row's call (the
  // person reaches it from a step that went wrong). Open the block as a carried row does.
  const work = pane.locator(".turn .work").first();
  assert.equal(await work.isVisible(), false, "a finished block with no problem is not shown");
  await work.evaluate((el) => { el.dataset.open = "true"; });
  const row = work.locator(".act.inspectable").first();
  await row.locator(".act-line").click();
  const detail = row.locator(".act-more .call-body");
  await detail.waitFor();
  await detail.locator("summary", { hasText: "Details" }).click();
  await page.waitForFunction(() => {
    const row = document.querySelector(".chat-view .turn .work .act.inspectable");
    const text = row?.querySelector(".act-more .call-body")?.innerText || "";
    return row?.dataset.expanded === "true" && text.includes("notes.save")
      && text.includes("Arguments") && text.includes('"title": "Notes"');
  });
  const shown = await detail.innerText();
  assert.match(shown, /notes\.save/);
  assert.match(shown, /Arguments/);
  assert.match(shown, /"title": "Notes"/);
  await shot(page, "agent-chat-call");

  // Answered in its one card, the question is gone.
  await pane.locator("textarea").fill("Write a long answer");
  await pane.locator("textarea").press("Enter");
  const again = pane.locator(".turn:last-child .agent > .approval");
  await again.waitFor();
  const second = await again.getAttribute("data-id");
  await again.locator('button[data-decision="allow_once"]').click();
  await page.locator(`.approval[data-id="${second}"]`).first().waitFor({ state: "detached" });
  assert.equal(await page.locator(`.approval[data-id="${second}"]`).count(), 0, "answered in its card, nothing is left");

  // While a task runs and nothing is typed, the send button is Stop; typed text is a message.
  await page.waitForFunction(() => document.querySelectorAll(".chat-view .turn").length === 2 && document.querySelector(".chat-view .turn:last-child .prose.streaming"));
  const send = pane.locator(".composer .send");
  assert.equal(await send.getAttribute("aria-label"), "Stop");
  assert.equal(await pane.locator(".composer").getAttribute("data-running"), "true");
  await pane.locator("textarea").fill("one more thing");
  assert.equal(await send.getAttribute("aria-label"), "Send");
  await pane.locator("textarea").fill("");
  await shot(page, "agent-chat-stop");
  await send.click();
  await pane.locator(".turn:last-child .notice", { hasText: /Stopped/ }).waitFor();
  assert.equal(await page.evaluate(() => window.probe.stops), 1);
  await page.waitForFunction(() => document.querySelector(".chat-view .composer")?.dataset.running === "false", null, { timeout: 5000 });
  assert.equal(await pane.locator(".composer").getAttribute("data-running"), "false");
}
scenarios["agent-chat"] = agentChat;

// An agent changes another agent's chat from its own chat, drawn as an app draws it (ADR 0175):
// the question is one card, in the turn and not also in the tray, at a wide and a narrow window;
// after Allow the result line has Undo, live and when the chat is drawn again; Put back restores
// Ask first. The card and the line say the title the person gave, not the agent's name.
async function agentChange(page) {
  const project = await page.evaluate(async () => (await window.ark.call("summary")).project.name);
  await mountAgentChat(page, { name: "alfred", title: "Alfred" });
  // The agent it changes: a chat named Weekly plan that asks before every change, with a turn.
  const dog = await page.evaluate(async () => {
    const ark = window.ark;
    await ark.call("spawn_agent", { spec: { name: "dog", title: "Dog Bot" } });
    const chat = (await ark.call("agent_conversation_start", { agent: "dog" })).conversation;
    await ark.call("chat_execution_mode", { session: chat, mode: "manual", revision: 0 });
    const { task } = await ark.call("submit_task", { agent: "dog", task: { objective: "hi", thread: chat } });
    for (let i = 0; i < 500; i++) {
      if ((await ark.call("task", { task })).task.state === "done") break;
      await new Promise((ok) => setTimeout(ok, 20));
    }
    await ark.call("chat_rename", { session: chat, title: "Weekly plan" });
    return chat;
  });
  const mode = () => page.evaluate(async (chat) => {
    const read = await window.ark.call("chat_read", { session: chat });
    return (read.summary || read).execution_mode;
  }, dog);
  assert.equal(await mode(), "manual");

  const pane = page.locator(".chat-view");
  await pane.locator("textarea").fill(`zzchange[${project}] put the bots in auto`);
  await pane.locator("textarea").press("Enter");
  const card = pane.locator(".turn .agent > .approval");
  await card.waitFor();
  const id = await card.getAttribute("data-id");
  // The question came in the chat the person typed in: its safe answer, Not now, holds the keys.
  const off = await page.waitForFunction((id) => {
    const at = document.activeElement;
    return at?.closest(`.approval[data-id="${id}"]`) && at.dataset.decision === "deny";
  }, id, { timeout: 3000 }).then(() => null, () => page.evaluate(() => document.activeElement?.outerHTML.slice(0, 160)));
  assert.equal(off, null, "Not now has the focus when the card comes");
  const onNotNow = (id) => document.activeElement?.closest(`.approval[data-id="${id}"]`) && document.activeElement.dataset.decision === "deny";
  // The turn drawn again while it asks: a new card, and the keys go with it.
  await page.evaluate(() => window.probe.redraw());
  await page.waitForFunction(onNotNow, id, { timeout: 3000 });
  // The person puts the keys on the page (a click on an empty spot): a draw leaves them there.
  await page.evaluate(() => document.activeElement.blur());
  await page.evaluate(() => window.probe.redraw());
  await page.evaluate(() => new Promise((ok) => requestAnimationFrame(() => requestAnimationFrame(ok))));
  assert.equal(await page.evaluate(() => (document.activeElement === document.body ? "" : document.activeElement?.outerHTML.slice(0, 160))), "", "a draw takes no keys the person put elsewhere");
  assert.match(await card.innerText(), /Alfred wants to:/);
  assert.match(await card.locator(".approval-item-name").innerText(), /^Dog Bot/);
  for (const width of [1180, 390]) {
    await page.setViewportSize({ width, height: 800 });
    await page.waitForTimeout(350);
    assert.equal(await page.locator(`.approval[data-id="${id}"]:visible`).count(), 1, `one card at ${width}px`);
    assert.equal(await page.locator(`#asks .approval[data-id="${id}"]`).count(), 0, `none in the tray at ${width}px`);
  }
  await page.setViewportSize({ width: 1180, height: 800 });
  await shot(page, "agent-change-card");
  // The chat closed while it asks: the question waits in the tray, never nowhere.
  await page.evaluate(() => window.ark.closePanel("agent-chat"));
  await page.locator(`#asks .approval[data-id="${id}"]`).waitFor({ state: "visible" });
  await page.evaluate(() => window.ark.openPanel("agent-chat"));
  const shown = page.locator(`.approval[data-id="${id}"]:visible`);
  await shown.waitFor();
  await page.waitForFunction((id) => {
    const cards = document.querySelectorAll(`.approval[data-id="${id}"]`);
    return [...cards].filter((c) => c.getClientRects().length).length === 1;
  }, id);
  assert.equal(await shown.count(), 1, "one card after the chat opens again");
  assert.equal(await mode(), "manual", "nothing changes before Allow");
  await shown.locator('button[data-decision="allow_once"]').click();

  const line = pane.locator(".agent-change");
  await line.waitFor();
  assert.equal(await line.innerText(), "Changed Dog Bot. Undo");
  assert.equal(await mode(), "auto");
  await shot(page, "agent-change-line");

  // Drawn again from the records, the chat has the same line with Undo.
  await page.evaluate(async () => { window.probe.view.reset(); await window.probe.draw(); });
  await page.waitForFunction(() => document.querySelectorAll(".chat-view .agent-change").length === 1);
  assert.equal(await line.innerText(), "Changed Dog Bot. Undo");
  assert.equal(await page.locator(".chat-view .approval").count(), 0);
  await line.getByRole("button", { name: "Undo" }).click();
  await page.waitForFunction(() => /^Put back Dog Bot\./.test(document.querySelector(".chat-view .agent-change")?.innerText || ""));
  assert.equal(await mode(), "manual", "Put back restores Ask first");
  // Drawn again after Undo (a reload): the line says what was put back, with nothing to undo.
  await page.evaluate(async () => { window.probe.view.reset(); await window.probe.draw(); });
  await page.waitForFunction(() => document.querySelector(".chat-view .agent-change")?.innerText === "Put back Dog Bot.");
}
scenarios["agent-change"] = agentChange;

// A board per goal, beside the chat: the chat plans one and it opens by itself; the person adds,
// drags and completes cards and opens one in its place; an agent given a card moves it by itself;
// what waits for the person is marked; delete has an undo; the project lists its boards.
// The boards search lists: open it, wait for the results, hand back the board options.
async function boardResults(page) {
  await page.locator("#search-chats").click();
  await page.locator('#chat-search-results[aria-busy="false"]').waitFor();
  return page.getByRole("option").filter({ hasText: "Board," });
}

async function board(page) {
  // A window wide enough for the pane to show the three columns side by side.
  await page.setViewportSize({ width: 1440, height: 900 });
  // No fixed place for it: the rail has no Board and the sidebar lists agents only.
  assert.equal(await page.locator('#sidebar-views [data-view="board"]').count(), 0);
  await page.locator("#input").fill("plan chapter 3");
  await page.keyboard.press("Enter");
  const bd = page.locator(".pane-view.bd");
  await bd.locator(".bd-card", { hasText: "Edit chapter 2" }).waitFor();
  assert.equal(await bd.locator(".bd-goal").inputValue(), "Chapter 3");
  // Search finds the board again: its goal and how far it is.
  await (await boardResults(page)).filter({ hasText: "Chapter 3" }).filter({ hasText: "0/2" }).waitFor();
  await page.keyboard.press("Escape");
  // The pane has finished opening before anything is dragged in it.
  await page.waitForFunction(() => !document.getAnimations().some((a) => a.playState === "running"));
  await shot(page, "board-beside-chat");

  const server = () => page.evaluate(async () => (await window.ark.call("board")).items.map((w) => `${w.state}:${w.title}`));
  const column = (state) => page.locator(`.bd-list[data-state="${state}"] .bd-card .bd-title`).allInnerTexts();
  await bd.locator(".bd-add").click();
  for (const t of ["Pick a title"]) {
    // Typed, not filled: the box keeps the focus from one item to the next.
    await page.keyboard.type(t);
    await page.keyboard.press("Enter");
    await page.locator(".bd-card", { hasText: t }).waitFor();
    assert.ok(await page.evaluate(() => document.activeElement?.classList.contains("bd-input")), `the box kept the focus after "${t}"`);
  }
  await page.keyboard.press("Escape");
  assert.deepEqual(await column("todo"), ["Draft chapter 3", "Edit chapter 2", "Pick a title"]);

  // Drag "Pick a title" above "Draft chapter 3", then "Draft chapter 3" into In progress.
  const drag = async (title, to) => {
    // A card that still moves to its new place is measured where it is not going to be.
    await page.waitForFunction(() => !document.getAnimations().some((a) => a.playState === "running"));
    const from = await page.locator(".bd-card", { hasText: title }).boundingBox();
    await page.mouse.move(from.x + 40, from.y + from.height / 2);
    await page.mouse.down();
    await page.mouse.move(from.x + 50, from.y + from.height / 2 + 8, { steps: 3 });
    await page.mouse.move(to.x, to.y, { steps: 8 });
    assert.equal(await page.locator(".bd-line").count(), 1, "a line shows where it lands");
    await page.mouse.up();
  };
  const first = await page.locator(".bd-card", { hasText: "Draft chapter 3" }).boundingBox();
  await drag("Pick a title", { x: first.x + 60, y: first.y + 4 });
  assert.deepEqual(await column("todo"), ["Pick a title", "Draft chapter 3", "Edit chapter 2"]);
  const doing = await page.locator('.bd-list[data-state="doing"]').boundingBox();
  await drag("Draft chapter 3", { x: doing.x + 60, y: doing.y + 30 });
  assert.deepEqual(await column("doing"), ["Draft chapter 3"]);
  await page.waitForFunction(async () => (await window.ark.call("board")).items.some((w) => w.title === "Draft chapter 3" && w.state === "doing"));
  assert.deepEqual(await server(), ["todo:Pick a title", "todo:Edit chapter 2", "doing:Draft chapter 3"]);

  // The circle completes a card.
  await page.locator(".bd-card", { hasText: "Edit chapter 2" }).locator(".bd-check").click();
  assert.deepEqual(await column("done"), ["Edit chapter 2"]);

  await page.evaluate(() => window.ark.call("spawn_agent", { spec: { name: "writer", role: "drafts chapters" } }));
  // A click opens the card in the board's place; a note typed there is kept.
  await page.locator(".bd-card", { hasText: "Draft chapter 3" }).click();
  const panel = page.locator(".bd-detail .bd-panel");
  await panel.waitFor();
  assert.equal(await panel.locator(".bd-p-title").inputValue(), "Draft chapter 3");
  await panel.getByRole("button", { name: "Status: In progress", exact: true }).click();
  await page.getByRole("menuitemradio", { name: "To do", exact: true }).click();
  await panel.getByRole("button", { name: "Status: To do", exact: true }).waitFor();
  await page.waitForFunction(async () => (await window.ark.call("board")).items.some(item => item.title === "Draft chapter 3" && item.state === "todo"));
  await panel.getByRole("button", { name: "Status: To do", exact: true }).click();
  await page.getByRole("menuitemradio", { name: "In progress", exact: true }).click();
  const assignee = panel.getByRole("button", { name: "Assigned to: No owner", exact: true });
  await assignee.click();
  await page.getByRole("menuitemradio", { name: "You", exact: true }).press("Escape");
  assert.equal(await assignee.evaluate(element => element === document.activeElement), true);

  await panel.locator(".bd-p-note").fill("Under 2,000 words.");
  await panel.locator(".bd-p-title").click();
  await page.waitForFunction(async () => (await window.ark.call("board")).items.some((w) => w.note === "Under 2,000 words."));

  // Given to an agent, the card moves to Done on its own, and the panel shows the answer.
  // A menu closed before its first frame stays closed.
  assert.equal(await page.evaluate(() => new Promise((done) => {
    window.ark.popover(document.body, []).close();
    requestAnimationFrame(() => done(document.querySelectorAll(".popover.open").length));
  })), 0);
  await assignee.click();
  await page.locator(".popover.open").getByRole("menuitemradio", { name: /^writer/ }).click();
  await panel.getByRole("textbox", { name: "Message", exact: true }).fill("Draft chapter 3");
  await panel.getByRole("button", { name: "Send message", exact: true }).click();
  await page.locator("#thread").getByText("Chapter 3 is drafted.", { exact: true }).waitFor();
  await panel.locator(".bd-p-said", { hasText: "Chapter 3 is drafted." }).waitFor();
  assert.match(await panel.locator(".bd-p-history summary").innerText(), /History · \d/);
  // Back shows the board, the card in Done and the focus on it.
  await page.locator(".bd-back").click();
  await page.locator('.bd-list[data-state="done"] .bd-card', { hasText: "Draft chapter 3" }).waitFor();
  assert.equal(await page.evaluate(() => document.activeElement?.closest(".bd-card")?.innerText.includes("Draft chapter 3")), true);
  await (await boardResults(page)).filter({ hasText: "2/3" }).waitFor();
  await page.keyboard.press("Escape");

  // A card another client adds appears without a reload; one blocked on the person is marked.
  await page.evaluate(() => window.ark.call("board_add", { title: "Choose the cover", owner: "user", blocked: "needs your photo" }));
  const cover = page.locator(".bd-card", { hasText: "Choose the cover" });
  await cover.waitFor();
  assert.equal(await cover.locator(".bd-tag.you").innerText(), "Needs you");
  const chip = page.locator(".bd-needs");
  assert.equal(await chip.innerText(), "Needs you · 1");
  await chip.click();
  assert.equal(await page.locator(".bd-card").count(), 1);
  await chip.click();

  // Delete from the keyboard, then undo.
  await page.locator(".bd-card", { hasText: "Pick a title" }).focus();
  await page.keyboard.press("Backspace");
  assert.equal(await page.locator(".bd-card", { hasText: "Pick a title" }).count(), 0);
  await page.locator("#toast button", { hasText: "Undo" }).click();
  await page.locator(".bd-card", { hasText: "Pick a title" }).waitFor();
  assert.ok((await server()).includes("todo:Pick a title"));

  // The goal is renamed in place; the project's list follows.
  await bd.locator(".bd-goal").fill("Chapter 3, first draft");
  await page.keyboard.press("Enter");
  await (await boardResults(page)).filter({ hasText: "Chapter 3, first draft" }).waitFor();
  await page.keyboard.press("Escape");
  assert.equal((await page.evaluate(async () => (await window.ark.call("board")).boards.map((b) => b.goal))).join(), "Chapter 3, first draft");

  // Closed, it comes back from search; deleted, it leaves the pane and the search.
  await page.locator(".pane-tab-close").first().click();
  await (await boardResults(page)).filter({ hasText: "Chapter 3, first draft" }).click();
  await bd.locator(".bd-card", { hasText: "Pick a title" }).waitFor();
  // Closed again, Tasks in the side pane menu opens it; Processes is not in that menu.
  await page.locator(".pane-tab-close").first().click();
  await page.locator(".pane-view.bd").waitFor({ state: "detached" });
  await page.locator("#open-menu").click();
  const opens = (await page.locator(".popover .open-item").allInnerTexts()).map((t) => t.split("\n")[0].trim());
  assert.ok(opens.includes("Tasks") && !opens.includes("Processes"), opens.join());
  await page.locator('.popover .open-item[data-panel="board"]').click();
  await bd.locator(".bd-card", { hasText: "Pick a title" }).waitFor();
  await bd.locator(".bd-menu").click();
  await page.locator(".popover .menu-item", { hasText: "Delete the board and its 4 items" }).click();
  await page.waitForFunction(async () => (await window.ark.call("board")).boards.length === 0);
  await page.locator(".pane-view.bd").waitFor({ state: "detached" });
  for (let tries = 0; ; tries++) {
    const left = await (await boardResults(page)).count();
    await page.keyboard.press("Escape");
    if (!left) break;
    assert.ok(tries < 20, "the deleted board leaves search");
    await page.waitForTimeout(100);
  }
  assert.deepEqual(await server(), []);
}
scenarios.board = board;


// Files the agent writes are cards that open beside the conversation; the person edits them in
// place and the file changes: a cell (the total follows), a document's lines.
async function files(page) {
  await manual(page);
  const ask = async (text) => {
    await page.locator("#input").fill(text);
    await page.keyboard.press("Enter");
    await page.locator(".approval .btn.primary").click();
  };
  const read = (path) => page.evaluate((p) => window.ark.call("file_read", { path: p }), path);
  // Until the file (as the host reads it) passes `test`.
  const until = async (path, test) => {
    for (let i = 0; ; i++) {
      const f = await read(path);
      if (test(f)) return f;
      if (i > 50) assert.fail(`${path} did not change as expected: ${JSON.stringify(f).slice(0, 400)}`);
      await page.waitForTimeout(100);
    }
  };
  const total = (f) => f.sheets[0].rows[3][1].t;

  // A second formatting blur during a slow remote save is queued, not overwritten by the
  // first response. The queued edit carries the complete inspector state.
  await page.evaluate(async () => {
    const { documentView } = await import("/js/document.js");
    const host = document.createElement("div");
    host.className = "layout-race";
    document.body.append(host);
    const base = { line_spacing: 1.15, paragraph_before: 0, paragraph_after: 8, character_spacing: 0, margin_top: 1, margin_right: 1, margin_bottom: 1, margin_left: 1, section_margins: [{ top: 1, right: 1, bottom: 1, left: 1 }] };
    let current = { path: "slow.docx", layout: base, blocks: [{ kind: "paragraph", text: "Slow", layout: {} }] };
    window.__layoutSaveCalls = [];
    window.__layoutSaveResolvers = [];
    documentView(host, current, {
      ark: { isLocal: () => false, on: () => () => {} },
      tools: document.createElement("div"), status: () => {}, focusChanged: () => {},
      save: (edits) => new Promise((resolve) => {
        window.__layoutSaveCalls.push(edits[0].layout);
        window.__layoutSaveResolvers.push(() => {
          current = { ...current, layout: { ...current.layout, ...edits[0].layout } };
          resolve(current);
        });
      }),
    });
  });
  const race = page.locator(".layout-race");
  await race.getByRole("button", { name: "Format document" }).click();
  await race.getByRole("spinbutton", { name: "Line" }).fill("1.4");
  await race.getByRole("spinbutton", { name: "Line" }).blur();
  await page.waitForFunction(() => window.__layoutSaveCalls.length === 1);
  await race.getByRole("spinbutton", { name: "After" }).fill("12");
  await race.getByRole("spinbutton", { name: "After" }).blur();
  assert.equal(await page.evaluate(() => window.__layoutSaveCalls.length), 1);
  await page.evaluate(() => window.__layoutSaveResolvers[0]());
  await page.waitForFunction(() => window.__layoutSaveCalls.length === 2);
  assert.deepEqual(await page.evaluate(() => window.__layoutSaveCalls[1]), {
    line_spacing: 1.4, paragraph_before: 0, paragraph_after: 12, character_spacing: 0,
    margin_top: 1, margin_right: 1, margin_bottom: 1, margin_left: 1,
  });
  await page.evaluate(() => window.__layoutSaveResolvers[1]());
  await page.waitForFunction(() => document.querySelector('.layout-race [aria-label="After"]')?.value === "12");
  await page.evaluate(() => document.querySelector(".layout-race").remove());

  await finished(page, () => ask("Make the sales workbook."));
  await page.locator(".file-card[aria-label=\"Open sales.xlsx\"]").click();
  // Drive the production sheet renderer with the same chart shape ark-files extracts from
  // native XLSX parts. Parser and byte-preservation behavior are covered in ark-files.
  await page.evaluate(async () => {
    const { sheetView } = await import("/js/sheet.js");
    const host = document.createElement("div");
    host.className = "fv chart-test-host";
    Object.assign(host.style, { position: "fixed", inset: "0", zIndex: "100", background: "var(--bg)" });
    document.body.append(host);
    sheetView(host, {
      path: "sales.xlsx", charts: [{ sheet: "Sheet1", title: "Quarterly sales", type: "column", sampled: false, series: [{ name: "Q1", categories: ["North", "South"], values: [120, 80], x_values: [] }] }],
      chart_warnings: [], sheets: [{ name: "Sheet1", rows: [], cols: 0, more_rows: 0, more_cols: 0 }],
    }, { ark: { isLocal: () => true, on: () => () => {} }, tools: document.createElement("div"), save: async () => null, status: () => {}, focusChanged: () => {} });
  });
  await page.getByRole("tab", { name: "Charts" }).click();
  await page.getByRole("heading", { name: "Quarterly sales" }).waitFor();
  await page.locator('.sh-chart svg[role="img"]').waitFor();
  assert.equal(await page.locator('.sh-chart svg[role="img"]').count(), 1);
  assert.equal(await page.locator('.sh-chart table[aria-label="Quarterly sales data"]').count(), 1);
  await shot(page, "office-charts-wide");
  await page.setViewportSize({ width: 430, height: 760 });
  await page.evaluate(() => document.documentElement.dataset.theme = "dark");
  await page.waitForFunction(() => {
    const app = document.querySelector(".app");
    return app.dataset.compact === "true" && app.style.getPropertyValue("--pw") === "430px"
      && !app.getAnimations().some((animation) => animation.playState === "running");
  });
  const chartLayout = await page.evaluate(() => {
    const bounds = (selector) => {
      const el = document.querySelector(selector);
      const rect = el.getBoundingClientRect();
      return { left: rect.left, right: rect.right, width: rect.width, client: el.clientWidth, scroll: el.scrollWidth };
    };
    return {
      viewport: innerWidth, document: document.documentElement.scrollWidth,
      app: bounds(".app"), host: bounds(".chart-test-host"),
      charts: bounds(".chart-test-host .sh-charts"), canvas: bounds(".chart-test-host .chart-plot"),
    };
  });
  assert.equal(chartLayout.document > chartLayout.viewport, false, JSON.stringify(chartLayout));
  assert.ok(chartLayout.canvas.scroll <= chartLayout.canvas.client, JSON.stringify(chartLayout));
  await shot(page, "office-charts-narrow-dark");
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.evaluate(() => document.documentElement.dataset.theme = "light");
  await page.evaluate(() => document.querySelector(".chart-test-host").remove());
  const cell = (r, c) => page.locator(`td[data-r="${r}"][data-c="${c}"]`);
  await page.waitForFunction(() => document.querySelector('td[data-r="3"][data-c="1"]')?.textContent === "200");
  await cell(1, 1).click();
  await page.keyboard.type("150");
  await page.keyboard.press("Enter");
  await until("sales.xlsx", (f) => total(f) === "230");
  await page.waitForFunction(() => document.querySelector('td[data-r="3"][data-c="1"]').textContent === "230");
  assert.equal(await page.locator(".sh-ref").inputValue(), "B3");
  // The formula bar shows the selected cell's formula.
  await cell(3, 1).click();
  assert.equal(await page.locator(".sh-fx").inputValue(), "=SUM(B2:B3)");
  // Clearing a cell clears it in the file.
  await cell(2, 1).click();
  await page.keyboard.press("Backspace");
  await until("sales.xlsx", (f) => total(f) === "150");

  await finished(page, () => ask("Write the report."));
  await page.locator(".file-card[aria-label=\"Open report.docx\"]").click();
  await page.locator(".dv-page").waitFor();
  assert.deepEqual(await page.locator(".dv-b").allInnerTexts(), ["Sales", "North led.", "Check the south"]);
  assert.equal(await page.locator(".dv-b").nth(2).getAttribute("data-kind"), "bullet");
  await page.getByRole("button", { name: "Format document" }).click();
  const line = page.getByRole("spinbutton", { name: "Line" });
  await line.fill("1.5");
  await line.blur();
  await until("report.docx", (f) => f.layout?.line_spacing === 1.5);
  assert.equal(await page.locator(".dv-page").evaluate((el) => el.style.getPropertyValue("--dv-line")), "1.5");
  await shot(page, "office-document-format-wide");
  await page.locator(".dv").evaluate((el) => {
    const marker = document.createComment("document-view-home");
    el.before(marker);
    document.body.append(el);
    window.__documentViewHome = marker;
    Object.assign(el.style, { position: "fixed", inset: "0", zIndex: "100", background: "var(--bg)" });
  });
  await page.setViewportSize({ width: 430, height: 760 });
  await page.evaluate(() => document.documentElement.dataset.theme = "dark");
  await page.waitForTimeout(300);
  assert.ok((await page.locator(".dv-inspector").boundingBox()).y < 300, "mobile formatting sheet is inside the viewport");
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false);
  await shot(page, "office-document-format-narrow-dark");
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.evaluate(() => document.documentElement.dataset.theme = "light");
  await page.locator(".dv").evaluate((el) => {
    window.__documentViewHome.replaceWith(el);
    delete window.__documentViewHome;
    el.removeAttribute("style");
  });
  await page.getByRole("button", { name: "Close formatting" }).click();
  await page.evaluate(() => {
    const b = document.querySelectorAll(".dv-b")[1];
    const r = document.createRange();
    r.selectNodeContents(b);
    r.collapse(false);
    document.querySelector(".dv-page").focus();
    getSelection().removeAllRanges();
    getSelection().addRange(r);
  });
  await page.keyboard.press("Enter");
  await page.keyboard.type("- South fell");
  // The agent's next read is the person's version.
  await until("report.docx", (f) => f.blocks.map((b) => `${b.kind}:${b.text}`).join("|") === "heading:Sales|paragraph:North led.|bullet:South fell|bullet:Check the south");

  // The Files tab belongs to the project it opened in: moving to another project closes it.
  await page.evaluate(() => window.ark.openPanel("files"));
  const files = page.locator(".pane-tab", { hasText: /^Files/ });
  await files.waitFor();
  const first = await page.evaluate(() => window.ark.summary().project.id);
  await page.evaluate(() => window.ark.call("add_project", { name: "Other project" }));
  await page.waitForFunction((first) => window.ark.summary().project.id !== first, first);
  await files.waitFor({ state: "detached" });
}
scenarios.files = files;

// A program the agent runs writes a chart, a table, a report that shows the chart, and a PDF.
// Each is a card in the turn and opens in the view for its kind; nothing names the program.
async function analysis(page) {
  await manual(page);
  await page.locator("#input").fill("Analyze the sales and make me a chart and a short report.");
  const done = page.evaluate(() => new Promise((ok) => window.ark.on("ark:turn_finished", ok)));
  await page.keyboard.press("Enter");
  const ask = page.locator(".approval");
  await ask.waitFor();
  // The approval leads with what the run is for, then the program and what it may do.
  const words = await ask.innerText();
  assert.match(words, /ARK wants to:\nChart the sales and write a report\nWith a Sh program in the project folder \(it can change files there; no network\)/);
  assert.match(words, /cat > chart\.svg/);
  await page.locator(".approval .btn.primary").click();
  await done;
  await page.waitForTimeout(150);

  const cards = await page.locator(".file-card").evaluateAll((els) => els.map((e) => `${e.dataset.kind}:${e.querySelector(".file-card-name").textContent} ${e.querySelector(".file-card-sub").textContent}`));
  assert.deepEqual(cards.sort(), ["image:chart Image", "markdown:report Markdown document", "pdf:summary PDF", "sheet:table Spreadsheet"]);

  // The image file card is its inline preview. The same keyboard control opens the existing
  // image view beside the conversation.
  const chartCard = page.locator(".file-card[aria-label=\"Open chart.svg\"]");
  await page.waitForFunction(() => document.querySelector(".file-card-image")?.naturalWidth > 0);
  assert.match(await chartCard.getAttribute("title"), /chart\.svg$/);
  await chartCard.focus();
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelector("img.media-image")?.naturalWidth > 0);

  // The report renders as a page and shows the chart it links to.
  await page.locator(".file-card[aria-label=\"Open report.md\"]").click();
  await page.locator(".md-page h2").waitFor();
  assert.equal(await page.locator(".md-page h2").innerText(), "Sales");
  await page.waitForFunction(() => document.querySelector(".md-page img.md-img")?.naturalWidth > 0);
  // The page has no bar of its own. The person types into it: the block shows its source, the
  // rest stays drawn, and what they type is saved without a button.
  const reading = page.locator(".fv:has(.md-page)");
  assert.equal(await reading.locator(".wb-bar, .fv-tools").count(), 0, "a Markdown page has no top bar");
  assert.equal(await reading.locator("button", { hasText: "Edit" }).count(), 0);
  await page.locator(".md-page p", { hasText: "North led" }).click();
  const area = page.locator(".md-page textarea.md-edit");
  await area.waitFor();
  assert.equal(await area.inputValue(), "North led with 120.");
  await area.press("End");
  await page.keyboard.type(" South followed.");
  const report = () => page.evaluate(async () => (await window.ark.call("file_read", { path: "report.md" })).text);
  for (let i = 0; i < 50 && !(await report()).includes("South followed."); i++) await page.waitForTimeout(100);
  assert.equal(await report(), "# Sales\n\nNorth led with 120. South followed.\n\n![Sales by region](chart.svg)\n");
  await page.keyboard.press("Escape");
  await area.waitFor({ state: "detached" });
  assert.match(await page.locator(".md-page p").first().innerText(), /North led with 120\. South followed\./);
  assert.equal(await page.locator(".md-page img.md-img").evaluate((i) => i.naturalWidth > 0), true, "untouched blocks are not drawn again");
  // The report is read over the conversation (ADR 0153); closing it brings the turn back.
  assert.equal(await page.locator(".reader .md-page").count(), 1, "the report opens in the reader");
  await page.locator(".reader .reader-close").click();
  await page.locator(".reader").first().waitFor({ state: "hidden" });

  // The table opens as a sheet.
  await page.locator(".file-card[aria-label=\"Open table.csv\"]").click();
  await page.waitForFunction(() => document.querySelector('td[data-r="1"][data-c="1"]')?.textContent === "120");
  // It is longer than the grid shows, and says so; no rows to type into past the part shown.
  assert.equal(await page.locator(".sh-part").innerText(), "Showing the first 5,000 of 6,003 rows. Ask ARK to work with all of them.");

  // The PDF opens in the browser's own viewer (headless WebKit does not paint it, so only the
  // frame and its document are checked).
  await page.locator(".file-card[aria-label=\"Open summary.pdf\"]").click();
  await page.waitForFunction(() => document.querySelector("iframe.media-pdf")?.src.startsWith("blob:"));
  // The window reads a PDF as itself; the agent reads its text (files.read).
  const read = await page.evaluate(() => window.ark.call("file_read", { path: "summary.pdf" }));
  assert.equal(read.kind, "pdf");
  assert.equal(read.media_type, "application/pdf");
}
scenarios.analysis = analysis;

async function imageFailure(page) {
  await manual(page);
  await page.evaluate(() => {
    URL.createObjectURL = () => "blob:unreadable-image";
  });
  await page.locator("#input").fill("Make me an image.");
  const done = page.evaluate(() => new Promise((ok) => window.ark.on("ark:turn_finished", ok)));
  await page.keyboard.press("Enter");
  await page.locator(".approval .btn.primary").click();
  await done;
  await page.waitForTimeout(150);
  const card = page.locator(".file-card[aria-label=\"Open generated-image.png\"]");
  await card.waitFor();
  assert.equal(await card.locator(".file-card-image").isHidden(), true);
  assert.equal(await card.evaluate((el) => el.classList.contains("image-preview")), false);
  // One file is a link: its mark and its name say what it is.
  assert.equal(await card.locator(".file-card-ico").isVisible(), true);
  assert.equal(await card.innerText(), "generated-image");
}
scenarios["image-failure"] = imageFailure;

// ADR 0034: a run changes one file and removes another. The answer's changed files open beside
// it, each puts its file back as it was before the turn, and can take the turn's version back.
async function restore(page) {
  await manual(page);
  const run = async (text) => {
    const done = page.evaluate(() => new Promise((ok) => window.ark.on("ark:turn_finished", ok)));
    await page.locator("#input").fill(text);
    await page.keyboard.press("Enter");
    await page.locator(".approval .btn.primary").click();
    await done;
    await page.waitForTimeout(150);
  };
  const read = (path) => page.evaluate((p) => window.ark.call("file_read", { path: p }).then((f) => f.text, (e) => `error: ${e.message}`), path);
  const rows = page.locator(".turn-diff section");
  await run("Write the notes.");
  // A new file has nothing to put back.
  assert.equal(await page.locator(".turn").last().locator(".file-restore").count(), 0);
  await run("Rewrite the notes and drop the old file.");
  const line = page.locator(".turn").last().locator(".turn-changes");
  assert.equal(await line.innerText(), "2 files changed");
  await line.click();
  const notes = rows.filter({ has: page.locator('.turn-diff-name[title$="notes.md"]') });
  const old = rows.filter({ has: page.locator('.turn-diff-name[title$="old.md"]') });
  await old.locator(".turn-diff-tag", { hasText: "Removed" }).waitFor();
  assert.deepEqual(await notes.locator(".git-ln .git-code").allTextContents(), ["one", "two"], "the diff of this answer");
  assert.deepEqual(await old.locator(".git-ln .git-code").allTextContents(), ["old"]);
  assert.equal(await read("notes.md"), "two\n");

  await notes.locator(".file-restore").click();
  await notes.locator(".file-restore", { hasText: "Undo" }).waitFor();
  assert.equal(await read("notes.md"), "one\n");
  await notes.locator(".file-restore").click();
  await notes.locator(".file-restore", { hasText: "Restore" }).waitFor();
  assert.equal(await read("notes.md"), "two\n");

  // The removed file comes back and opens; there was nothing to undo.
  assert.equal(await old.locator(".turn-diff-open").isHidden(), true);
  await old.locator(".file-restore").click();
  await old.locator(".file-restore").waitFor({ state: "hidden" });
  assert.equal(await read("old.md"), "old\n");
  await old.locator(".turn-diff-open").click();
  await page.locator(".md-page", { hasText: "old" }).first().waitFor();
  await page.locator(".pane-tab", { hasText: "Changed files" }).click();

  // A file changed since the answer is not written over; the second step does it.
  await page.evaluate(() => window.ark.call("file_write", { path: "notes.md", text: "mine\n" }));
  await notes.locator(".file-restore").click();
  await notes.locator("..").getByText("This file changed since this answer.").first().waitFor();
  assert.equal(await read("notes.md"), "mine\n");
  await notes.getByRole("button", { name: "Restore notes.md anyway" }).click();
  await notes.locator(".file-restore", { hasText: "Undo" }).waitFor();
  assert.equal(await read("notes.md"), "one\n");

  // Undo is still there once the pane was closed and opened again.
  await page.getByRole("button", { name: "Close Changed files" }).click();
  await rows.first().waitFor({ state: "detached" });
  await page.locator(".turn").last().locator(".turn-changes").click();
  await notes.locator(".file-restore", { hasText: "Undo" }).click();
  await notes.locator(".file-restore", { hasText: "Restore" }).waitFor();
  assert.equal(await read("notes.md"), "mine\n");
  await notes.locator(".file-restore").click();
  await notes.getByRole("button", { name: "Restore notes.md anyway" }).click();
  await notes.locator(".file-restore", { hasText: "Undo" }).click();
  await notes.locator(".file-restore", { hasText: "Restore" }).waitFor();

  // A view of the file open beside the conversation follows a restore.
  await page.evaluate(() => window.ark.openFile("notes.md"));
  await page.locator(".md-page h1, .md-page p", { hasText: "mine" }).first().waitFor();
  await page.locator(".pane-tab", { hasText: "Changed files" }).click();
  await notes.locator(".file-restore").click();
  await notes.getByRole("button", { name: "Restore notes.md anyway" }).click();
  await notes.locator(".file-restore", { hasText: "Undo" }).waitFor();
  await page.locator(".pane-tab", { hasText: "notes.md" }).click();
  await page.locator(".md-page p", { hasText: "one" }).first().waitFor();
}
scenarios.restore = restore;

// ADR 0035: files dropped on the conversation go into the project's folder. A name in use gets
// a number, a file larger than one call arrives whole, and the composer names what was added.
async function drop(page) {
  // A drop as the browser makes it, with files built in the page.
  const dropFiles = (files) => page.evaluate((files) => {
    const dt = new DataTransfer();
    for (const f of files) {
      const text = f.lines ? Array.from({ length: f.lines }, (_, i) => `row ${i}`).join("\n") : f.text;
      dt.items.add(new File([text], f.name, { type: "text/plain" }));
    }
    const at = document.querySelector("#thread");
    for (const type of ["dragenter", "dragover", "drop"]) at.dispatchEvent(new DragEvent(type, { dataTransfer: dt, bubbles: true, cancelable: true }));
  }, files);
  const read = (path) => page.evaluate((p) => window.ark.call("file_read", { path: p }).then((f) => f.text), path);

  // Dragging over shows where to drop; leaving hides it.
  await page.evaluate(() => {
    const dt = new DataTransfer();
    dt.items.add(new File(["x"], "x.txt"));
    document.querySelector("#thread").dispatchEvent(new DragEvent("dragenter", { dataTransfer: dt, bubbles: true, cancelable: true }));
  });
  assert.equal(await page.locator(".drop-hint").isVisible(), true);
  await page.evaluate(() => {
    const dt = new DataTransfer();
    dt.items.add(new File(["x"], "x.txt"));
    document.querySelector("#thread").dispatchEvent(new DragEvent("dragleave", { dataTransfer: dt, bubbles: true, cancelable: true }));
  });
  assert.equal(await page.locator(".drop-hint").isVisible(), false);

  await page.locator("#input").fill("Compare them");
  await dropFiles([{ name: "notes.md", text: "# Mine\n" }]);
  await page.waitForFunction(() => document.querySelector("#input").value.includes("Added to the project"));
  assert.equal(await page.locator("#input").inputValue(), "Compare them\nAdded to the project: notes.md");
  // The cursor stays after the person's words, above the line.
  assert.equal(await page.evaluate(() => document.querySelector("#input").selectionStart), "Compare them".length);
  assert.equal(await read("notes.md"), "# Mine\n");

  // About 5 MB: three calls. The second notes.md keeps the first.
  await page.locator("#input").fill("");
  await dropFiles([{ name: "notes.md", text: "# Theirs\n" }, { name: "rows.txt", lines: 500000 }]);
  await page.waitForFunction(() => document.querySelector("#input").value.includes("Added to the project"));
  assert.equal(await page.locator("#input").inputValue(), "\nAdded to the project: notes 2.md, rows.txt");
  assert.equal(await read("notes.md"), "# Mine\n");
  assert.equal(await read("notes 2.md"), "# Theirs\n");
  const rows = await read("rows.txt");
  assert.equal(rows.length, Array.from({ length: 500000 }, (_, i) => `row ${i}`).join("\n").length);
  assert.ok(rows.startsWith("row 0\nrow 1\n") && rows.endsWith("\nrow 499999"));
  assert.equal(await page.locator(".adding").count(), 0);
  // Nothing is left of the uploads.
  const left = await page.evaluate(() => window.ark.call("files", { path: "" }).then((r) => r.entries.map((e) => e.name).sort()));
  assert.deepEqual(left, ["notes 2.md", "notes.md", "rows.txt"]);
}
scenarios.drop = drop;

// ADR 0106: a dropped image is a small picture in the composer, goes with the message, and the
// conversation shows it again after a reload (read back from the project).
async function imageAttach(page) {
  await page.waitForFunction(() => window.ark.summary()?.location?.session);
  await page.evaluate(async () => {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 96;
    const g = canvas.getContext("2d");
    g.fillStyle = "#5b8def";
    g.fillRect(0, 0, 96, 96);
    const file = new File([await new Promise((ok) => canvas.toBlob(ok, "image/png"))], "shot.png", { type: "image/png" });
    const dt = new DataTransfer();
    dt.items.add(file);
    const at = document.querySelector("#thread");
    for (const type of ["dragenter", "dragover", "drop"]) at.dispatchEvent(new DragEvent(type, { dataTransfer: dt, bubbles: true, cancelable: true }));
  });
  await page.locator("#composer .thumb-chip img").waitFor({ state: "visible" });
  assert.equal(await page.locator("#input").inputValue(), "", "no line in the draft");
  await page.locator("#input").fill("what is this?");
  await page.keyboard.press("Enter");
  await page.locator(".thread .user-image img").waitFor({ state: "visible" });
  await page.waitForFunction(() => document.querySelector(".thread .answer")?.textContent.includes("It is a gradient."));
  const turns = await page.evaluate(() => window.ark.call("transcript", {}));
  assert.deepEqual(turns[0].images, ["shot.png"]);
  // The window loads again: the picture is read from the project.
  await page.reload();
  await page.locator(".thread .user-image img").waitFor({ state: "visible" });
  assert.ok(await page.evaluate(() => document.querySelector(".thread .user-image img").naturalWidth) > 0);
  assert.equal(await page.locator("#composer .thumb-chip").count(), 0);
}
scenarios["image-attach"] = imageAttach;

async function uploadDrafts(page) {
  const input = page.locator("#input");
  const origin = await page.evaluate(() => window.ark.summary().location);
  const open = async id => {
    await page.evaluate(id => window.ark.openSession(id), id);
    await page.evaluate(id => window.ark.shown(id), id);
  };
  for (const differentProject of [false, true]) {
    await input.fill("Origin draft");
    if (differentProject) await page.evaluate(() => window.ark.addProject({ name: "Upload destination check" }));
    else await page.evaluate(() => window.ark.newSession());
    await page.waitForFunction(origin => window.ark.summary().session.id !== origin.session, origin);
    const other = await page.evaluate(() => window.ark.summary().session.id);
    await page.evaluate(id => window.ark.shown(id), other);
    await open(origin.session);
    const name = differentProject ? "cross-project.txt" : "same-project.txt";
    let release, started;
    const waiting = new Promise(resolve => { started = resolve; });
    const handler = async route => {
      const request = route.request().postDataJSON();
      if (request.method !== "resource" || request.params.operation.kind !== "upload_add") return route.continue();
      assert.deepEqual(request.params.ref.location, origin);
      const response = await route.fetch();
      await new Promise(resolve => { release = resolve; started(); });
      await route.fulfill({ response });
    };
    await page.route("**/rpc", handler);
    try {
      await page.evaluate(name => {
        const dataTransfer = new DataTransfer();
        dataTransfer.items.add(new File(["Origin project only"], name));
        document.querySelector("#thread").dispatchEvent(new DragEvent("drop", { dataTransfer, bubbles: true, cancelable: true }));
      }, name);
      await waiting;
      await open(other);
      await input.fill("Unrelated draft");
      await input.evaluate(el => el.setSelectionRange(2, 5));
      await page.locator("#dictate").focus();
      release();
      await page.locator(".adding").waitFor({ state: "detached" });
      assert.equal(await input.inputValue(), "Unrelated draft");
      assert.deepEqual(await input.evaluate(el => [el.selectionStart, el.selectionEnd]), [2, 5]);
      assert.equal(await page.locator("#dictate").evaluate(el => document.activeElement === el), true);
      if (differentProject) await assert.rejects(page.evaluate(name => window.ark.call("file_read", { path: name }), name));
      await open(origin.session);
      assert.equal(await input.inputValue(), `Origin draft\nAdded to the project: ${name}`);
      assert.equal(await page.evaluate(name => window.ark.call("file_read", { path: name }).then(file => file.text), name), "Origin project only");
    } finally {
      release?.();
      await page.unroute("**/rpc", handler);
    }
  }
  await shot(page, "upload-drafts");
}
scenarios["upload-drafts"] = uploadDrafts;

// The + menu opens the built-in panels. Files edits and saves a file in the project folder;
// the terminal runs a shell there. A page on this machine's loopback address says its runtime
// is local.
async function workbench(page) {
  assert.equal(await page.evaluate(() => window.ark.isLocal()), true);
  // A browser has no window to go back to.
  assert.equal(await page.evaluate(() => typeof window.ark.openLocal), "undefined");
  assert.equal(await page.locator("#app").getAttribute("data-shell"), "browser");
  assert.equal(await page.evaluate(() => document.documentElement.dataset.runtime), "local");
  await page.evaluate(() => window.ark.call("file_write", { path: "draft.txt", text: "one" }));
  await page.locator("#open-menu").click();
  const items = page.locator(".popover .open-item");
  assert.deepEqual(await items.allInnerTexts().then((t) => t.map((x) => x.split("\n")[0].trim())), ["Terminal", "Browser", "Files"]);
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await page.locator(".wb-entry", { hasText: "draft.txt" }).click();
  const editor = page.locator(".wb-editor");
  assert.equal(await editor.inputValue(), "one");
  assert.equal(await page.locator(".wb-save").isDisabled(), true);
  await editor.fill("two");
  await page.locator(".wb-save").click();
  for (let i = 0; (await page.evaluate(() => window.ark.call("file_read", { path: "draft.txt" }))).text !== "two"; i++) {
    assert.ok(i < 50, "draft.txt was not saved");
    await page.waitForTimeout(100);
  }
  await assert.rejects(page.evaluate(() => window.ark.call("file_read", { path: "../outside" })));

  // Markdown opens as a page and is edited in it: the block shows its text, and what is typed
  // is saved without a button.
  await page.evaluate(() => window.ark.call("file_write", { path: "notes.md", text: "# Plan\n\nShip it." }));
  await page.evaluate(() => window.ark.openFile("notes.md"));
  await page.locator(".md-page h2", { hasText: "Plan" }).waitFor();
  await page.locator(".md-page p", { hasText: "Ship it." }).click();
  await page.locator(".md-page textarea.md-edit").fill("Ship it today.");
  await page.keyboard.press("Escape");
  await page.locator(".md-page p", { hasText: "Ship it today." }).waitFor();
  for (let i = 0; (await page.evaluate(() => window.ark.call("file_read", { path: "notes.md" }))).text !== "# Plan\n\nShip it today."; i++) {
    assert.ok(i < 50, "notes.md was not saved as typed");
    await page.waitForTimeout(100);
  }

  // Code is coloured behind the editor, with the same text, font and scroll; typing and Save
  // keep the exact text. Plain text has no colours and wraps as before.
  const source = "// sum\nconst total = items.reduce((a, b) => a + b, 0);\n" + "let n = 1;\n".repeat(80);
  await page.evaluate((text) => window.ark.call("file_write", { path: "app.js", text }), source);
  await page.evaluate(() => window.ark.openFile("app.js"));
  const js = page.locator(".fv").filter({ has: page.locator('textarea[aria-label="app.js"]') });
  await js.locator(".wb-hl .tk-key", { hasText: "const" }).first().waitFor();
  assert.equal(await js.locator(".wb-hl .tk-com").first().innerText(), "// sum");
  const layout = await js.evaluate((fv) => {
    const area = fv.querySelector(".wb-editor");
    const layer = fv.querySelector(".wb-hl");
    const a = getComputedStyle(area);
    const l = getComputedStyle(layer);
    return {
      same: ["fontFamily", "fontSize", "lineHeight", "paddingTop", "paddingLeft", "tabSize", "whiteSpace"].filter((k) => a[k] !== l[k]),
      text: layer.textContent === area.value + "\n",
      transparent: a.color,
    };
  });
  assert.deepEqual(layout.same, [], "the editor and its colours differ in layout");
  assert.ok(layout.text, "the colours show other text than the editor");
  assert.equal(layout.transparent, "rgba(0, 0, 0, 0)");
  await js.locator(".wb-editor").evaluate((area) => {
    area.scrollTop = 200;
    area.dispatchEvent(new Event("scroll"));
  });
  assert.match(await js.locator(".wb-hl code").evaluate((c) => c.style.transform), /translate\(0px, -\d+px\)/);
  await js.locator(".wb-editor").focus();
  await page.keyboard.press(process.platform === "darwin" ? "Meta+End" : "Control+End");
  await page.keyboard.type("return 'done';");
  await js.locator(".wb-hl .tk-str", { hasText: "'done'" }).waitFor();
  await js.locator(".wb-save").click();
  for (let i = 0; (await page.evaluate(() => window.ark.call("file_read", { path: "app.js" }))).text !== source + "return 'done';"; i++) {
    assert.ok(i < 50, "app.js was not saved as typed");
    await page.waitForTimeout(100);
  }
  for (let i = 0; !(await js.locator(".wb-save").isDisabled()); i++) {
    assert.ok(i < 50, "Save stayed on after saving");
    await page.waitForTimeout(100);
  }
  // A selection stays visible over the colours.
  await js.locator(".wb-editor").evaluate((area) => {
    area.focus();
    area.setSelectionRange(0, 60);
    area.scrollTop = 0;
    area.dispatchEvent(new Event("scroll"));
  });
  await page.waitForTimeout(400);
  await shot(page, "editor-code");
  await page.evaluate(() => window.arkTheme.set("dark"));
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "dark");
  // Colours ease into the new theme.
  await page.waitForTimeout(400);
  await shot(page, "editor-code-dark");
  await page.evaluate(() => window.arkTheme.setMode("system"));
  // A huge file is the plain editor: no layer to repaint, its own text shown.
  await page.evaluate((text) => window.ark.call("file_write", { path: "big.js", text }), "let x = 1;\n".repeat(16000));
  await page.evaluate(() => window.ark.openFile("big.js"));
  const big = page.locator(".fv").filter({ has: page.locator('textarea[aria-label="big.js"]') });
  await big.locator(".wb-code.wb-plain").waitFor();
  assert.equal(await big.locator(".wb-hl code").innerHTML(), "");
  assert.notEqual(await big.locator(".wb-editor").evaluate((a) => getComputedStyle(a).color), "rgba(0, 0, 0, 0)");
  await page.evaluate(() => window.ark.openFile("draft.txt"));
  const txt = page.locator(".fv").filter({ has: page.locator('textarea[aria-label="draft.txt"]') });
  await txt.locator(".wb-editor").waitFor();
  assert.equal(await txt.locator(".wb-hl").count(), 0);
  assert.equal(await txt.locator(".wb-editor").getAttribute("wrap"), null);

  await page.evaluate(() => window.ark.openPanel("terminal"));
  // A shell under load can miss a line typed before its prompt: type it again until it answers.
  const term = page.locator(".xterm-helper-textarea");
  await term.waitFor({ state: "attached" });
  const answer = page.locator(".xterm-rows", { hasText: "ark-42" });
  for (let i = 0; ; i++) {
    await term.type("echo ark-$((40+2))\n");
    try {
      await answer.waitFor({ timeout: 5000 });
      break;
    } catch (e) {
      if (i === 3) throw e;
    }
  }
}
scenarios.workbench = workbench;

// The window's Browser view (ADR 0044) is drawn above the page, so the panel tells it where to
// be and when to step aside. A stub in place of the window records what the page asks.
async function useNativeBrowserFixture(page) {
  await page.evaluate(async () => {
    const { BUILTINS } = await import("./js/workbench.js");
    const browser = BUILTINS.find(panel => panel.id === "browser");
    window.ark.panel({ ...browser, render: (el, params, scoped) => browser.render(el, params,
      Object.assign(Object.create(scoped), { destinationBrowser: false, browserView: window.ark.browserView })) });
  });
}

async function browserview(page) {
  await page.evaluate(() => {
    window.calls = [];
    window.ark.browserView = {
      show: (r, url) => {
        window.calls.push(["show", r, url || null]);
        return url?.startsWith("file:") ? Promise.reject(new Error("the Browser does not open that address")) : Promise.resolve({ shown: true });
      },
      act: (a) => (window.calls.push([a]), Promise.resolve()),
      reach: () => Promise.resolve({ reached: true }),
      listen: (fn) => ((window.emitBrowser = fn), Promise.resolve()),
    };
  });
  await useNativeBrowserFixture(page);
  const last = () => page.evaluate(() => window.calls.at(-1));
  const until = (what) => page.waitForFunction((w) => window.calls.at(-1)?.[0] === w, what);

  // A local address typed without a scheme opens over http, at the panel's place in the pane.
  await page.waitForFunction(() => window.ark.summary?.()?.location?.session);
  await page.evaluate(() => window.ark.openPanel("browser", { locator: "localhost:3000" }));
  await page.waitForFunction(() => window.calls.some((c) => c[0] === "show" && c[2] === "http://localhost:3000"));
  // Wait for the pane to finish opening, then compare the last place with the pane.
  await page.waitForTimeout(400);
  const [, r] = await last();
  const pane = await page.locator("#pane").boundingBox();
  const bar = await page.locator(".wb-bar").boundingBox();
  // Inside the pane, clear of its resize grip.
  assert.ok(r.x >= Math.floor(pane.x) + 6 && r.x + r.width <= Math.ceil(pane.x + pane.width), JSON.stringify({ r, pane }));
  assert.ok(r.y >= Math.floor(bar.y + bar.height) - 1, JSON.stringify({ r, bar }));
  assert.ok(r.width > 200 && r.height > 200, JSON.stringify(r));
  // Nothing more is asked while nothing moves.
  const n = await page.evaluate(() => window.calls.length);
  await page.waitForTimeout(300);
  assert.equal(await page.evaluate(() => window.calls.length), n);

  // A page that loads inside the view reaches the address bar and the tab.
  await page.evaluate(() => window.emitBrowser({ url: "http://localhost:3000/home", loading: false }));
  assert.equal(await page.locator(".wb-input").inputValue(), "http://localhost:3000/home");

  // An address the view refuses says why, and the bar goes back to the page shown.
  await page.locator(".wb-input").fill("file:///etc/passwd");
  await page.locator(".wb-input").press("Enter");
  await page.locator(".toast", { hasText: "does not open that address" }).waitFor();
  assert.equal(await page.locator(".wb-input").inputValue(), "http://localhost:3000/home");
  await page.locator("#input").focus();

  // The palette covers the pane: the view steps aside, and comes back where it was.
  await page.keyboard.press("Meta+k");
  await until("hide");
  await page.keyboard.press("Escape");
  await until("show");
  assert.deepEqual((await last())[1], r);
  assert.equal((await last())[2], null, "coming back does not load the page again");

  // While the view has the keyboard, ⌘K and ⌘N reach ARK through the window's menu.
  const menu = (key) => page.evaluate((key) => window.dispatchEvent(new CustomEvent("ark:menu-key", { detail: key })), key);
  await menu("k");
  await until("hide");
  assert.equal(await page.locator("#overlay").isVisible(), true, "the menu's ⌘K opens the palette");
  await page.keyboard.press("Escape");
  await until("show");
  // A plain k typed just before is not a ⌘K: the menu's key still opens the palette.
  await page.locator("#input").focus();
  await page.keyboard.press("k");
  await menu("k");
  await until("hide");
  assert.equal(await page.locator("#overlay").isVisible(), true, "a typed k does not swallow the menu's ⌘K");
  await page.keyboard.press("Escape");
  await until("show");
  // The page's own ⌘K acted already: the menu's echo of the same key does not close it again.
  await page.keyboard.press("Meta+k");
  await menu("k");
  await until("hide");
  await page.waitForTimeout(100);
  assert.equal(await page.locator("#overlay").isVisible(), true, "one key press, one palette");
  await page.keyboard.press("Escape");
  await until("show");

  // Another tab in front, then the Browser again.
  await page.evaluate(() => window.ark.openPanel("files"));
  await until("hide");
  await page.locator(".pane-tab", { hasText: "localhost" }).click();
  await until("show");

  // Closing the pane hides the view; the toggle brings it back.
  await page.locator("#close-pane").click();
  await until("hide");
  await page.evaluate(() => window.ark.openPanel("browser"));
  await until("show");

  await page.locator('.wb-bar button[aria-label="Back"]').click();
  await until("back");
  await page.locator('.wb-bar button[aria-label="Reload"]').click();
  await until("reload");

  // Closing the tab ends the view.
  await page.locator(".pane-tab-item", { hasText: "localhost" }).locator(".pane-tab-close").click();
  await until("close");

  // A Browser tab belongs to the project it opened in: moving to another project closes it.
  await page.evaluate(() => window.ark.openPanel("browser", { locator: "localhost:3000" }));
  await page.locator(".pane-tab", { hasText: "localhost" }).waitFor();
  const first = await page.evaluate(() => window.ark.summary().project.id);
  const seen = await page.evaluate(() => window.calls.length);
  await page.evaluate(() => window.ark.call("add_project", { name: "Bun project" }));
  await page.waitForFunction((first) => window.ark.summary().project.id !== first, first);
  await page.locator(".pane-tab", { hasText: "localhost" }).waitFor({ state: "detached" });
  assert.ok((await page.evaluate((seen) => window.calls.slice(seen), seen)).some((c) => c[0] === "close"), "the view ends with its tab");

  // The menu's ⌘N starts a new chat.
  const before = await page.evaluate(() => window.ark.summary().session.id);
  await menu("n");
  await page.waitForFunction((before) => window.ark.summary().session.id !== before, before);
}
scenarios.browserview = browserview;

// The window's view shows nothing when an address does not answer, so the panel asks first and
// says so; the bar shows a load until the page finishes.
async function browserdown(page) {
  await page.evaluate(() => {
    window.calls = [];
    window.reached = [];
    window.up = new Set(["http://localhost:3000", "http://localhost:3000/x"]);
    window.ark.browserView = {
      show: (r, url) => (window.calls.push(["show", r, url || null]), Promise.resolve({ shown: true })),
      act: (a) => (window.calls.push([a]), Promise.resolve()),
      reach: (url) => {
        window.reached.push(url);
        const answer = { reached: window.up.has(url) };
        // A slow check, overtaken by the next address.
        return url.includes(":4001") ? new Promise((ok) => setTimeout(() => ok(answer), 400)) : Promise.resolve(answer);
      },
      listen: (fn) => ((window.emitBrowser = fn), Promise.resolve()),
    };
  });
  await useNativeBrowserFixture(page);
  const bar = page.locator(".wb-bar");
  const input = page.locator(".wb-input");
  const down = page.locator(".wb-refused");
  const shows = (u) => page.waitForFunction((u) => window.calls.some((c) => c[0] === "show" && c[2] === u), u);
  const enter = async (u) => {
    await input.fill(u);
    await input.press("Enter");
  };

  await page.evaluate(() => window.ark.openPanel("browser", { locator: "localhost:3000" }));
  await shows("http://localhost:3000");
  assert.equal(await bar.getAttribute("data-loading"), "", "the bar shows the load");
  assert.equal(await page.locator(".wb-frame-host").getAttribute("data-page"), null, "the pane shows through until a page arrives");
  // The page arrives at another address (a redirect): white behind it, then done.
  await page.evaluate(() => window.emitBrowser({ url: "http://localhost:3000/home", loading: true }));
  assert.equal(await page.locator(".wb-frame-host").getAttribute("data-page"), "");
  await page.evaluate(() => window.emitBrowser({ url: "http://localhost:3000/home", loading: false }));
  await page.waitForFunction(() => !document.querySelector(".wb-bar").hasAttribute("data-loading"));

  // Nothing runs on the port: the pane says so, the view steps aside, the bar keeps the address.
  await enter("localhost:3999");
  await down.waitFor();
  assert.equal(await down.locator("p").innerText(), "localhost:3999 can't be reached");
  assert.equal(await down.locator("button").innerText(), "Try again");
  assert.equal(await input.inputValue(), "http://localhost:3999");
  assert.ok(await input.evaluate((el) => el === document.activeElement), "focus stays in the bar");
  await page.waitForFunction(() => window.calls.at(-1)?.[0] === "hide");
  assert.ok(!(await page.evaluate(() => window.calls.some((c) => c[2] === "http://localhost:3999"))));
  await page.waitForFunction(() => !document.querySelector(".wb-bar").hasAttribute("data-loading"));
  // The view's late news does not replace what was typed.
  await page.evaluate(() => window.emitBrowser({ url: "http://localhost:3000/other", loading: false }));
  assert.equal(await input.inputValue(), "http://localhost:3999");
  const box = await down.boundingBox();
  const pane = await page.locator("#pane").boundingBox();
  assert.ok(box.x >= pane.x && box.x + box.width <= pane.x + pane.width + 1, "the message fits the pane");

  // Try again asks again; still down, then up.
  const asked = await page.evaluate(() => window.reached.length);
  await down.locator("button").click();
  await page.waitForFunction((n) => window.reached.length > n, asked);
  assert.ok(await down.isVisible());
  await page.evaluate(() => window.up.add("http://localhost:3999"));
  await down.locator("button").click();
  await shows("http://localhost:3999");
  assert.ok(await down.isHidden());

  // Reload while down tries again; Back returns to the page before.
  await page.evaluate(() => window.up.delete("http://localhost:3999"));
  await enter("localhost:3999");
  await down.waitFor();
  const before = await page.evaluate(() => window.reached.length);
  await page.locator('.wb-bar button[aria-label="Reload"]').click();
  await page.waitForFunction((n) => window.reached.length > n, before);
  await page.locator('.wb-bar button[aria-label="Back"]').click();
  assert.ok(await down.isHidden());
  assert.equal(await input.inputValue(), "http://localhost:3000/home", "the bar names the page come back to");
  await page.waitForFunction(() => window.calls.at(-1)?.[0] === "show");
  assert.ok(!(await page.evaluate(() => window.calls.some((c) => c[0] === "back"))), "Back from the message does not move the page");

  // A slow check overtaken by the next address counts for nothing.
  await enter("localhost:4001");
  await enter("localhost:3000/x");
  await shows("http://localhost:3000/x");
  await page.waitForTimeout(600);
  assert.ok(await down.isHidden(), "the overtaken check does not say can't be reached");

  // The page before finishes while the next address is checked: the bar, the line and Try again
  // stay with the address typed.
  await enter("localhost:4001");
  await page.evaluate(() => window.emitBrowser({ url: "http://localhost:3000/x", loading: false }));
  assert.equal(await bar.getAttribute("data-loading"), "", "the line goes on while the address is checked");
  await down.waitFor();
  assert.equal(await down.locator("p").innerText(), "localhost:4001 can't be reached");
  assert.equal(await input.inputValue(), "http://localhost:4001");
  await down.locator("button").focus();
  await page.evaluate(() => window.up.add("http://localhost:4001"));
  await down.locator("button").press("Enter");
  await shows("http://localhost:4001");
  assert.equal(await page.evaluate(() => window.reached.at(-1)), "http://localhost:4001", "Try again asks for the address typed");
  assert.ok(await input.evaluate((el) => el === document.activeElement), "focus goes back to the bar");

  // An address the view refuses is not asked about.
  const n = await page.evaluate(() => window.reached.length);
  await enter("file:///tmp/a.html");
  await shows("file:///tmp/a.html");
  assert.equal(await page.evaluate(() => window.reached.length), n);
}
scenarios.browserdown = browserdown;

async function destinationBrowserFixture(page, unavailable = false) {
  await page.evaluate(() => window.ark.ready());
  const fixture = { calls: [], unavailable };
  await page.route("**/rpc", async route => {
    const { method, params } = route.request().postDataJSON();
    if (method !== "resource" || params.ref?.kind !== "browser") return route.fallback();
    fixture.calls.push(params);
    if (fixture.unavailable) return route.fulfill({ json: { ok: false, error: "Chromium is not installed on this computer" } });
    const result = params.operation.kind === "browser_snapshot"
      ? { image: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=",
        media_type: "image/png", width: 1, height: 1, url: "http://localhost:3000/home", title: "Destination fixture", loading: false }
      : {};
    await route.fulfill({ json: { ok: true, result } });
  });
  const flags = await page.evaluate(() => {
    const scoped = window.ark.at(window.ark.summary().location);
    return { remoteResource: scoped.remoteResource, destinationBrowser: scoped.destinationBrowser };
  });
  assert.deepEqual(flags, { remoteResource: false, destinationBrowser: true });
  return fixture;
}

// HTTP pages keep Browser rendering on the destination even when hello names that same
// runtime. A missing Chromium stays visible and cannot fall back to the viewer's network.
async function framerefused(page) {
  const fixture = await destinationBrowserFixture(page, true);
  await page.evaluate(() => window.ark.openPanel("browser", { locator: "http://localhost:3000/home" }));
  const refused = page.locator(".wb-refused");
  await refused.waitFor();
  assert.equal(await refused.locator("p").innerText(), "Chromium is not installed on this computer");
  fixture.unavailable = false;
  await refused.getByRole("button", { name: "Try again" }).click();
  await page.locator("img.remote-browser[src^='data:image/png']").waitFor();
  await refused.waitFor({ state: "hidden" });
  assert.equal(fixture.calls.filter(call => call.operation.kind === "browser_navigate").length, 2);
  assert.equal(await page.locator("iframe.wb-frame").count(), 0);
  assert.equal(fixture.calls.some(call => call.operation.kind === "browser_reload"), false);
}
scenarios.framerefused = framerefused;

// A computer with no browser of its own gets one on first need. The pane says so with a bar,
// keeps what was typed until the browser is there, and says the one thing a person can do.
async function browserget(page) {
  await page.evaluate(() => window.ark.ready());
  const picture = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=";
  const fixture = { calls: [], unready: { state: "getting", percent: 42, stalled: false, stuck: false } };
  await page.route("**/rpc", async route => {
    const { method, params } = route.request().postDataJSON();
    if (method !== "resource" || params.ref?.kind !== "browser") return route.fallback();
    fixture.calls.push(params);
    const kind = params.operation.kind;
    const result = fixture.unready && ["browser_snapshot", "browser_navigate", "browser_open", "browser_reload"].includes(kind)
      ? fixture.unready
      : kind === "browser_snapshot"
        ? { image: picture, media_type: "image/png", width: 1, height: 1, url: "http://localhost:4000/", title: "Fixture", loading: false }
        : {};
    await route.fulfill({ json: { ok: true, result } });
  });
  const navigations = () => fixture.calls.filter(call => call.operation.kind === "browser_navigate");
  await page.evaluate(() => {
    window.timing = {};
    new MutationObserver(() => {
      const host = document.querySelector(".wb-frame-host");
      const opening = document.querySelector(".wb-frame-host > .opening");
      if (host) window.timing.host ??= performance.now();
      if (opening && !opening.hidden) window.timing.shown ??= performance.now();
    }).observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ["hidden"] });
    window.ark.openPanel("browser", {});
  });
  const opening = page.locator(".wb-frame-host > .opening");
  const bar = opening.locator("progress");
  await bar.waitFor();
  const timing = await page.evaluate(() => window.timing);
  assert.ok(timing.shown - timing.host >= 250, `nothing for the first 300 ms, shown after ${timing.shown - timing.host}`);

  // A person reads no runtime words here, and cannot go back or reload before there is a page.
  assert.equal(await opening.getAttribute("role"), "status");
  assert.equal(await bar.getAttribute("aria-label"), "Getting the browser ready");
  assert.equal(await bar.evaluate(el => el.value), 42);
  assert.equal(await opening.innerText(), "Getting the browser ready");
  assert.equal(await page.getByRole("button", { name: "Back" }).isDisabled(), true);
  assert.equal(await page.getByRole("button", { name: "Reload" }).isDisabled(), true);
  assert.equal(await page.locator(".wb-refused").isVisible(), false, "no install line while it is going");
  await shot(page, "getting-light");

  // Slow: the bar dims, and moves on with the next number.
  fixture.unready = { state: "getting", percent: 61, stalled: true, stuck: false };
  await opening.and(page.locator("[data-stalled]")).waitFor();
  await page.waitForFunction(() => document.querySelector(".opening progress").value === 61);
  await page.waitForFunction(() => +getComputedStyle(document.querySelector(".opening progress")).opacity < 0.6);
  await shot(page, "stalled-light");

  // An address typed meanwhile stays in the bar and is opened once the browser is there.
  const address = page.getByLabel("Address");
  await address.fill("localhost:4000");
  await address.press("Enter");
  await page.waitForFunction(() => document.querySelector(".wb-input").value === "http://localhost:4000");
  while (navigations().length < 1) await page.waitForTimeout(25);
  await page.waitForTimeout(600);
  assert.equal(navigations().length, 1, "it waits and does not ask again while the browser is not there");
  assert.equal(await address.inputValue(), "http://localhost:4000");
  assert.equal(await page.locator("img.remote-browser").getAttribute("src"), null, "no page yet");
  await shot(page, "queued-light");

  // The browser is there: the typed address opens, the controls come back.
  fixture.unready = null;
  await page.locator("img.remote-browser[src^='data:image/png']").waitFor();
  await opening.waitFor({ state: "hidden" });
  assert.equal(navigations().length, 2, "the typed address is opened once");
  assert.equal(navigations()[1].operation.input.url, "http://localhost:4000");
  assert.equal(await page.getByRole("button", { name: "Reload" }).isDisabled(), false);

  // Ten minutes without a byte: the one thing a person can do, with Try again.
  fixture.unready = { state: "getting", percent: 61, stalled: true, stuck: true };
  const line = page.locator(".wb-refused");
  await line.waitFor();
  assert.equal(await line.locator("p").innerText(), "Install Chrome on this computer to use the Browser.");
  await shot(page, "install-light");
  const before = navigations().length;
  await line.getByRole("button", { name: "Try again" }).focus();
  assert.equal(await page.evaluate(() => document.activeElement.matches(".wb-refused button")), true, "reachable by keyboard");
  await page.keyboard.press("Enter");
  while (navigations().length === before) await page.waitForTimeout(25);

  // Not enough room: what to free, nothing about a bar.
  fixture.unready = { state: "unavailable", why: "no_space" };
  await page.waitForFunction(() => document.querySelector(".wb-refused p").textContent.startsWith("Free up"));
  assert.equal(await line.locator("p").innerText(), "Free up 1 GB on this computer for the Browser.");
  fixture.unready = { state: "unavailable", why: "install" };
  await page.waitForFunction(() => document.querySelector(".wb-refused p").textContent.startsWith("Install Chrome"));

  // Every state in the dark and on a phone's width: the words fit, nothing runs outside.
  const ground = () => page.evaluate(() => getComputedStyle(document.querySelector(".wb-frame-host > .opening")).backgroundColor);
  const light = await ground();
  await page.evaluate(() => window.arkTheme.set("dark"));
  await page.waitForFunction((light) => getComputedStyle(document.querySelector(".wb-frame-host > .opening")).backgroundColor !== light, light);
  await page.waitForTimeout(400);
  await shot(page, "install-dark");
  fixture.unready = { state: "getting", percent: 30, stalled: false, stuck: false };
  await line.waitFor({ state: "hidden" });
  await shot(page, "getting-dark");
  await page.evaluate(() => window.arkTheme.set("light"));
  await page.setViewportSize({ width: 320, height: 640 });
  await page.waitForTimeout(300);
  const fits = async () => page.evaluate(() => {
    const view = document.documentElement.clientWidth;
    return [...document.querySelectorAll(".opening > *:not([hidden]), .wb-refused:not([hidden]) p, .wb-refused:not([hidden]) button")].every(el => {
      const r = el.getBoundingClientRect();
      return r.left >= 0 && r.right <= view;
    });
  });
  assert.equal(await fits(), true, "the bar fits 320 px");
  await shot(page, "getting-320");
  fixture.unready = { state: "unavailable", why: "install" };
  await line.waitFor();
  assert.equal(await fits(), true, "the line and its button fit 320 px");
  await shot(page, "install-320");
}
scenarios.browserget = browserget;

// An app's Settings pages come first, ARK's own after; Advanced holds the advanced sections
// (the app's, then ARK's Skills and Tool servers). A section added while Settings is open joins
// its page. Appearance › Dark darkens the page and is remembered. `ark.compose` fills the
// composer from any view and sends nothing.
async function settings(page) {
  // ARK's own sections register once the page is connected: wait for the Settings entry.
  await page.locator("#open-settings:not([hidden])").waitFor();
  await page.evaluate(() => window.ark.setting({ id: "keys", title: "Keys", render: (el) => el.append("the keys") }));
  await page.locator("#open-settings").click();
  assert.equal(await page.locator(".settings-title").innerText(), "Keys", "the app's section opens first");
  assert.equal(await page.locator(".settings-section").innerText(), "the keys");
  const rows = page.locator(".settings-list .nav-row:not([hidden])");
  await rows.nth(2).waitFor();
  assert.deepEqual(await rows.allInnerTexts(), ["Keys", "General", "Agents", "Usage", "Devices", "Advanced"]);

  await page.evaluate(() => window.ark.setting({ id: "look", title: "Look", render: (el) => el.append("the look") }));
  await page.evaluate(() => window.ark.setting({ id: "debug", title: "Debug", advanced: true, render: (el) => el.append("the debug") }));
  await page.evaluate(() => window.ark.openSettings("keys"));
  assert.deepEqual(await rows.allInnerTexts(), ["Keys", "Look", "General", "Agents", "Usage", "Devices", "Advanced"]);
  const parts = () => page.locator(".settings-part-title:visible").allInnerTexts();
  await rows.filter({ hasText: "Advanced" }).click();
  assert.deepEqual(await parts(), ["Debug", "Skills", "Tool servers"]);
  await page.evaluate(() => window.ark.openSettings("skills"));
  assert.equal(await page.locator(".settings-title").innerText(), "Advanced", "a section opens on its page");
  await page.evaluate(() => {
    window.ended = 0;
    window.ark.setting({ id: "startup", title: "Startup", page: "general", render: (el) => { el.append("the start"); return { dispose: () => window.ended++ }; } });
    window.ark.openSettings("startup");
  });
  assert.deepEqual(await parts(), ["Appearance", "Startup"]);

  // What every agent is told is kept as the person stops typing. Nothing always allowed: no list.
  await page.evaluate(() => window.ark.openSettings("instructions"));
  assert.equal(await page.evaluate(() => window.ended), 1, "the page left ends its sections");
  assert.deepEqual(await parts(), ["For every agent"]);
  const told = page.locator(".setting-text:enabled");
  await told.fill("Think of the user first.");
  await page.locator(".setting-said", { hasText: "Saved" }).waitFor();
  assert.equal(await page.evaluate(async () => (await window.ark.call("instructions")).text), "Think of the user first.");
  await told.fill("");
  await page.evaluate(() => window.ark.openSettings("keys"));
  await page.waitForFunction(async () => (await window.ark.call("instructions")).text === "");

  // The test page opens light (no app default, a light system); Dark is kept across a reload.
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "light");
  await page.locator(".app").evaluate((app) => {
    app.dataset.shell = "desktop";
    app.dataset.os = "macos";
    const root = document.documentElement.style;
    root.setProperty("--appearance-light-bg", "#fafaf7");
    root.setProperty("--appearance-light-accent", "#335eb7");
  });
  await page.locator(".settings-list .nav-row", { hasText: "General" }).click();
  assert.equal(await page.locator(".settings-section .appearance-choice").count(), 12);
  assert.equal(await page.locator('.appearance-settings [role="radiogroup"]').count(), 3);
  assert.equal(await page.locator(".appearance-settings :is(.appearance-mode-grid, .appearance-palette-grid) input:checked").count(), 2);
  assert.equal(await page.locator(".appearance-mode-grid .appearance-preview").count(), 3);
  assert.equal(await page.locator(".appearance-palette-grid .appearance-preview").count(), 7);
  assert.equal(await page.locator(".appearance-material-grid .appearance-preview").count(), 2);
  const brandedLight = await page.locator('.appearance-palette-grid .appearance-choice[data-palette="light"]').evaluate((choice) => ({
    background: getComputedStyle(choice.querySelector(".appearance-preview")).backgroundColor,
    accent: getComputedStyle(choice.querySelector(".appearance-preview-page i")).backgroundColor,
  }));
  assert.deepEqual(brandedLight, { background: "rgb(250, 250, 247)", accent: "rgb(51, 94, 183)" });
  await page.locator(".appearance-material-grid .appearance-choice", { hasText: "Translucent" }).click();
  assert.equal(await page.evaluate(() => document.documentElement.dataset.material), "translucent");
  assert.equal(await page.locator(".appearance-settings :is(.appearance-mode-grid, .appearance-palette-grid) input:checked").count(), 2);
  await page.locator(".appearance-mode-grid .appearance-choice", { hasText: "Dark" }).click();
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "dark");
  assert.equal(await page.evaluate(() => document.documentElement.dataset.colorScheme), "dark");
  assert.equal(await page.evaluate(() => document.activeElement?.value), "dark", "redrawing appearance preserves keyboard focus");
  const bg = () => page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  assert.equal(await bg(), "rgb(27, 27, 27)");
  await page.locator(".settings-section .appearance-choice", { hasText: "Dracula" }).click();
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "dracula");
  assert.equal(await page.evaluate(() => document.documentElement.dataset.colorScheme), "dark");
  assert.equal(await bg(), "rgb(40, 42, 54)");
  await page.locator(".appearance-mode-grid .appearance-choice", { hasText: "Light" }).click();
  await page.locator(".settings-section .appearance-choice", { hasText: "GitHub" }).click();
  assert.equal(await page.evaluate(() => document.documentElement.dataset.colorScheme), "light");
  await page.setViewportSize({ width: 360, height: 720 });
  const themeLayout = await page.locator(".appearance-settings").evaluate((group) => ({
    fits: group.scrollWidth <= group.clientWidth,
    targets: [...group.querySelectorAll("label")].map((label) => label.getBoundingClientRect().height),
  }));
  assert.equal(themeLayout.fits, true, "theme choices do not overflow a 360px window");
  assert.equal(themeLayout.targets.every((height) => height >= 40), true, "theme targets stay at least 40px tall");
  await page.locator('.appearance-palette-grid input[value="github"]').focus();
  await page.keyboard.press("End");
  assert.equal(await page.evaluate(() => window.arkTheme.choice()), "gruvbox-light");
  await page.setViewportSize({ width: 1100, height: 800 });
  await page.locator(".appearance-mode-grid .appearance-choice", { hasText: "Dark" }).click();
  await page.reload();
  await page.locator("#open-settings:not([hidden])").waitFor();
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "dracula");
  await page.evaluate(() => window.arkTheme.setMode("system"));
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "gruvbox-light");
  await page.emulateMedia({ colorScheme: "dark" });
  await page.waitForFunction(() => document.documentElement.dataset.theme === "dracula");
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "dracula", "system mode recalls the dark palette");
  await page.emulateMedia({ colorScheme: "light" });
  await page.waitForFunction(() => document.documentElement.dataset.theme === "gruvbox-light");
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "gruvbox-light", "system mode recalls the light palette");
  await page.evaluate(() => window.ark.setting({ id: "look", title: "Look", render: (el) => el.append("the look") }));
  await page.evaluate(() => window.ark.openSettings("look"));
  await page.locator(".settings-list .nav-row", { hasText: "Look" }).click();
  assert.equal(await page.locator(".settings-title").innerText(), "Look");
  assert.equal(await page.locator(".settings-section").innerText(), "the look");

  await page.evaluate(() => window.ark.compose("Set up a reviewer"));
  assert.equal(await page.locator("#scroller").isVisible(), true, "the conversation is in view");
  assert.equal(await page.locator("#input").inputValue(), "Set up a reviewer");
  await page.waitForTimeout(200);
  assert.equal(await page.locator(".user").count(), 0, "nothing was sent");
}
scenarios.settings = settings;

scenarios.search = async (page) => {
  const composer = page.locator("#input");
  await finished(page, () => composer.fill("A searchable chat").then(() => page.keyboard.press("Enter")));
  await composer.fill("Keep this draft");
  await composer.focus();
  await page.keyboard.press("Meta+Shift+f");
  const search = page.getByRole("combobox", { name: "Search chats and agents" });
  await search.waitFor();
  assert.equal(await search.getAttribute("aria-controls"), "chat-search-results");
  await page.locator('#chat-search-results[aria-busy="false"]').waitFor();
  const results = await page.locator("#chat-search-results").innerText();
  assert.match(results, /A searchable chat/);
  assert.match(results, /now/);
  assert.doesNotMatch(results, /ago is not defined/);
  assert.equal(await composer.inputValue(), "Keep this draft");
  await page.keyboard.press("Escape");
  assert.equal(await composer.evaluate((el) => document.activeElement === el), true, "closing search restores focus");
  assert.equal(await composer.inputValue(), "Keep this draft");
};

scenarios["startup-extension-failure"] = async (page) => {
  const failure = page.locator(".startup-failure");
  await failure.waitFor({ timeout: 7000 });
  assert.match(await failure.innerText(), /ARK could not finish opening/);
  await failure.locator("summary").click();
  assert.match(await failure.locator("pre").innerText(), /broken/);
  assert.equal(await page.locator("#app.ready").count(), 0, "the incomplete workspace never becomes ready");
  assert.equal(await page.locator("#input").count(), 0, "the incomplete composer is removed");
  const duplicate = await page.evaluate(() => {
    window.ark.extensionReady("duplicate");
    try {
      window.ark.extensionReady("duplicate");
      return "accepted";
    } catch (error) {
      return error.message;
    }
  });
  assert.match(duplicate, /twice/);
};

scenarios["late-extension"] = async (page) => {
  await page.locator("#app.ready").waitFor();
  assert.equal(await page.locator(".startup-failure").count(), 0);
};

// An app that draws the model picker: until a model is chosen the button asks for one, and
// sending opens the menu with the text kept. `ark.onSubmit` sees each message first and can
// take it; one it lets through is sent.
async function picker(page) {
  await page.evaluate(() => {
    window.picked = null;
    window.taken = [];
    window.ark.modelPicker({
      label: (model) => (window.picked ? `Picked ${window.picked}` : { text: "Choose model", missing: true }),
      render: (el, { close }) => el.append(window.ark.h("button.pick-m", { onclick: () => { window.picked = "m"; close(); window.ark.refreshModel(); } }, "m")),
    });
    window.ark.onSubmit((text) => {
      if (!text.startsWith("@")) return false;
      window.taken.push(text);
      return true;
    });
  });
  const chip = page.locator("#model-chip");
  await page.waitForFunction(() => document.getElementById("model-chip").textContent === "Choose model");
  assert.equal(await chip.getAttribute("data-missing"), "true");

  await page.locator("#input").fill("What do the notes say?");
  await page.keyboard.press("Enter");
  await page.locator(".popover .pick-m").waitFor();
  assert.equal(await page.locator("#input").inputValue(), "What do the notes say?", "the text waits");
  assert.equal(await page.locator(".user").count(), 0, "nothing was sent");

  await page.locator(".popover .pick-m").click();
  assert.equal(await chip.textContent(), "Picked m");
  assert.equal(await chip.getAttribute("data-missing"), "false");

  await page.locator("#input").fill("@writer draft it");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => window.taken.length === 1);
  assert.equal(await page.locator(".user").count(), 0, "the app took it");

  await finished(page, () => page.locator("#input").fill("What do the notes say?").then(() => page.keyboard.press("Enter")));
  assert.equal(await page.locator(".user").count(), 1);
}
scenarios.picker = picker;

// A model a joined computer lends and nobody lends: the turn ends in the words, and the model
// menu opens with the message kept in the composer (ADR 0149).
scenarios["model-away"] = async (page) => {
  await page.evaluate(() => {
    window.ark.modelPicker({
      label: () => "Lent",
      render: (el) => el.append(window.ark.h("button.pick-m", { type: "button" }, "m")),
    });
  });
  await page.locator("#input").fill("What do the notes say?");
  await page.keyboard.press("Enter");
  await page.locator(".popover .pick-m").waitFor();
  assert.equal(await page.locator("#input").inputValue(), "What do the notes say?", "the text is kept");
  assert.match(await page.locator(".notice.tone-error").first().textContent(), /No computer of yours is lending Claude/);
};

// An app module runs while the first hello is deliberately still in flight. `ark.ready()`
// wakes it once, after the applied summary has a complete resource location, and only then may
// its project-scoped call reach the host.
scenarios.ready = async (page) => {
  await page.waitForFunction(() => window.readyProbe?.graph);
  const probe = await page.evaluate(() => window.readyProbe);
  assert.equal(probe.before, null, "the app module did run before hello completed");
  assert.equal(probe.wakes, 1, "readiness wakes once");
  assert.equal(probe.calls, 1, "one scoped call runs after readiness");
  assert.ok(probe.after.location.runtime);
  assert.ok(probe.after.location.project);
  assert.ok(probe.after.location.session);
  assert.equal(probe.graph.project, probe.after.location.project);
};

// Settings › Tool servers: an MCP server is added from a typed command, shows its tools,
// joins the app's tools, and is removed with a second click. One that cannot start says why.
async function plugins(page) {
  await page.locator("#open-settings:not([hidden])").waitFor();
  await page.evaluate(() => window.ark.openSettings("plugins"));
  const servers = page.locator('.settings-section[data-id="plugins"]');
  await servers.locator(".plugin-list", { hasText: "No tool servers." }).waitFor();

  const input = servers.locator(".plugin-input");
  await input.fill(`echo python3 "${process.env.ARK_TEST_MCP}"`);
  await servers.locator(".plugin-add .btn.primary").click();
  const row = page.locator('.plugin-row[data-name="echo"]');
  await row.waitFor();
  assert.equal(await row.locator(".plugin-detail").innerText(), "2 tools: echo, stamp");
  assert.equal(await input.inputValue(), "", "the field empties once added");
  const tools = await page.evaluate(async () => (await window.ark.call("tools")).map((t) => t.name));
  assert.ok(tools.includes("echo.echo"), tools.join(","));

  await input.fill("bad /no/such/server");
  await servers.locator(".plugin-add .btn.primary").click();
  await servers.locator(".plugin-why", { hasText: "did not start" }).waitFor();
  assert.equal(await servers.locator(".plugin-row").count(), 1, "a server that failed is not listed");

  const remove = row.locator(".plugin-remove");
  await remove.click();
  assert.equal(await remove.innerText(), "Remove?");
  await remove.click();
  await row.waitFor({ state: "detached" });
  assert.equal(await servers.locator(".plugin-list").innerText(), "No tool servers.");
}
scenarios.plugins = plugins;

// Plugins is a global destination. An unavailable broker is a visible account state, never an
// empty search result, and Settings has no duplicate Plugins or Connections sections.
async function marketplace(page) {
  const destination = page.locator('#sidebar-views [data-view="marketplace"]');
  await destination.waitFor();
  assert.equal(await destination.getAttribute("aria-label"), "Plugins");
  await destination.click();
  assert.equal(await destination.getAttribute("aria-current"), "page");
  await page.locator('.market-row[data-id="capability:mail"]').waitFor();
  // The chat kept above a view for its approvals paints nothing over it.
  assert.deepEqual(
    await page.evaluate(() => [".chat-layout-leaf", ".chat-surface"].map((s) => {
      const style = getComputedStyle(document.querySelector(`.chat-workspace ${s}`));
      return [style.backgroundColor, style.boxShadow];
    })),
    [["rgba(0, 0, 0, 0)", "none"], ["rgba(0, 0, 0, 0)", "none"]],
  );
  // Only that chat: a chat in the side pane stays solid.
  assert.equal(
    await page.evaluate(() => {
      const paneChat = document.createElement("section");
      paneChat.className = "chat-surface";
      document.querySelector(".pane").append(paneChat);
      const solid = getComputedStyle(paneChat).backgroundColor !== "rgba(0, 0, 0, 0)";
      paneChat.remove();
      return solid;
    }),
    true,
  );
  assert.deepEqual(await page.locator(".market-row .market-copy strong").allInnerTexts(), ["Mail", "Calendar"]);
  const size = page.viewportSize();
  for (const [name, width] of [["wide", 1280], ["narrow", 480]]) {
    await page.setViewportSize({ width, height: 800 });
    await shot(page, `plugins-${name}`);
    const box = await page.locator(".market-search").boundingBox();
    const body = await page.locator(".marketplace").boundingBox();
    const sidebar = await page.locator(".sidebar, #sidebar").first().boundingBox().catch(() => null);
    assert.ok(box.x + box.width <= width - 8, `${name}: the search box ends inside the window`);
    assert.ok(body.x >= (sidebar ? sidebar.x + sidebar.width : 0) + 16 || width < 700, `${name}: the content keeps a gutter from the sidebar`);
  }
  await page.setViewportSize(size);
  assert.equal(await page.locator('.market-row[data-id="capability:mail"] .market-add').innerText(), "Connect");
  const search = page.locator(".market-search");
  await search.pressSequentially("Calendar");
  assert.equal(await search.inputValue(), "Calendar");
  assert.equal(await search.evaluate((input) => input === document.activeElement), true, "search keeps focus while filtering");
  assert.deepEqual(await page.locator(".market-row .market-copy strong").allInnerTexts(), ["Calendar"]);
  await search.fill("");
  const mail = page.locator('.market-row[data-id="capability:mail"]');
  await page.evaluate(() => {
    const call = window.ark.call;
    let release;
    window.__pluginConnect = { calls: 0, release: () => release?.() };
    window.ark.call = (name, params) => {
      if (name !== "capability_connect") return call(name, params);
      window.__pluginConnect.calls += 1;
      return new Promise((resolve, reject) => {
        release = () => call(name, params).then(resolve, reject);
      });
    };
    window.__restoreArkCall = () => { window.ark.call = call; };
  });
  await mail.getByRole("button", { name: "Connect Mail" }).click();
  await mail.getByRole("button", { name: "Connect Mail" }).click({ force: true });
  assert.equal(await page.evaluate(() => window.__pluginConnect.calls), 1, "one connection starts while authorization is pending");
  assert.equal(await mail.locator(".market-add").innerText(), "Connecting…");
  assert.equal(await mail.locator(".market-add").isDisabled(), true);
  await page.evaluate(() => { window.__restoreArkCall(); window.__pluginConnect.release(); });
  await page.waitForFunction(() => document.querySelector('.market-row[data-id="capability:mail"]')?.textContent.includes("Connected"), null, { timeout: 15000 });
  await mail.getByRole("button", { name: "View Mail" }).click();
  await page.evaluate(() => {
    const call = window.ark.call;
    window.ark.call = (name, params) => name === "capabilities" ? Promise.reject(new Error("offline")) : call(name, params);
    window.__restoreArkCall = () => { window.ark.call = call; };
  });
  await destination.click();
  await page.getByText("Some plugins could not be loaded.").waitFor();
  assert.equal(await page.getByRole("button", { name: "Retry" }).count() > 0, true);
  await page.evaluate(() => window.__restoreArkCall());
  await page.getByRole("button", { name: "Disconnect" }).click();
  await page.getByRole("button", { name: "Back" }).click();
  await page.locator('.market-row[data-id="capability:mail"] .market-add').waitFor();
  await page.evaluate(() => window.ark.openSettings());
  assert.equal(await page.locator('.settings-list .nav-row', { hasText: /^Plugins$/ }).count(), 0);
  assert.equal(await page.locator('.settings-list .nav-row', { hasText: /^Connections$/ }).count(), 0);
}
scenarios.marketplace = marketplace;

// Built-in capabilities remain enabled even though Connections is no longer a Settings page.
async function capabilities(page) {
  await page.locator("#open-settings:not([hidden])").waitFor();
  await page.evaluate(() => window.ark.openSettings());
  assert.equal(await page.locator('.settings-list .nav-row', { hasText: /^Connections$/ }).count(), 0);
  await page.waitForFunction(() => window.ark.summary()?.location);
  const tools = await page.evaluate(async () => (await window.ark.call("tools")).map((t) => t.name));
  assert.ok(tools.includes("web.search"), tools.join(","));
}
scenarios.capabilities = capabilities;

// An agent asks for Mail mid-task: the card names the need and offers Connect or Not now;
// connecting signs in (the test plays the browser) and the turn goes on to the send, which
// asks nothing in Auto (a chat starts there, ADR 0107), then answers.
async function connectMidTask(page) {
  await page.locator("#input").fill("Email Bob that the report is ready");
  await page.keyboard.press("Enter");
  const card = page.locator(".approval").first();
  await card.waitFor();
  assert.equal(await card.locator(".approval-title").innerText(), "ARK needs this to finish:");
  assert.match(await card.locator(".approval-summary").innerText(), /^Connect Google so ARK can send email from your account/);
  const buttons = (await card.locator(".approval-actions button").allInnerTexts()).map((t) => t.split("\n")[0]);
  assert.deepEqual(buttons, ["Connect", "Not now"]);
  await card.locator('button[data-decision="allow_once"]').click();
  // Connecting asks at every call; the send after it does not.
  await page.locator(".agent", { hasText: "Sent the report to Bob." }).waitFor({ timeout: 15000 });
  assert.equal(await page.locator(".approval:not(.decided)").count(), 0, "the send asked nothing");
}
scenarios["connect-mid-task"] = connectMidTask;

// An approval offers "Always allow this". After it, the same action runs without a card,
// Settings › Permissions lists the grant, and removing it brings the card back.
async function grants(page) {
  await manual(page);
  const ask = (text) => page.locator("#input").fill(text).then(() => page.keyboard.press("Enter"));
  await finished(page, async () => {
    await ask("Save the notes");
    const card = page.locator(".approval").first();
    await card.waitFor();
    const buttons = (await card.locator(".approval-actions button").allInnerTexts()).map((t) => t.split("\n")[0]);
    assert.deepEqual(buttons, ["Allow", "Not now"]);
    assert.equal(await card.locator(".approval-always").innerText(), "Always allow this");
    await card.locator('button[data-decision="allow_always"]').click();
  });
  const cards = await page.locator(".approval").count();
  await finished(page, () => ask("Save them again"));
  assert.equal(await page.locator(".approval").count(), cards, "the second save asked nothing");
  await page.locator(".agent", { hasText: "Saved again." }).waitFor();

  await page.evaluate(() => window.ark.openSettings("permissions"));
  const row = page.locator('.grant-row[data-class="notes.save"]');
  await row.waitFor();
  await row.locator(".plugin-remove").click();
  await row.waitFor({ state: "detached" });
  await page.evaluate(() => window.ark.openSettings("permissions"));

  await page.locator("#open-settings").waitFor();
  await page.keyboard.press("Escape");
  await page.evaluate(() => window.ark.compose(""));
  await ask("And once more");
  await page.locator(".approval:not(.decided)").waitFor({ timeout: 15000 });
  await page.locator('.approval:not(.decided) button[data-decision="allow_once"]').click();
}
scenarios.grants = grants;

// Settings › Skills lists the store's skill, and Add opens the Terminal in the project folder
// with the install command typed, unsent.
async function skills(page) {
  await page.locator("#open-settings:not([hidden])").waitFor();
  await page.evaluate(() => window.ark.openSettings("skills"));
  const row = page.locator('.skill-row[data-name="release-notes"]');
  await row.waitFor();
  assert.match(await row.innerText(), /All projects/);
  assert.match(await row.innerText(), /Write release notes/);
  await page.locator(".skill-pkg").fill("vercel-labs/agent-skills");
  await page.locator(".skill-add .btn.primary").click();
  await page.locator(".xterm-rows", { hasText: "npx skills add vercel-labs/agent-skills" }).waitFor();
}
scenarios.skills = skills;

// On Windows the same page reads the Windows way: Ctrl in every shortcut label, and Ctrl (not
// the Windows key) runs them. The system is the one the browser reports.
async function windows(page) {
  await page.locator("#input").waitFor();
  assert.equal(await page.locator("#app").getAttribute("data-os"), "windows");
  assert.equal(await page.locator("#new-agent").getAttribute("title"), "New chat (Ctrl+N)");
  assert.match(await page.locator("#reveal-sidebar").getAttribute("title"), /\(Ctrl\+B\)/);
  assert.equal(await page.locator("body").evaluate((b) => b.innerHTML.includes("⌘")), false, "no ⌘ left");
  await page.keyboard.press("Control+k");
  await page.locator(".palette-input").waitFor();
}
scenarios.windows = windows;

// A ticket given to an agent and at work, its panel open from Now.
async function ticketAtWork(page) {
  await page.evaluate(async () => {
    const { ark } = window;
    ark.view({ id: "agents", title: "Agents", nav: false, agentConversation: true, render() {} });
    await ark.call("spawn_agent", { spec: { name: "writer", title: "Writer", role: "keeps the site" } });
    const { id } = await ark.call("board_add", { title: "Put the new prices on the site" });
    await ark.call("board_give", { item: id, agent: "writer" });
    ark.openView("now");
  });
  const row = page.getByRole("region", { name: "Working" }).locator(".now-row", { hasText: "Put the new prices" });
  await row.click();
  const panel = page.locator("#pane .task-panel");
  await panel.getByText("Reading the price list, then I update the page.").waitFor();
  return panel;
}

// A ticket followed from Now while it runs and after it ends.
async function nowTicket(page) {
  const panel = await ticketAtWork(page);
  assert.equal(await panel.locator(".task-panel-title").inputValue(), "Put the new prices on the site");
  const ticket = async () => (await page.evaluate(() => window.ark.call("board"))).items.find((w) => w.title === "Put the new prices on the site");
  assert.deepEqual([(await ticket()).state, (await ticket()).owner], ["doing", "writer"], "at work on the board too");
  await shot(page, "now-ticket-working");
  await page.getByRole("region", { name: "Done today" }).locator(".now-item, .now-row", { hasText: "Put the new prices" }).first().waitFor();
  assert.equal((await ticket()).state, "done");
  await panel.getByText("Reading the price list, then I update the page.").waitFor();
  await shot(page, "now-ticket-done");
}
scenarios["now-ticket"] = nowTicket;

// A comment on the ticket is said in the chat of the run at work on it.
async function nowTicketSay(page) {
  const panel = await ticketAtWork(page);
  const box = panel.getByRole("textbox", { name: "Comment" });
  await box.fill("Use the winter prices.");
  const send = panel.getByRole("button", { name: "Send comment" });
  // A computer that does not answer: the words stay in the box, and it says so.
  await page.route("**/rpc", (route) => (route.request().postData()?.includes("winter prices") ? route.abort() : route.fallback()));
  await send.click();
  await panel.getByRole("status").getByText("Not sent. Try again.").waitFor();
  assert.equal(await box.inputValue(), "Use the winter prices.");
  await shot(page, "now-ticket-unsent");
  await page.unroute("**/rpc");
  await send.click();
  await panel.locator(".work-comment", { hasText: "Use the winter prices." }).waitFor();
  assert.equal(await box.inputValue(), "");
  for (const width of [1180, 390]) for (const colorScheme of ["light", "dark"]) {
    await page.setViewportSize({ width, height: 800 });
    await page.emulateMedia({ colorScheme });
    await shot(page, `talk-${width}-${colorScheme}`);
  }
  await page.setViewportSize({ width: 1180, height: 800 });
  // The chat of the run holds what was written, and the agent answers it there.
  await page.waitForFunction(async () => {
    const agent = (await window.ark.call("agents")).find((a) => a.name === "writer");
    const chat = JSON.stringify(await window.ark.call("transcript", { session: agent.session }));
    return chat.indexOf("Done with the winter prices.") > chat.indexOf("Use the winter prices.") && chat.includes("Use the winter prices.");
  }, null, { polling: 500 });
}
scenarios["now-ticket-say"] = nowTicketSay;

const NARRATION = "Reading the notes slowly, one line at a time, so that a window can reload in between. ".repeat(3).trim();

// Scripts that run before the page, for scenarios that replace a browser API.
const inits = {
  dictation: () => {
    const track = { stop() { window.__trackStopped = true; } };
    Object.defineProperty(navigator, "mediaDevices", { value: { getUserMedia: async () => ({ getTracks: () => [track] }) }, configurable: true });
    window.AudioContext = class {
      constructor() { this.sampleRate = 48000; }
      createMediaStreamSource() { return { connect() {}, disconnect() {} }; }
      createScriptProcessor() {
        const node = { connect() {}, disconnect() {}, onaudioprocess: null };
        window.__dictationNode = node;
        return node;
      }
      close() { return Promise.resolve(); }
      get destination() { return {}; }
    };
    window.__TestAudio = window.AudioContext;
    window.__TestMedia = navigator.mediaDevices;
  },
  // The window on a runtime it visits (ADR 0029): Tauri defines `__TAURI__` there too.
  visit: () => {
    window.__TAURI__ = {};
  },
  // The browser says it runs on Windows.
  windows: () => {
    Object.defineProperty(navigator, "platform", { get: () => "Win32" });
    Object.defineProperty(navigator, "userAgentData", { get: () => ({ platform: "Windows" }) });
  },
  // An EventSource that always fails, and timers that fire at once (recording how long the
  // page asked to wait) so ten backoffs take milliseconds.
  backoff: () => {
    window.__es = { opened: 0, delays: [] };
    const realTimeout = window.setTimeout.bind(window);
    window.setTimeout = function arkTestTimeout(fn, ms, ...a) {
      // Only the transport's reconnect waits are compressed and recorded. The caller is the
      // frame after this one (V8 starts its stack with an "Error" line, WebKit does not).
      const frames = (new Error().stack || "").split("\n");
      const caller = frames[frames.findIndex((f) => f.includes("arkTestTimeout")) + 1] || "";
      if (ms >= 500 && caller.includes("transport.js")) {
        window.__es.delays.push(ms);
        return realTimeout(fn, 1, ...a);
      }
      return realTimeout(fn, ms, ...a);
    };
    window.EventSource = class {
      constructor() {
        window.__es.opened += 1;
        realTimeout(() => this.onerror && this.onerror(new Event("error")), 1);
      }
      close() {}
    };
  },
};

let dictationFixture;
scenarios.dictation = async (page) => {
  const fixtureWait = async (predicate) => {
    for (let i = 0; i < 200 && !predicate(); i++) await page.waitForTimeout(10);
    assert.ok(predicate(), "dictation transport settled");
  };
  const chooseServer = async () => {
    await page.locator("#place-chip").click();
    await page.locator(".places-pop.open").getByText("vps", { exact: true }).click();
    await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "ready");
  };
  const sample = () => page.evaluate(() => window.__dictationNode.onaudioprocess({ inputBuffer: { getChannelData: () => new Float32Array(9600).fill(0.15) } }));
  const input = page.locator("#input");
  const mic = page.locator("#dictate");
  await mic.waitFor();
  assert.equal(await mic.isDisabled(), true, "dictation waits for runtime availability");
  dictationFixture.releaseStatus();
  await page.waitForFunction(() => !document.querySelector("#dictate")?.disabled);
  assert.equal(await mic.getAttribute("aria-label"), "Start dictation");
  await input.fill("Hola 👋 mundo");
  await input.evaluate((el) => { el.focus(); el.setSelectionRange(7, 7); el.dispatchEvent(new Event("select")); });
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "recording");
  await page.evaluate(() => {
    const samples = new Float32Array(9600).fill(0.15);
    window.__dictationNode.onaudioprocess({ inputBuffer: { getChannelData: () => samples } });
  });
  await mic.click();
  await page.locator("#dictation-status", { hasText: "Audio could not reach" }).waitFor();
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "recording");
  await page.evaluate(() => {
    const samples = new Float32Array(9600).fill(0.15);
    window.__dictationNode.onaudioprocess({ inputBuffer: { getChannelData: () => samples } });
  });
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "ready" && document.querySelector("#input").value.includes("Texto dictado."));
  assert.equal(await page.locator("#dictation-status").isVisible(), false, "a finished dictation leaves no label");
  assert.equal(await input.inputValue(), "Hola 👋 Texto dictado. mundo", "UTF-16 caret and every draft character are preserved");
  assert.equal(await page.evaluate(() => window.__trackStopped), true, "the microphone is released");
  assert.equal(await input.evaluate((el) => el === document.activeElement), true, "completion does not steal focus");

  // The words appear while the person talks, where the transcript will land, and the final
  // text replaces them. Typing waits so a preview never overwrites what was typed.
  await input.evaluate((el) => { el.focus(); el.setSelectionRange(4, 4); el.dispatchEvent(new Event("select")); });
  const before = await input.inputValue();
  dictationFixture.previewText = "hola";
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "recording");
  assert.equal(await input.evaluate((el) => el.readOnly), true, "typing waits while listening");
  assert.equal(await page.locator("#dictation-status").isVisible(), false, "listening has no label");
  for (let i = 0; i < 3; i++) await sample();
  await page.waitForFunction(() => document.querySelector("#input").value.includes("hola"));
  dictationFixture.previewText = "hola mundo";
  await page.waitForFunction(() => document.querySelector("#input").value.includes("hola mundo"));
  assert.equal(await input.inputValue(), `${before.slice(0, 4)} hola mundo${before.slice(4)}`, "the preview stands at the caret");
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "ready");
  assert.equal(await input.inputValue(), `${before.slice(0, 4)} Texto dictado.${before.slice(4)}`, "the final text replaces the preview");
  assert.equal(await input.evaluate((el) => el.readOnly), false, "typing works again");
  dictationFixture.previewText = "";
  await input.fill(before);

  await page.evaluate(() => { window.__trackStopped = false; });
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "recording");
  await page.evaluate(() => dispatchEvent(new Event("pagehide")));
  assert.equal(await page.evaluate(() => window.__trackStopped), true, "hiding the page releases the microphone");

  await page.evaluate(() => {
    window.__trackStopped = false;
    const track = { stop() { window.__trackStopped = true; } };
    Object.defineProperty(navigator, "mediaDevices", { value: { getUserMedia: async () => ({ getTracks: () => [track] }) }, configurable: true });
    window.AudioContext = class { constructor() { throw new Error("audio setup failed"); } };
  });
  await mic.click();
  await page.locator("#dictation-status", { hasText: "could not be transcribed" }).waitFor();
  assert.equal(await page.evaluate(() => window.__trackStopped), true, "audio setup failure releases the microphone");

  await page.evaluate(() => Object.defineProperty(navigator, "mediaDevices", { value: { getUserMedia: async () => { throw new DOMException("denied", "NotAllowedError"); } }, configurable: true }));
  await mic.click();
  await page.locator("#dictation-status", { hasText: "Microphone access is off" }).waitFor();
  assert.equal(await input.inputValue(), "Hola 👋 Texto dictado. mundo", "a permission error preserves the draft");

  await page.evaluate(() => {
    window.AudioContext = window.__TestAudio;
    Object.defineProperty(navigator, "mediaDevices", { value: window.__TestMedia, configurable: true });
    window.__trackStopped = false;
  });
  dictationFixture.failBegin = true;
  await mic.click();
  await page.locator("#dictation-status", { hasText: "Audio could not reach" }).waitFor();
  assert.equal(await page.evaluate(() => window.__trackStopped), true, "Begin failure stops capture without waiting for Stop");
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "recording");
  await page.evaluate(() => window.__dictationNode.onaudioprocess({ inputBuffer: { getChannelData: () => new Float32Array(9600).fill(0.15) } }));
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "ready");
  await shot(page, "dictation-complete");
  await page.setViewportSize({ width: 390, height: 800 });
  await page.emulateMedia({ colorScheme: "dark", reducedMotion: "reduce" });
  await page.evaluate(() => window.arkTheme.set("dark"));
  if (await page.locator("#app").getAttribute("data-drawer") !== "open") await page.locator("#reveal-sidebar").click();
  await page.keyboard.press("ControlOrMeta+b");
  await page.waitForFunction(() => document.querySelector(".sidebar").getBoundingClientRect().right <= 0);
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false, "dictation keeps the narrow composer within the window");
  await shot(page, "dictation-narrow-dark");
  await page.setViewportSize({ width: 1100, height: 800 });
  await page.emulateMedia({ colorScheme: "light", reducedMotion: "no-preference" });
  await page.evaluate(() => window.arkTheme.set("light"));

  // Stop before the first recording poll. First-use download progress must still appear,
  // then change to Transcribing when preparation finishes.
  dictationFixture.downloading = true;
  dictationFixture.finishWait = new Promise((resolve) => { dictationFixture.releaseFinish = resolve; });
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "recording");
  await sample();
  await mic.click();
  await page.locator("#dictation-status", { hasText: "Downloading speech model" }).waitFor();
  dictationFixture.downloading = false;
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "finishing" && document.querySelector("#dictation-status").hidden);
  dictationFixture.releaseFinish();
  dictationFixture.finishWait = null;
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "ready");

  // A chat on another computer: the ARK that serves this page still reads the recording.
  await chooseServer();
  await input.fill("");
  let from = dictationFixture.seen.length;
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "recording");
  await sample();
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#input").value === "Texto dictado.");
  const sent = dictationFixture.seen.slice(from);
  assert.ok(sent.some((r) => r.method === "dictation_finish"), "the recording was read");
  assert.ok(sent.every((r) => r.place === undefined && r.runtime === undefined), "no call names another computer");
  await input.fill("");

  // Leaving a chat while it records or transcribes keeps the words in that chat's draft, once
  // and without the preview. The next chat is free at once.
  const session = () => page.evaluate(() => window.ark.summary().session.id);
  const draftOf = (id) => page.evaluate((id) => Object.keys(localStorage).filter((k) => k.startsWith("ark-draft:") && k.endsWith(`:${id}`)).map((k) => localStorage.getItem(k)).join(""), id);
  const newChat = async () => {
    const before = await session();
    await page.evaluate(() => window.ark.newSession());
    await page.waitForFunction((id) => window.ark.summary()?.session?.id !== id, before);
  };
  // Once in a box with words, once in an empty one.
  for (const [stopFirst, written] of [[false, "Antes"], [true, ""]]) {
    await input.fill(written);
    const first = await session();
    dictationFixture.previewText = "hola";
    dictationFixture.finishWait = new Promise((resolve) => { dictationFixture.releaseFinish = resolve; });
    await mic.click();
    await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "recording");
    for (let i = 0; i < 3; i++) await sample();
    await page.waitForFunction(() => document.querySelector("#input").value.includes("hola"));
    if (stopFirst) await mic.click();
    await newChat();
    assert.equal(await page.evaluate(() => window.__trackStopped), true, "leaving the chat releases the microphone");
    assert.equal(await mic.getAttribute("data-state"), "ready", "the next chat does not wait");
    assert.equal(await input.evaluate((el) => el.readOnly), false, "and takes typing");
    assert.equal(await input.inputValue(), "");
    assert.equal(await draftOf(first), written, "no preview is saved");
    await input.fill("Otro");
    const second = await session();
    dictationFixture.releaseFinish();
    dictationFixture.finishWait = null;
    await fixtureWait(() => dictationFixture.active.size === 0);
    await page.waitForFunction((id) => Object.keys(localStorage).some((k) => k.endsWith(`:${id}`) && localStorage.getItem(k).includes("Texto")), first);
    assert.equal(await draftOf(first), written ? `${written}\nTexto dictado.` : "Texto dictado.", "the words are in the chat they were said in");
    assert.equal(await input.inputValue(), "Otro", "the other chat is untouched");
    assert.equal(await draftOf(second), "Otro");
    await input.fill("");
  }
  dictationFixture.previewText = "";

  // Text another screen puts in the box does not end a recording.
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "recording");
  await sample();
  await page.evaluate(() => window.ark.compose("Puesto"));
  assert.equal(await mic.getAttribute("data-state"), "recording");
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#input").value === "Puesto Texto dictado.");

  // Whatever saved the box while words were in it: leaving saves it again without them.
  dictationFixture.previewText = "hola";
  await input.fill("Antes");
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "recording");
  for (let i = 0; i < 3; i++) await sample();
  await page.waitForFunction(() => document.querySelector("#input").value.includes("hola"));
  await page.evaluate(() => {
    const box = document.querySelector("#input");
    window.__saved = [];
    box.addEventListener("input", () => window.__saved.push(box.value));
    box.dispatchEvent(new Event("input"));
  });
  assert.equal(await draftOf(await session()), "Antes", "a save while listening keeps no half-heard words");
  await newChat();
  assert.ok((await page.evaluate(() => window.__saved)).includes("Antes"), "the box is saved again, without the half-heard words");
  await fixtureWait(() => dictationFixture.active.size === 0);
  await input.fill("");

  // A line another part adds while listening saves the box: never with the half-heard words.
  dictationFixture.previewText = "hola";
  await input.fill("Antes");
  const saved = await session();
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "recording");
  for (let i = 0; i < 3; i++) await sample();
  await page.waitForFunction(() => document.querySelector("#input").value.includes("hola"));
  await page.evaluate(() => window.ark.compose("Puesto", { append: true }));
  await newChat();
  await page.waitForFunction((id) => Object.keys(localStorage).some((k) => k.endsWith(`:${id}`) && localStorage.getItem(k).includes("Texto")), saved);
  assert.ok(!(await draftOf(saved)).includes("hola"), `no half-heard words are kept: ${await draftOf(saved)}`);
  dictationFixture.previewText = "";

  // A chat that is no longer on screen does not keep the microphone open.
  await input.fill("");
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "recording");
  await sample();
  await page.evaluate(() => { window.__trackStopped = false; document.querySelector("#dictate").parentElement.style.display = "none"; });
  await page.waitForFunction(() => window.__trackStopped, null, { timeout: 3000 });
  await page.evaluate(() => { document.querySelector("#dictate").parentElement.style.display = ""; });
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "ready");
  await input.fill("");

  // Words left behind for the first screen start its empty box.
  assert.equal(await page.evaluate(async () => {
    const { firstScreen } = await import(new URL("first.js", [...document.scripts].find((s) => s.src.endsWith("app.js")).src).href);
    const screen = firstScreen(window.ark, { location: () => window.ark.summary().location, start: async () => false });
    screen.captureOrigin().appendDraft("Texto dictado.", [], true);
    return screen.el.querySelector("textarea").value;
  }), "Texto dictado.");

  // Text a chat view puts in its box while listening goes under what was written, not under the preview.
  dictationFixture.previewText = "hola";
  await page.evaluate(async () => {
    const { writerAt } = await import(new URL("chat-view.js", [...document.scripts].find((s) => s.src.endsWith("app.js")).src).href);
    const el = document.createElement("div");
    el.id = "other-chat";
    el.style.cssText = "position:fixed;inset:0;z-index:999;background:white";
    document.body.append(el);
    window.__view = window.ark.chatView(el, { submit() {} });
    window.__writer = writerAt(el);
  });
  const other = page.locator("#other-chat");
  await page.waitForFunction(() => document.querySelector("#other-chat .dictate")?.disabled === false);
  await other.locator(".dictate").click();
  await page.waitForFunction(() => document.querySelector("#other-chat .dictate").dataset.state === "recording");
  for (let i = 0; i < 3; i++) await sample();
  await page.waitForFunction(() => document.querySelector("#other-chat textarea").value.includes("hola"));
  assert.equal(await page.evaluate(() => window.__view.written()), "", "the preview is not written yet");
  await page.evaluate(() => window.__writer("quote"));
  await other.locator(".dictate").click();
  await page.waitForFunction(() => document.querySelector("#other-chat textarea").value.includes("Texto"));
  assert.equal(await other.locator("textarea").inputValue(), "quote Texto dictado.");
  await page.evaluate(() => { window.__view.dispose(); document.querySelector("#other-chat").remove(); });
  dictationFixture.previewText = "";

  // Begin still on its way when the person leaves: nothing was heard, so nothing is kept.
  dictationFixture.beginWait = new Promise((resolve) => { dictationFixture.releaseBegin = resolve; });
  await input.fill("");
  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "recording");
  await newChat();
  dictationFixture.releaseBegin();
  dictationFixture.beginWait = null;
  await fixtureWait(() => dictationFixture.active.size === 0);
  assert.equal(await input.inputValue(), "", "a late upload cannot alter the next chat's draft");

  await mic.click();
  await page.waitForFunction(() => document.querySelector("#dictate")?.dataset.state === "recording");
  await page.evaluate(() => dispatchEvent(new Event("pagehide")));
};

// A chat keeps working when the person opens another: its question waits in the tray with the
// chat's name, the sidebar marks it, the new chat runs its own turn, and the first one's answer
// is there when the person goes back.
async function background(page) {
  await page.locator("#app.ready").waitFor();
  await manual(page);
  await page.locator("#input").fill("Save the notes for later, please");
  await page.locator("#input").press("Enter");
  const question = page.locator("#thread .approval");
  await question.waitFor();
  const first = await page.evaluate(() => window.ark.summary().session.id);

  await page.locator("#new-agent").click();
  await page.waitForFunction((id) => window.ark.summary().session.id !== id, first);
  const tray = page.locator("#asks .approval");
  await tray.waitFor();
  assert.match(await tray.innerText(), /^In /, "the tray says which chat asks");
  assert.equal(await page.locator("#thread .approval").count(), 0);
  const ark = page.locator('#agents .agent-btn[data-key="ark"]');
  await ark.locator('.agent-mark[data-mark="asking"]').waitFor();
  // The built-in assistant carries the app's name.
  assert.match(await ark.getAttribute("aria-label"), /^.+, needs you$/);
  assert.equal(await page.locator("#app").getAttribute("data-running"), "false", "the new chat is free");

  await finished(page, () => page.locator("#input").fill("And a second question?").then(() => page.keyboard.press("Enter")));
  assert.deepEqual(await shape(page), ["answer: Second answer."]);

  await tray.locator('button[data-decision="allow_once"]').click();
  await ark.locator('.agent-mark[data-mark="asking"]').waitFor({ state: "detached" });
  assert.equal(await page.locator("#asks .approval").count(), 0);
  assert.deepEqual(await shape(page), ["answer: Second answer."], "the other chat's answer stays out");

  // A chat still running its first turn is a recent chat.
  await page.locator(".identity-chats-btn").click();
  await page.locator(`.recent-menu .recent-row[data-id="${first}"]`).click();
  await page.waitForFunction((id) => window.ark.summary().session.id === id, first);
  await page.locator(".turn.stored .answer", { hasText: "Saved the notes." }).waitFor();
}
scenarios.background = background;

// A chat that asks asks once a turn to use the computer (ADR 0128): the yes covers the look and
// the click after it. The pill shows who uses it, and Stop takes it back: the click then fails while
// another question waits, and the pill goes away.
async function computer(page) {
  const pill = page.locator("#computer-use");
  assert.equal(await pill.isVisible(), false, "nothing shows while nobody uses it");
  assert.equal((await page.evaluate(() => window.ark.setExecutionMode("manual"))).execution_mode, "manual");
  await page.locator("#input").fill("Save my note in Notes, please");
  await page.keyboard.press("Enter");
  const look = page.locator("#thread .approval:not(.decided)");
  await look.waitFor();
  assert.match(await look.innerText(), /use your computer/);
  assert.match(await look.innerText(), /Looking at Notes/);
  assert.deepEqual(await look.locator(".approval-actions button").allInnerTexts().then((t) => t.map((x) => x.split("\n")[0].trim())), ["Allow", "Not now"]);
  await look.locator('button[data-decision="allow_once"]').click();
  const save = page.locator("#thread .approval:not(.decided)");
  await save.waitFor();
  assert.doesNotMatch(await save.innerText(), /computer/, "the next question is not the computer's");
  await pill.waitFor();
  assert.match(await pill.innerText(), /ARK is using your computer/);
  await pill.locator("button", { hasText: "Stop" }).click();
  await pill.waitFor({ state: "hidden" });
  const done = page.evaluate(() => new Promise((ok) => window.ark.on("ark:turn_finished", ok)));
  await save.locator('button[data-decision="deny"]').click();
  await done;
  await page.locator(".answer", { hasText: "took the computer back" }).waitFor();
  assert.equal(await pill.isVisible(), false);
}
scenarios.computer = computer;

// ADR 0042, ADR 0131: the picture the agent took shows under the turn's folded steps, in sight
// after the turn. An Auto chat asks nothing to use
// the computer (ADR 0128): the person's message asked for the work.
async function computerPicture(page) {
  const done = page.evaluate(() => new Promise((ok) => window.ark.on("ark:turn_finished", ok)));
  await page.locator("#input").fill("Press Save in Notes");
  await page.keyboard.press("Enter");
  await done;
  assert.equal(await page.locator("#thread .approval").count(), 0, "nothing asked");
  const shot = page.locator(".turn .act-shot img").last();
  await shot.waitFor({ state: "visible" });
  assert.equal(await shot.evaluate((img) => !!img.closest(".work")), false, "outside the folded steps");
}
scenarios["computer-picture"] = computerPicture;

// The window on a runtime it visits (ADR 0029): the page talks HTTP but leaves room for the
// window's controls, and `ark.openLocal()` loads the address the window catches to go back to
// its own page. An app's row sits above the projects.
async function visit(page) {
  assert.equal(await page.locator("#app").getAttribute("data-shell"), "desktop");
  assert.equal(await page.evaluate(() => typeof window.__TAURI__.core), "undefined");
  assert.ok(await page.evaluate(() => window.ark.call("hello")), "the page talks to its runtime over HTTP");
  const fixture = await destinationBrowserFixture(page);
  const location = await page.evaluate(() => window.ark.summary().location);
  await page.evaluate(() => window.ark.openPanel("browser", { locator: "http://localhost:3000/home" }));
  await page.locator("img.remote-browser[src^='data:image/png']").waitFor();
  assert.equal(await page.locator("iframe.wb-frame").count(), 0);
  const navigate = fixture.calls.find(call => call.operation.kind === "browser_navigate");
  assert.deepEqual(navigate.ref.location, location);
  assert.equal(navigate.operation.input.url, "http://localhost:3000/home");
  await page.evaluate(() => window.ark.sidebar({ id: "place", render: (el) => el.append("This Mac · Cloud") }));
  const row = page.locator("#sidebar-ext .sidebar-item[data-id=place]");
  await row.waitFor();
  assert.equal(await row.innerText(), "This Mac · Cloud");
  // Above the agents.
  const [r, p] = await Promise.all([row.boundingBox(), page.locator("#agents").boundingBox()]);
  assert.ok(r.y < p.y, "the row is above the agents");
  let asked = null;
  await page.route("https://ark-local.invalid/**", (route) => {
    asked = route.request().url();
    route.abort();
  });
  await page.evaluate(() => window.ark.openLocal());
  for (let i = 0; !asked; i++) {
    assert.ok(i < 50, "ark.openLocal() did not ask for the window's own page");
    await page.waitForTimeout(50);
  }
  assert.equal(asked, "https://ark-local.invalid/");
}
scenarios.visit = visit;

// An app's action on a project: an item in the chat's Folder menu (its details), given the project.
async function projectAction(page) {
  await page.evaluate(() => {
    window.ark.action({
      id: "copy", label: "Copy elsewhere", where: "project",
      when: ({ project }) => project.id === window.ark.summary().project.id,
      run: ({ project }) => { window.copied = project.name; },
    });
  });
  await page.locator("#session-title .identity-title-btn").click();
  await page.locator('#pane .identity-row[data-row="folder"]').click();
  const item = page.locator(".popover .menu-item", { hasText: "Copy elsewhere" });
  await item.waitFor();
  await item.click();
  assert.equal(await page.evaluate(() => window.copied), await page.evaluate(() => window.ark.summary().project.name));
  assert.equal(await page.locator(".popover.open").count(), 0, "the menu closes");
}
scenarios["project-action"] = projectAction;

// New chat in another folder: the chat belongs to the folder the person chose.
async function projectNewChat(page) {
  const before = await page.evaluate(() => window.ark.summary());
  await page.evaluate(() => window.ark.call("add_project", { name: "Other project" }));
  await page.evaluate((project) => window.ark.call("open_project", { id: project }), before.project.id);
  await page.waitForFunction((project) => window.ark.summary().project.id === project, before.project.id);
  const other = await page.evaluate(() => window.ark.call("projects").then((projects) => projects.find((p) => p.name === "Other project").id));
  await page.evaluate((id) => window.ark.newSession(id), other);
  await page.waitForFunction((session) => window.ark.summary().session.id !== session, before.session.id);
  assert.equal(await page.evaluate(() => window.ark.summary().project.name), "Other project");
}
scenarios["project-new-chat"] = projectNewChat;

// Moving between folders keeps ARK first and current in the sidebar: projects are not listed.
async function expandedProjects(page) {
  const original = await page.evaluate(() => window.ark.summary().project);
  await page.evaluate(() => window.ark.call("add_project", { name: "Second project" }));
  await page.evaluate((id) => window.ark.call("open_project", { id }), original.id);
  await page.waitForFunction((id) => window.ark.summary().project.id === id, original.id);
  const first = page.locator("#agents .agent-btn").first();
  assert.equal(await first.getAttribute("data-key"), "ark");
  assert.equal(await first.getAttribute("aria-current"), "true");
  assert.equal(await page.locator("#agents").innerText().then((text) => text.includes("Second project")), false);
}
scenarios["expanded-projects"] = expandedProjects;

// A folder the person removed from the sidebar earlier stays a local preference: its chats stay
// out of ARK's recent chats until the palette shows it again; the host still lists it.
async function hiddenProject(page) {
  await page.evaluate(() => window.ark.ready());
  const before = await page.evaluate(() => ({ project: window.ark.summary().project, session: window.ark.summary().session.id }));
  await page.evaluate((project) => localStorage.setItem("ark-hidden-projects", JSON.stringify([{ id: project.id, name: project.name }])), before.project);
  await page.reload();
  await page.locator("#input").waitFor();
  assert.ok(await page.evaluate((id) => window.ark.call("projects").then((projects) => projects.some((project) => project.id === id)), before.project.id));
  await page.keyboard.press(process.platform === "darwin" ? "Meta+k" : "Control+k");
  await page.getByRole("option", { name: new RegExp(`Show ${before.project.name} again`) }).click();
  assert.equal(await page.evaluate(() => localStorage.getItem("ark-hidden-projects")), "[]");
}
scenarios["hidden-project"] = hiddenProject;

// The window shows one chat (ADR 0150): the title bar names who it is with, the side pane keeps
// its tabs, and a project view keeps the way back.
async function chatWorkspacePolish(page) {
  await page.evaluate(() => window.ark.ready());
  const initial = await page.evaluate(() => window.ark.summary().session.id);
  // A split or a strip of open chats saved by an older version opens as one complete chat.
  await page.evaluate((id) => {
    localStorage.setItem("ark-chat-layout", JSON.stringify({
      version: 1, tree: {
        kind: "split", direction: "column", ratio: 0.5,
        first: { kind: "chat", session: id }, second: { kind: "chat", session: "missing-chat" },
      },
    }));
    localStorage.setItem("ark-open-chats", JSON.stringify({ version: 1, ids: [id, "missing-chat"] }));
  }, initial);
  await page.reload();
  await page.locator("#input").waitFor();
  await page.evaluate(() => window.ark.ready());
  const recovery = await page.evaluate(() => {
    const workspace = document.querySelector("#chat-workspace").getBoundingClientRect();
    const surface = document.querySelector(".chat-surface").getBoundingClientRect();
    return {
      leaves: document.querySelectorAll(".chat-layout-leaf").length,
      tabs: document.querySelectorAll(".topbar [role=tab]").length,
      heightDelta: Math.round(Math.abs(workspace.height - surface.height)),
    };
  });
  assert.deepEqual(recovery, { leaves: 1, tabs: 0, heightDelta: 0 }, JSON.stringify(recovery));

  // A second chat replaces the first: the title bar still says who the chat is with.
  const first = await page.evaluate(() => window.ark.summary().session.id);
  await page.locator("#new-agent").click();
  await page.waitForFunction((id) => window.ark.summary().session.id !== id, first);
  await page.evaluate((id) => window.ark.openSession(id), first);
  await page.waitForFunction((id) => window.ark.summary().session.id === id, first);
  assert.equal(await page.locator(".topbar [role=tab]").count(), 0, "no tabs of open chats");
  assert.equal(await page.locator(".chat-surface").count(), 1, "one chat in the window");

  await page.evaluate(() => {
    window.ark.view({
      id: "project-view-proof", title: "Proof", nav: true,
      render(el) { el.textContent = "Proof"; },
    });
    window.ark.panel({
      id: "artifact-tab-proof", title: "Artifact proof", icon: "file",
      render(el) { el.textContent = "Artifact"; },
    });
    window.ark.openPanel("artifact-tab-proof");
  });
  await page.waitForFunction(() =>
    document.querySelector("#app").dataset.pane === "open"
    && document.querySelector(".pane").getBoundingClientRect().width >= 320);
  const paneGeometry = await page.evaluate(() => {
    const main = document.querySelector(".topbar").getBoundingClientRect();
    const pane = document.querySelector(".pane").getBoundingClientRect();
    const paneHead = document.querySelector(".pane-head").getBoundingClientRect();
    const tab = document.querySelector('.pane-tab-item[data-selected="true"]').getBoundingClientRect();
    return {
      paneWidth: Math.round(pane.width),
      headerCenterDelta: Math.round(Math.abs((main.top + main.height / 2) - (paneHead.top + paneHead.height / 2))),
      tabCenterDelta: Math.round(Math.abs((paneHead.top + paneHead.height / 2) - (tab.top + tab.height / 2))),
    };
  });
  assert.ok(paneGeometry.paneWidth >= 320, JSON.stringify(paneGeometry));
  assert.deepEqual({ headerCenterDelta: paneGeometry.headerCenterDelta, tabCenterDelta: paneGeometry.tabCenterDelta }, { headerCenterDelta: 0, tabCenterDelta: 0 });
  const shell = await page.evaluate(() => {
    const app = document.querySelector("#app");
    const topbar = document.querySelector(".topbar");
    const views = document.querySelector("#view-tabs");
    const proof = document.querySelector('#sidebar-views [data-view="project-view-proof"]');
    const account = document.querySelector("#open-settings");
    const browserHeight = Math.round(topbar.getBoundingClientRect().height);
    app.dataset.shell = "desktop";
    const nativeHeight = Math.round(topbar.getBoundingClientRect().height);
    app.dataset.os = "macos";
    const list = document.querySelector(".panel-title");
    const listTitleStart = list.getBoundingClientRect().left + parseFloat(getComputedStyle(list).paddingLeft);
    delete app.dataset.os;
    app.dataset.shell = "browser";
    return {
      listTitleStart,
      browserHeight,
      nativeHeight,
      // The capsule shows the face and the name, and the chats button beside it.
      titleDisplay: getComputedStyle(document.querySelector("#session-title")).display,
      titleName: document.querySelector("#session-title .identity-name")?.offsetWidth > 0,
      titleRecent: !!document.querySelector("#session-title .identity-chats-btn")?.offsetWidth,
      titleBarViewsHidden: views.hidden,
      proofParent: proof.parentElement.id,
      proofLabel: proof.getAttribute("aria-label"),
      accountParent: account.parentElement.className,
      accountLabel: account.getAttribute("aria-label"),
      sidebarMaterial: getComputedStyle(document.querySelector(".side-panel")).backgroundColor,
    };
  });
  assert.deepEqual(shell, {
    // Clear of the Mac's window buttons, as the title bar is with the list hidden.
    listTitleStart: 84,
    browserHeight: 52, nativeHeight: 52,
    titleDisplay: "flex", titleName: true, titleRecent: true, titleBarViewsHidden: true, proofParent: "sidebar-views",
    proofLabel: "Proof", accountParent: "rail", accountLabel: "Settings",
    sidebarMaterial: "rgb(247, 247, 246)",
  });
  await shot(page, "chat-workspace-shell");

  const artifactItem = page.locator('.pane-tab-item[data-selected="true"]');
  const artifactTab = artifactItem.getByRole("tab");
  const artifactClose = artifactItem.getByRole("button", { name: /^Close / });
  assert.equal(await artifactTab.count(), 1, "panel activation is its own accessible control");
  assert.equal(await artifactClose.count(), 1, "panel close is its own accessible control");
  const artifactCloseBox = await artifactClose.boundingBox();
  assert.equal(artifactCloseBox.width, 24);
  assert.equal(artifactCloseBox.height, 24);

  // A double-click on the title bar edits nothing; the capsule and its chats button stay.
  await page.locator("#session-title").dblclick();
  assert.equal(await page.locator(".topbar input").count(), 0);
  assert.equal(await page.locator("#session-title .identity-chip").count(), 1);
  assert.equal(await page.locator("#session-title .identity-chats-btn").isVisible(), true);

  const centers = await page.evaluate(() => {
    const center = (selector) => {
      const r = document.querySelector(selector).getBoundingClientRect();
      return r.top + r.height / 2;
    };
    return [center("#attach"), center("#dictate"), center("#send")];
  });
  assert.ok(Math.max(...centers) - Math.min(...centers) <= 1, JSON.stringify(centers));
  const composerOrder = await page.evaluate(() => {
    const left = (selector) => Math.round(document.querySelector(selector).getBoundingClientRect().left);
    return { attach: left("#attach"), dictate: left("#dictate"), send: left("#send") };
  });
  assert.ok(composerOrder.attach < composerOrder.dictate && composerOrder.dictate < composerOrder.send, JSON.stringify(composerOrder));

  const tile = page.locator('#agents .agent-btn[data-key="ark"]');
  await tile.hover();
  await page.waitForTimeout(240);
  assert.equal(await tile.evaluate((el) => getComputedStyle(el).transitionProperty), "background-color, color, scale", "hover changes colour only, press scales");

  await page.locator("#close-pane").click();
  const proofDestination = page.locator('#sidebar-views [data-view="project-view-proof"]');
  assert.equal(await proofDestination.isVisible(), true);
  await shot(page, "chat-workspace-polish");

  await proofDestination.click();
  const projectName = await page.evaluate(() => window.ark.summary().project.name);
  assert.equal(await page.locator("#session-title").innerText(), projectName);
  assert.equal(await page.locator("#session-title").evaluate((el) => getComputedStyle(el).display), "block", "project views keep the project title");
  await page.evaluate(() => window.ark.showConversation());
  assert.equal(await page.locator("#stage").isVisible(), false, "back on the chat");
}
scenarios["chat-workspace-polish"] = chatWorkspacePolish;

// ADR 0041: a process start asks with its command and where, then runs beside the chat: the
// Processes panel shows its output, its page opens in the Browser once ready, Stop ends it.
async function processes(page) {
  await manual(page);
  const done = page.evaluate(() => new Promise((ok) => window.ark.on("ark:turn_finished", ok)));
  await page.locator("#input").fill("Run the app and show me the home page");
  await page.keyboard.press("Enter");
  const ask = page.locator(".approval");
  await ask.waitFor();
  const words = await ask.innerText();
  assert.match(words, /Keep this running in the project folder, then open \/home in the browser\. Not contained: it runs as you\.\n\s*python3 -u -m http\.server 0 --bind 127\.0\.0\.1/);
  const buttons = (await ask.locator(".approval-actions button").allInnerTexts()).map((t) => t.split("\n")[0]);
  assert.deepEqual(buttons, ["Allow", "Not now"]);
  assert.equal(await ask.locator(".approval-always").innerText(), "Always allow this command");
  await ask.locator('button[data-decision="allow_once"]').click();

  // The panel opens with the process and its output; the row turns ready (by then the Browser
  // tab is in front, so it is checked in the page, not for visibility).
  await page.locator(".proc-row").first().waitFor();
  await page.waitForFunction(() => document.querySelector(".proc-out .xterm-rows")?.textContent.includes("Serving HTTP"), null, { timeout: 20000 });
  await page.waitForFunction(() => document.querySelector('.proc-row[data-state="ready"]'), null, { timeout: 20000 });
  // The page the agent asked for, in the Browser panel, in front.
  await page.locator("img.remote-browser[src^='data:image/']").waitFor();
  await page.waitForFunction(() => /^http:\/\/localhost:\d+\/home$/.test(document.querySelector('input[aria-label="Address"]')?.value), null, { timeout: 20000 });
  assert.match(await page.locator('input[aria-label="Address"]').inputValue(), /^http:\/\/localhost:\d+\/home$/);
  assert.equal(await page.locator("iframe.wb-frame").count(), 0);
  assert.equal(await page.locator(".pane-tab[aria-selected=true]").innerText(), "localhost");
  await done;

  // The process's manual Open takes the same destination route after the Browser closes.
  await page.evaluate(() => window.ark.closePanel("browser"));
  await page.locator('.pane-tab', { hasText: "Processes" }).click();
  await page.getByRole("button", { name: "Open in the Browser", exact: true }).click();
  await page.locator("img.remote-browser[src^='data:image/']").waitFor();
  assert.equal(await page.locator("iframe.wb-frame").count(), 0);

  // Stop ends it, and it stays listed as stopped.
  await page.locator('.pane-tab', { hasText: "Processes" }).click();
  await page.locator(".proc-stop").click();
  await page.locator('.proc-row[data-state="stopped"]').waitFor();
  const list = await page.evaluate(() => window.ark.call("procs"));
  assert.equal(list[0].state, "stopped");

  // Processes opens by itself; the side pane menu does not list it.
  await page.locator("#open-menu").click();
  const opens = (await page.locator(".popover .open-item").allInnerTexts()).map((t) => t.split("\n")[0].trim());
  assert.ok(opens.length && !opens.includes("Processes"), opens.join());
  await page.keyboard.press("Escape");
}
scenarios.processes = processes;

// Work that waits for the person (ADR 0043): rows behind the Notifications button left of
// Search, newest first; never floating over the chat. Opening a result goes to its chat;
// opening a failure with no chat shows why under the row; the x and Delete clear. Cleared stays
// cleared after a reload, and the button goes.
async function waiting(page) {
  const bell = page.locator("#notifications");
  await bell.waitFor();
  assert.equal(await page.locator(".asks .waiting").count(), 0, "nothing floats over the chat");
  assert.equal(await bell.locator(".notify-count").innerText(), "4");
  // A closed sidebar still says something waits: its button carries the dot.
  await page.evaluate(() => { document.querySelector("#app").dataset.sidebar = "closed"; });
  const dot = await page.locator("#reveal-sidebar").evaluate((b) => b.hasAttribute("data-waiting") && getComputedStyle(b, "::after").content !== "none" && getComputedStyle(b).display !== "none");
  assert.ok(dot, "the sidebar button shows the dot");
  await page.evaluate(() => { document.querySelector("#app").dataset.sidebar = "open"; });
  const order = await page.evaluate(() => [...document.querySelector(".sidebar-top").children].map((b) => b.id || b.className));
  assert.deepEqual(order, ["panel-title", "notifications", "search-chats", "new-agent"], "left of Search");
  await bell.click();
  const rows = page.locator(".notify-menu .waiting .wait-row");
  await rows.first().waitFor();
  assert.equal(await rows.count(), 3, "three shown, the fourth behind More");
  assert.equal(await rows.nth(0).getAttribute("data-kind"), "finished");
  assert.match(await rows.nth(0).innerText(), /File the notes/);
  await page.locator(".wait-more").click();
  assert.equal(await rows.count(), 4);

  // A failure with no chat: why it failed, under the row.
  const summarize = rows.filter({ hasText: "Summarize the notes" });
  await summarize.focus();
  await page.keyboard.press("Enter");
  await summarize.locator(".wait-detail").waitFor();
  assert.equal(await summarize.locator(".wait-detail").innerText(), "The notes folder is gone.");
  await summarize.click();
  await summarize.waitFor({ state: "detached" });

  // The x clears one; Delete clears another.
  const tidy = rows.filter({ hasText: "Tidy the drafts" });
  await tidy.hover();
  await tidy.locator(".wait-clear").click();
  await tidy.waitFor({ state: "detached" });
  const rename = rows.filter({ hasText: "Rename the chapters" });
  await rename.focus();
  await page.keyboard.press("Delete");
  await rename.waitFor({ state: "detached" });

  // A result posted into a chat: opening it opens the chat, where the post is.
  await rows.first().click();
  await page.waitForFunction(() => (window.ark.summary()?.session?.title || "").includes("hi"));
  await page.locator("#thread", { hasText: "Filed." }).waitFor();
  await page.locator(".notify-menu").waitFor({ state: "detached" });
  await bell.waitFor({ state: "hidden" });

  await page.reload();
  await page.locator("#input").waitFor();
  await page.waitForTimeout(300);
  assert.ok(await page.locator("#notifications").isHidden(), "cleared stays cleared");
  assert.equal(await page.locator("#reveal-sidebar[data-waiting]").count(), 0);
}
scenarios.waiting = waiting;

// What waits on another computer (ADR 0043 step 4): its question is a card in this window's
// tray, saying where; answering it here decides it there. Its page, opened with a token and an
// item, signs in and keeps the item to open.
async function linked(page) {
  const card = page.locator(".asks .waiting-cards .approval");
  await card.waitFor();
  assert.match(await card.innerText(), /In My machine · novel/);
  // At phone width the card still fits and its choices show.
  await page.setViewportSize({ width: 390, height: 800 });
  const allow = card.getByRole("button", { name: "Allow", exact: true });
  await allow.waitFor();
  const box = await card.boundingBox();
  assert.ok(box.x >= 0 && box.x + box.width <= 390, `the card fits: ${JSON.stringify(box)}`);

  // The other computer's page, as a window opens it: the token leaves the address, the item stays.
  const there = await page.context().browser().newPage();
  await there.addInitScript(inTheStates);
  await there.addInitScript(() => {
    window.__addresses = [];
    const replace = history.replaceState.bind(history);
    history.replaceState = (s, t, u) => { window.__addresses.push(String(u)); replace(s, t, u); };
  });
  await there.goto(process.env.ARK_TEST_ELSEWHERE);
  await there.locator("#input").waitFor();
  await there.locator("#asks .approval").waitFor();
  const addresses = await there.evaluate(() => window.__addresses);
  assert.ok(addresses.every((a) => !a.includes("token=")), `the token left the address: ${addresses}`);
  assert.ok(addresses[0].includes("#item="), `the item stayed for the page: ${addresses}`);
  assert.equal(new URL(there.url()).hash, "", "and was opened");
  await there.close();

  await allow.click();
  await card.waitFor({ state: "detached" });
}
scenarios.linked = linked;

// Where a chat runs (ADR 0052): the chip of an empty chat offers the server; the first message
// starts the chat there, and nothing names the computer from then on; a file it wrote
// comes back with one button.
scenarios.places = async (page) => {
  const chip = page.locator("#place-chip");
  await chip.waitFor();
  assert.equal((await chip.innerText()).trim(), "", "this computer is not named");
  assert.match(await chip.getAttribute("aria-label"), /This (Mac|computer)/);
  await chip.click();
  const vps = page.locator(".places-pop .place-item", { hasText: "vps" });
  await vps.waitFor();
  // Each name starts right after its icon, whether the row is the current one (a check at the
  // end), answers, or not.
  const starts = await page.locator(".places-pop .place-item").evaluateAll((rows) => rows.map((row) => {
    const name = row.querySelector(":scope > span:not(.menu-sub):not(.ico)").getBoundingClientRect().left;
    return Math.round(name - row.querySelector(":scope > .ico").getBoundingClientRect().right);
  }));
  assert.ok(starts.length >= 2 && starts.every((gap) => gap >= 0 && gap <= 12), starts.join());
  await shot(page, "places-menu");
  await vps.click();
  assert.equal((await chip.innerText()).trim(), "vps");
  assert.equal((await page.locator("#model-chip").innerText()).trim(), "vps default");

  // Before the chat exists, its picker already comes from the selected computer. Commands that
  // only work here are not advertised for a chat aimed there.
  await page.locator("#input").fill("/");
  await page.locator("#slash").waitFor();
  assert.equal(await page.locator("#slash .slash-item[data-name='model']").count(), 0);
  assert.equal(await page.locator("#slash .slash-item[data-name='help']").count(), 1);
  await page.locator("#input").fill("");
  await page.keyboard.press("Meta+k");
  await page.locator(".palette-input").waitFor();
  assert.equal(await page.locator(".palette-item", { hasText: "/model" }).count(), 0);
  await page.keyboard.press("Escape");
  await openModelMenu(page);
  const remoteClaude = page.locator(".models-pop .model-group", { hasText: "Claude subscription" });
  await remoteClaude.waitFor();
  assert.equal(await remoteClaude.locator(".model-dot").getAttribute("data-ok"), "false");
  assert.equal(await remoteClaude.getByRole("button", { name: "Sign in" }).count(), 0);
  await remoteClaude.getByText("Set up after this chat starts").waitFor();
  await page.keyboard.press("Escape");
  await finished(page, () => page.locator("#input").fill("/model").then(() => page.keyboard.press("Enter")));
  await page.locator(".turn .answer", { hasText: "Hello from B." }).waitFor();
  await finished(page, () => page.locator("#input").fill("jot it down").then(() => page.keyboard.press("Enter")));
  await page.locator(".turn .answer", { hasText: "Done." }).waitFor();
  await chip.waitFor({ state: "hidden" });
  assert.doesNotMatch(await page.locator("#session-title").innerText(), /vps/, "work there reads like work here");

  const line = page.locator("#place-line");
  await line.getByText("1 file changed", { exact: true }).waitFor();
  await shot(page, "places-light");
  await page.emulateMedia({ colorScheme: "dark" });
  await shot(page, "places-dark");
  await page.setViewportSize({ width: 390, height: 800 });
  const box = await line.boundingBox();
  assert.ok(box.x >= 0 && box.x + box.width <= 390, `the line fits: ${JSON.stringify(box)}`);
  await shot(page, "places-narrow");
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.emulateMedia({ colorScheme: "light" });
  await line.getByRole("button", { name: "Bring to this Mac" }).click();
  await line.getByText("1 file brought from vps", { exact: true }).waitFor();
  await shot(page, "places-brought-light");
  await page.emulateMedia({ colorScheme: "dark" });
  await shot(page, "places-brought-dark");
  await page.emulateMedia({ colorScheme: "light" });
  await line.getByRole("button", { name: "Undo" }).click();
  await line.waitFor({ state: "hidden" });

  // The model menu is the server's: its program signs in there, answered here.
  await openModelMenu(page);
  const sign = page.locator(".models-pop .model-group", { hasText: "Claude subscription" }).getByRole("button", { name: "Sign in" });
  await sign.waitFor();
  await sign.click();
  const sheet = page.locator(".program-sheet");
  await sheet.getByText("Paste code here").waitFor();
  await shot(page, "places-sign-in");
  await sheet.locator(".xterm-helper-textarea").focus();
  await page.keyboard.type("abc-123");
  await page.keyboard.press("Enter");
  await sheet.getByText("signed in with abc-123").waitFor();
  await sheet.getByRole("button", { name: "Close", exact: true }).last().click();
  await sheet.waitFor({ state: "detached" });
};

// The server went away: its chat stays, reads only, and says so with a way to try again.
scenarios.places_away = async (page) => {
  const line = page.locator("#place-line");
  await line.getByText("vps is not answering").waitFor();
  await line.getByRole("button", { name: "Try again" }).waitFor();
  assert.equal(await page.locator("#composer").getAttribute("data-away"), "true");
  assert.equal(await page.locator(".welcome").count(), 0, "not shown as an empty chat");
  await page.waitForTimeout(400);
  await shot(page, "places-away");
};

// Settings › Computers (ADR 0052): the hosts of the ssh config to pick; a setup that cannot
// connect names its step and offers Try again; an address asks for a code.
scenarios.computers = async (page) => {
  // With no other computer there is nothing to choose: no chip, and Settings adds the first one.
  await page.locator("#input").waitFor();
  assert.equal(await page.locator("#place-chip").isVisible(), false);
  await page.evaluate(() => window.ark.openSettings("computers"));
  const host = page.getByRole("button", { name: "closed-box" });
  await host.waitFor();
  await shot(page, "computers-empty");
  await host.click();
  await page.locator(".computer-steps li[data-state='failed']").waitFor({ timeout: 20000 });
  assert.match(await page.locator(".computer-failure").innerText(), /closed-box/);
  await page.getByRole("button", { name: "Try again" }).waitFor();
  await shot(page, "computers-failed");
  await page.setViewportSize({ width: 390, height: 800 });
  await page.emulateMedia({ colorScheme: "dark" });
  await shot(page, "computers-failed-narrow");
  await page.setViewportSize({ width: 1100, height: 800 });
  await page.emulateMedia({ colorScheme: "light" });
  await page.getByRole("button", { name: "Cancel" }).click();
  const field = page.locator(".computer-target");
  await field.fill("https://ark.example.invalid");
  await page.locator(".computer-code").waitFor();
  await shot(page, "computers-address");
};

// Text on the accent reads, light and dark: with the app's accent (`ArkUi::accent`), with a
// consumer palette that sets its own text for its own accent (ARK Desktop's dark), and with any
// other accent an app may set.
async function accent(page) {
  // Text on the button, and the button on the page behind it.
  const contrast = (selector, against = "text") => page.locator(selector).first().evaluate((el, against) => {
    // `color-mix()` reads back as `color(srgb r g b)` with 0 to 1 channels.
    const rgb = (c) => c.match(/[\d.]+/g).slice(0, 3).map(Number).map((v) => c.startsWith("color(") ? v * 255 : v);
    const lum = (c) => rgb(c).map((v) => v / 255).map((v) => v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)
      .reduce((sum, v, i) => sum + v * [0.2126, 0.7152, 0.0722][i], 0);
    const s = getComputedStyle(el);
    const other = against === "text" ? s.color : getComputedStyle(document.body).backgroundColor;
    const [hi, lo] = [lum(s.backgroundColor), lum(other)].sort((a, b) => b - a);
    return Math.round(((hi + 0.05) / (lo + 0.05)) * 100) / 100;
  }, against);
  // Colours are read once the button's transition has ended.
  const mode = (m) => page.evaluate((m) => window.arkTheme.setMode(m), m).then(() => page.waitForTimeout(250));
  assert.equal(await page.evaluate(() => document.documentElement.style.getPropertyValue("--app-accent")), "rgb(51, 94, 183)");
  await manual(page);
  await page.locator("#input").fill("Save the notes");
  await page.keyboard.press("Enter");
  const allow = ".approval:not(.decided) .btn.primary";
  await page.locator(allow).waitFor();
  for (const m of ["light", "dark"]) {
    await mode(m);
    assert.ok(await contrast(allow) >= 4.5, `${m}: ${await contrast(allow)}`);
    assert.ok(await contrast(allow, "page") >= 3, `${m} button on the page: ${await contrast(allow, "page")}`);
    await shot(page, `accent-${m}`);
  }
  // ARK Desktop's dark palette: its own dark text for its own lighter accent.
  await page.addStyleTag({ content: ':root[data-theme="dark"] { --accent-fg: #0e0f12; }' });
  await mode("light");
  await mode("dark");
  assert.ok(await contrast(allow) >= 4.5, `consumer dark: ${await contrast(allow)}`);
  await shot(page, "accent-consumer-dark");
  for (const color of ["#ffd60a", "#1e3a8a", "#5b8def", "#787878", "rgb(16, 185, 129)"]) {
    await page.evaluate((c) => window.arkTheme.accent(c), color);
    await page.waitForTimeout(250);
    for (const m of ["light", "dark"]) {
      await mode(m);
      assert.ok(await contrast(allow) >= 4.5, `${color} ${m}: ${await contrast(allow)}`);
      await page.locator(allow).hover();
      await page.waitForTimeout(200);
      assert.ok(await contrast(allow) >= 4.5, `${color} ${m} hovered: ${await contrast(allow)}`);
      await page.mouse.move(0, 0);
    }
  }
  await mode("light");
  await page.locator(allow).click();
  await page.locator(".agent", { hasText: "Saved." }).waitFor();
}
scenarios.accent = accent;

// At 760 px and below the side pane takes the whole
// window: what opens in it shows, and closing it brings the chat back.
async function narrowPane(page) {
  const box = (selector) => page.locator(selector).evaluate((el) => {
    const r = el.getBoundingClientRect();
    return { left: Math.round(r.left), width: Math.round(r.width), height: Math.round(r.height) };
  });
  for (const m of ["light", "dark"]) {
    await page.evaluate((m) => window.arkTheme.setMode(m), m);
    await page.setViewportSize({ width: 760, height: 800 });
    await page.waitForFunction(() => document.getElementById("app").dataset.compact === "true");
    await page.evaluate(() => window.ark.openPanel("files"));
    await page.waitForFunction(() => document.getElementById("app").dataset.pane === "open");
    await page.waitForTimeout(350);
    const pane = await box("#pane");
    assert.deepEqual({ left: pane.left, width: pane.width }, { left: 0, width: 760 }, JSON.stringify(pane));
    assert.ok(pane.height > 600, JSON.stringify(pane));
    assert.equal((await box(".main")).width, 0);
    assert.ok(await page.locator(".pane-tab", { hasText: "Files" }).isVisible(), "the pane's tab shows");
    assert.ok(await page.locator("#close-pane").isVisible(), "the way back shows");
    await shot(page, `narrow-pane-${m}`);
    await page.click("#close-pane");
    await page.waitForFunction(() => document.getElementById("app").dataset.pane !== "open");
    await page.waitForTimeout(350);
    assert.equal((await box(".main")).width, 760);
    assert.ok(await page.locator("#input").isVisible(), "the chat is back");
    await page.setViewportSize({ width: 1100, height: 800 });
  }
  await page.evaluate(() => window.arkTheme.setMode("light"));
}
scenarios["narrow-pane"] = narrowPane;

// ADR 0045: the Computer is off until the person turns it on, in Plugins (Turn on, Turn off),
// or by Allow when an agent asks mid-task; the turn then goes on in the app.
async function computerSwitch(page) {
  const destination = page.locator('#sidebar-views [data-view="marketplace"]');
  const row = page.locator('.market-row[data-id="capability:computer"]');
  const state = () => page.evaluate(async () => (await window.ark.call("capabilities")).find((c) => c.id === "computer")?.state);
  await destination.click();
  await row.waitFor();
  assert.equal(await row.locator(".market-copy strong").innerText(), "Computer");
  assert.equal(await state(), "off");
  await row.getByRole("button", { name: "Turn on" }).click();
  await row.getByRole("button", { name: "Turn off" }).waitFor();
  assert.equal(await state(), "ready");
  await page.waitForTimeout(300);
  await shot(page, "computer-row-on-light");
  await page.evaluate(() => window.arkTheme.setMode("dark"));
  await shot(page, "computer-row-on-dark");
  await page.evaluate(() => window.arkTheme.setMode("light"));
  await row.getByRole("button", { name: "Turn off" }).click();
  await row.getByRole("button", { name: "Turn on" }).waitFor();
  assert.equal(await state(), "off");
  await shot(page, "computer-row-off");

  await page.evaluate(() => window.ark.showConversation());
  await page.locator("#input").fill("Open Notes");
  await page.keyboard.press("Enter");
  const card = page.locator(".approval:not(.decided)");
  await card.waitFor();
  assert.equal(await card.locator(".approval-title").innerText(), "ARK needs this to finish:");
  assert.match(await card.innerText(), /Allow ARK to use the apps on this computer/);
  assert.doesNotMatch(await card.innerText(), /asks before each step/);
  const buttons = (await card.locator(".approval-actions button").allInnerTexts()).map((t) => t.split("\n")[0]);
  assert.deepEqual(buttons, ["Allow", "Not now"]);
  await shot(page, "computer-allow-light");
  await page.evaluate(() => window.arkTheme.setMode("dark"));
  await shot(page, "computer-allow-dark");
  await page.evaluate(() => window.arkTheme.setMode("light"));
  await card.locator('button[data-decision="allow_once"]').click();
  await page.locator(".agent", { hasText: "Notes is open." }).waitFor({ timeout: 15000 });
  assert.equal(await state(), "ready");
  await destination.click();
  await row.getByRole("button", { name: "Turn off" }).waitFor();
}
scenarios["computer-switch"] = computerSwitch;

async function agentConversations(page, fromNewChat = false) {
  await page.locator("#app.ready").waitFor();
  const agentRow = (name) => page.locator(`#agents .agent-btn[data-name="${name}"]`);
  if (fromNewChat) {
    await page.locator("#new-agent").click();
    await page.locator('.view[data-view="agent-chat"]:visible textarea').waitFor();
    assert.equal(await page.getByRole("dialog").count(), 0);
    assert.equal(await page.locator('textarea:visible').count(), 1);
    assert.equal((await page.evaluate(() => window.ark.call("graph"))).tasks.length, 0);
    assert.equal((await page.evaluate(() => window.ark.call("agents"))).length, 0);
    const composer = page.locator('.view[data-view="agent-chat"]:visible textarea');
    await composer.fill("GENERAL START PRIVATE FIRST");
    await composer.press("Enter");
    // Work starts in the normal chat: no separate ticket page.
    await page.locator("#thread").getByText("GENERAL WORK COMPLETE", { exact: true }).first().waitFor();
    assert.equal(await page.locator('.view[data-view="work-chat"]').count(), 0);
    const original = (await page.evaluate(() => window.ark.call("work_list"))).items[0];
    await (await boardResults(page)).first().click();
    // A click on work with a chat opens that chat; its details are in the card's menu.
    await page.locator('.pane-view.bd .bd-card', { hasText: original.title }).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Open task" }).click();
    await page.locator(".bd-detail:visible").getByRole("textbox", { name: "Title", exact: true }).waitFor();
    assert.equal(await page.locator(".bd-detail:visible").count(), 1, "the board opens its shared ticket detail");
    const taskActions = page.getByRole("button", { name: "More work actions", exact: true });
    await taskActions.press("Enter");
    await page.getByRole("button", { name: "Delete", exact: true }).waitFor();
    await page.keyboard.press("Escape");
    assert.equal(await taskActions.evaluate(element => element === document.activeElement), true);
    await page.locator(".bd-detail:visible").getByRole("button", { name: /Conversation/ }).click();
    await page.locator("#thread").getByText("GENERAL WORK COMPLETE", { exact: true }).first().waitFor();
    assert.equal(await page.evaluate(() => window.ark.summary().location.session), original.conversation);
    await page.locator("#input").fill("GENERAL FOLLOWUP");
    await page.locator("#input").press("Enter");
    await page.locator("#thread").getByText("GENERAL FOLLOWUP COMPLETE", { exact: true }).first().waitFor();
    const continued = (await page.evaluate(() => window.ark.call("work_list"))).items[0];
    assert.equal(continued.id, original.id);
    assert.equal(continued.conversation, original.conversation);
    await page.locator("#new-agent").click();
    await page.locator('.view[data-view="agent-chat"]:visible textarea').fill("GENERAL START SECOND");
    await page.locator('.view[data-view="agent-chat"]:visible textarea').press("Enter");
    await page.waitForFunction(() => window.ark.summary().location.session && document.querySelector("#thread")?.textContent.includes("GENERAL START SECOND"));
    await page.locator("#thread").getByText("GENERAL WORK COMPLETE", { exact: true }).first().waitFor();
    const items = (await page.evaluate(() => window.ark.call("work_list"))).items;
    assert.equal(items.length, 2);
    assert.equal(new Set(items.map(item => item.conversation)).size, 2);
    assert.equal((await page.evaluate(() => window.ark.call("agents"))).length, 0);
    assert.equal((await page.evaluate(() => window.ark.call("graph"))).tasks.length, 0);
    return;
  } else {
    const composer = page.locator("#input");
    await finished(page, () => composer.fill("Create a source agent").then(() => composer.press("Enter")));
    await agentRow("source").click();
  }
  const source = fromNewChat ? page.locator('.view[data-view="agent-chat"]:visible textarea') : page.getByRole("textbox", { name: "Ask Source", exact: true });
  await source.fill(`${fromNewChat ? "source\n" : ""}Create a colleague and send a review brief. PRIVATE SOURCE SECRET`);
  await source.press("Enter");
  await agentRow("colleague").waitFor();
  await page.waitForFunction(async () => (await window.ark.call("graph")).tasks.some(task => task.owner === "colleague" && task.state === "done"));
  assert.equal(await agentRow("source").count(), 1);
  assert.equal(await agentRow("colleague").count(), 1);
  assert.equal(await page.locator('.dk-kept-row').count(), 0);
  const original = await page.evaluate(async () => (await window.ark.call("agents")).find(agent => agent.name === "colleague"));
  await agentRow("colleague").click();
  await page.locator('.dk-agent-chat .answer').filter({ hasText: "BRIEF RECEIVED" }).waitFor();
  const child = page.getByRole("textbox", { name: "Ask Colleague", exact: true });
  await child.fill("Continue this review tomorrow");
  await child.press("Enter");
  await page.locator('.dk-agent-chat .answer').filter({ hasText: "FOLLOWUP RECEIVED" }).waitFor();
  const current = await page.evaluate(async () => (await window.ark.call("agents")).find(agent => agent.name === "colleague"));
  assert.equal(current.scope, original.scope);
  assert.equal(current.session, original.session);
  await page.keyboard.press("Meta+Shift+f");
  const search = page.getByRole("combobox", { name: "Search or add a task" });
  await search.fill("incoming documents");
  await page.locator('#chat-search-results[aria-busy="false"]').waitFor();
  // The one match, beside the offer to add what was typed as a task.
  assert.equal(await page.getByRole("option").filter({ hasNotText: "Add task" }).count(), 1);
  await search.press("Enter");
  assert.equal(await page.getByRole("textbox", { name: "Ask Colleague", exact: true }).count(), 1);
  const records = await page.evaluate(async () => ({ agents: await window.ark.call("agents"), sessions: await window.ark.call("sessions") }));
  assert.equal(records.agents.length, 2);
  assert.equal(records.sessions.filter(session => session.turns > 0).length, fromNewChat ? 0 : 1);
  await shot(page, fromNewChat ? "named-agent-chat-real-host" : "persistent-agents-real-host");
}
scenarios["agent-conversations-consumer"] = page => agentConversations(page);
scenarios["named-agent-chat"] = page => agentConversations(page, true);

// An agent's chat drawn as an app draws it (`ark.chatView` with `fileLocation`): the chat is in
// the window's project, the work in the agent's own folder. Its changes open, a comment on a line
// reaches the agent, and Restore and Undo change the file and nothing else.
scenarios["agent-changes"] = async (page) => {
  await page.locator("#app.ready").waitFor();
  await page.evaluate(async (folder) => {
    const ark = window.ark;
    const location = ark.summary().location;
    await ark.call("spawn_agent", { spec: { name: "scout", allow_mutate: true } });
    await ark.call("agent_folder", { agent: "scout", project: location.project, path: folder });
    const { conversation } = await ark.call("agent_conversation_start", { agent: "scout" });
    const files = { ...location, session: conversation };
    const tasks = [];
    let view;
    const draw = async () => {
      const turns = [];
      for (const id of tasks) {
        const r = await ark.call("task", { task: id });
        const done = r.task.state === "done";
        turns.push({
          key: `task:${id}`, input: r.task.objective, activity: r.feed.flatMap((row) => row.activity || []),
          ...(done ? { answer: r.task.result } : { working: { label: "Working", since: Date.now() } }),
        });
        if (!done) setTimeout(draw, 200);
      }
      view.render(turns);
    };
    const send = async (text) => {
      const { task } = await ark.call("submit_task", { agent: "scout", task: { objective: text, thread: conversation } });
      tasks.push(task);
      await draw();
    };
    ark.view({ id: "agent-chat", agentConversation: true, resourceScoped: true, title: "Scout", icon: "chat", render(el, params, scoped) {
      view = scoped.chatView(el, {
        chat: () => ({ id: "scout-chat", runtime: location.runtime, project: location.project }),
        location: () => location,
        fileLocation: () => files,
        submit: (text, { context } = {}) => void send([text, context?.text].filter(Boolean).join("\n\n")).then(() => context?.sent()),
        call: (key, id) => scoped.call("task_call", { task: key.replace(/^task:/, ""), call: id }),
      });
      return {
        conversation: () => ({ surface: el.querySelector(".chat-view"), title: "Scout", location: { ...location, session: "" } }),
        dispose: () => view.dispose(),
      };
    } });
    ark.openView("agent-chat");
    window.probe = { read: () => ark.at(files).call("file_read", { path: "main.txt" }).then((r) => r.text) };
    await send("Make main.txt say two");
  }, process.env.ARK_TEST_FOLDER);

  const chat = page.locator(".chat-view");
  const changes = page.locator(".turn-diff");
  const lines = () => changes.locator(".git-ln .git-code").allInnerTexts();
  const onDisk = (want) => page.waitForFunction(async (w) => (await window.probe.read()) === w, want);

  await chat.locator(".turn-changes").first().click();
  await changes.locator(".git-ln").first().waitFor();
  assert.deepEqual(await lines(), ["one", "two"]);

  await changes.locator("button.git-ln", { hasText: "two" }).click();
  await changes.getByRole("textbox", { name: "Comment" }).fill("Say three instead.");
  await page.keyboard.press("Enter");
  await chat.getByText("1 comment").waitFor();
  for (const scheme of ["light", "dark"]) {
    await page.emulateMedia({ colorScheme: scheme });
    await shot(page, `agent-changes-comment-${scheme}`);
  }
  await chat.locator(".composer textarea").fill("Fix it");
  await page.keyboard.press("Enter");

  await chat.locator(".turn").nth(1).locator(".turn-changes").click();
  await changes.locator(".git-ln", { hasText: "three" }).waitFor();
  assert.deepEqual(await lines(), ["two", "three"]);
  await onDisk("three\n");

  await changes.getByRole("button", { name: "Restore main.txt" }).click();
  await onDisk("two\n");
  const undo = changes.getByRole("button", { name: "Undo restore of main.txt" });
  await undo.waitFor();
  for (const scheme of ["light", "dark"]) {
    await page.emulateMedia({ colorScheme: scheme });
    await shot(page, `agent-changes-restored-${scheme}`);
  }
  await undo.click();
  await onDisk("three\n");
  for (const scheme of ["light", "dark"]) {
    await page.emulateMedia({ colorScheme: scheme });
    await shot(page, `agent-changes-${scheme}`);
  }
};

// The same chat while the agent works in a copy of its own (ADR 0190): the view of the copy asks
// the project, and one button brings the work into the agent's folder.
scenarios["agent-copy"] = async (page) => {
  await page.locator("#app.ready").waitFor();
  await page.evaluate(async (folder) => {
    const ark = window.ark;
    const location = ark.summary().location;
    for (const name of ["other", "scout"]) {
      await ark.call("spawn_agent", { spec: { name, allow_mutate: true } });
      await ark.call("agent_folder", { agent: name, project: location.project, path: folder });
    }
    const { conversation } = await ark.call("agent_conversation_start", { agent: "scout" });
    const until = async (task, state) => {
      for (;;) {
        const now = (await ark.call("task", { task })).task.state;
        if (now === state) return;
        if (now === "failed") throw new Error("the task failed");
        await new Promise((ok) => setTimeout(ok, 50));
      }
    };
    const other = (await ark.call("submit_task", { agent: "other", task: { objective: "hold the folder" } })).task;
    await until(other, "running");
    const mine = (await ark.call("submit_task", { agent: "scout", task: { objective: "Make main.txt say two", thread: conversation } })).task;
    await until(mine, "done");
    window.probe = { letGo: () => until(other, "done") };
    ark.view({ id: "agent-chat", agentConversation: true, resourceScoped: true, title: "Scout", icon: "chat", render(el, params, scoped) {
      const view = scoped.chatView(el, {
        chat: () => ({ id: "scout-chat", runtime: location.runtime, project: location.project }),
        location: () => location,
        fileLocation: () => ({ ...location, session: conversation }),
        exchanges: () => ({ project: location.project, agent: "scout", name: "Scout", session: conversation }),
        submit: async () => {},
      });
      view.render([{ key: `task:${mine}`, input: "Make main.txt say two", answer: "Done." }]);
      return {
        conversation: () => ({ surface: el.querySelector(".chat-view"), title: "Scout", location: { ...location, session: "" } }),
        dispose: () => view.dispose(),
      };
    } });
    ark.openView("agent-chat");
  }, process.env.ARK_TEST_FOLDER);

  const main = `${process.env.ARK_TEST_FOLDER}/main.txt`;
  const changes = page.locator(".turn-diff");
  assert.equal(await readFile(main, "utf8"), "one\n");
  await writeFile(`${process.env.ARK_TEST_FOLDER}.go`, "");
  await page.evaluate(() => window.probe.letGo());
  await page.locator(".place-line").getByRole("button", { name: "Review" }).click();
  await changes.locator(".git-ln").first().waitFor();
  assert.deepEqual(await changes.locator(".git-ln .git-code").allInnerTexts(), ["one", "two"]);
  const bring = changes.getByRole("button", { name: "Bring to main" });
  if (await bring.isDisabled()) await changes.getByRole("button", { name: "Look again" }).click();
  await shot(page, "agent-copy-review");
  await bring.click();
  await changes.getByText("No changes to bring.").waitFor();
  assert.equal(await readFile(main, "utf8"), "two\n");
};

// A section as a chart: what each mark says, its rows and the way back, by mouse and by keyboard.
scenarios["section-chart"] = async (page) => {
  await page.waitForFunction(() => window.ark.summary()?.location?.project);
  const op = (op, input = {}) => page.evaluate(([op, input]) => window.ark.call("folder_sections", { project: window.ark.summary().location.project, op, input }), [op, input]);
  const view = page.locator(".sect:visible"), only = view.locator(".sect-only");
  const make = async (shape) => { const { offer, shape: made } = await op("offer", { proposal: "new", shape: { id: "new", ...shape } }); await op("save", { offer: offer.id }); return made.id; };
  const write = async (key, section, rows) => op("write", { key, ops: rows.map((values, i) => ({ op: "add", section, row: `${key}-${i}`, values })) });
  const bands = () => view.locator(".chart-band");
  // Another language of this computer writes the same dollar as US$.
  const plain = (words) => words.replaceAll("US$", "$");
  const says = async () => (await bands().evaluateAll((all) => all.map((b) => b.getAttribute("aria-label")))).map(plain);
  const pick = async (what, words) => { await view.locator(`[data-pick="${what}"]`).click(); await page.locator(".popover .menu-item, .context-menu .menu-item").filter({ hasText: words }).first().click(); };

  const people = await make({ title: "People", fields: [{ id: "name", label: "Name", kind: "text" }] });
  await write("who", people, ["Ana Torres", "A name so long that it cannot be written whole beside a bar"].map((name) => ({ name: { text: name } })));
  const talks = await make({ title: "Talks", fields: [
    { id: "name", label: "Name", kind: "text" }, { id: "day", label: "Day", kind: "date" }, { id: "with", label: "Guest", kind: "link", section: people },
    { id: "state", label: "State", kind: "choice", options: Array.from({ length: 15 }, (_, i) => ({ id: `s${i}`, label: `State ${i}` })) },
    { id: "fee", label: "Fee", kind: "money", currency: "USD", total: true }] });
  const talk = (name, day, state, fee, who) => ({ name: { text: name }, ...(day ? { day: { date: day } } : {}), ...(state ? { state: { choice: state } } : {}), fee: { money: fee }, ...(who ? { with: { link: `who-${who - 1}` } } : {}) });
  await write("t", talks, [
    talk("First", "2026-02-10", "s1", 120000, 1), talk("Second", "2026-02-20", "s1", 80050, 2), talk("Third", "2026-05-02", "s2", 300000, 2),
    talk("Fourth", "2026-06-30", "s3", -20000), talk("No day", null, null, 5000),
    ...Array.from({ length: 11 }, (_, i) => talk(`More ${i}`, "2026-06-15", `s${i + 4}`, 1000 * (i + 1))),
  ]);
  await page.locator(".side-row", { hasText: "Talks" }).click();
  await view.locator(".sect-row").first().waitFor();
  await view.getByRole("button", { name: "Chart", exact: true }).click();
  await bands().nth(4).waitFor();
  assert.deepEqual(await says(), ["February 2026: $ 2,000.50", "March 2026: $ 0", "April 2026: $ 0", "May 2026: $ 3,000", "June 2026: $ 460"]);
  assert.equal(plain(await view.locator(".chart-total").innerText()), "$ 5,510.50", "the marks and what has no day are the total");
  assert.match(plain(await view.locator(".chart-loose").innerText()), /No day\s*\$ 50/);
  await page.waitForTimeout(200);
  await shot(page, "chart-columns");
  await bands().nth(3).hover();
  await view.locator(".chart-tip", { hasText: "May 2026" }).waitFor();
  await shot(page, "chart-tip");

  // A mark opens its rows, and the chip goes back to the same mark.
  await bands().nth(0).focus();
  await page.keyboard.press("ArrowRight"); await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("Enter");
  await only.filter({ hasText: "February 2026" }).waitFor();
  assert.equal(await view.locator(".sect-row").count(), 2);
  assert.match(await view.locator(".sect-totals").innerText(), /2,000.50/);
  await shot(page, "chart-part");
  await page.waitForFunction(() => document.activeElement?.matches(".sect-only"));
  await page.keyboard.press("Enter");
  await bands().nth(4).waitFor();
  await page.waitForFunction(() => document.activeElement?.getAttribute("aria-label")?.startsWith("February 2026"));
  await view.locator(".chart-loose").click();
  await only.filter({ hasText: "No day" }).waitFor();
  assert.equal(await view.locator(".sect-row").count(), 1);
  await view.getByRole("button", { name: "Chart", exact: true }).click();
  await bands().nth(4).waitFor();
  assert.equal(await only.isVisible(), false);

  // By a choice: the largest first, the rest are one, and Other gives the rest.
  await pick("By", "State");
  await view.locator('.chart-band[aria-label^="Other"]').waitFor();
  const states = await says();
  assert.equal(states.length, 14);
  assert.equal(states[0], "State 2: $ 3,000");
  assert.equal(states.at(-1), "No state: $ 50");
  await page.waitForTimeout(200);
  await shot(page, "chart-bars");
  await view.locator('.chart-band[aria-label^="Other"]').click();
  await only.filter({ hasText: "Other" }).waitFor();
  assert.equal(await view.locator(".sect-row").count(), 2);
  await only.click();
  await bands().first().waitFor();
  await pick("Show", "Talks");
  await view.locator('.chart-band[aria-label="State 1: 2"]').waitFor();
  await pick("By", "Guest");
  await view.locator('.chart-band[aria-label^="A name so long"]').waitFor();
  await page.waitForTimeout(200);
  await view.locator('.chart-band[aria-label^="A name so long"]').hover();
  await view.locator(".chart-tip", { hasText: "whole beside a bar" }).waitFor();
  await shot(page, "chart-links");
  await page.setViewportSize({ width: 390, height: 780 });
  await page.waitForTimeout(300);
  assert.ok(await view.evaluate((el) => [...el.querySelectorAll(".chart-plot text, .chart-head")].every((t) => t.getBoundingClientRect().right <= innerWidth + 1 && t.getBoundingClientRect().left >= -1)), "nothing is cut on a phone");
  await shot(page, "chart-links-390");
  await bands().first().click();
  await only.waitFor();
  await page.waitForTimeout(200);
  assert.ok(await view.locator(".sect-head").evaluate((el) => [...el.children].every((c) => !c.offsetWidth || (c.getBoundingClientRect().right <= innerWidth && c.getBoundingClientRect().left >= 0))), "the way back fits a phone");
  await shot(page, "chart-part-390");
  await only.click();
  await bands().first().waitFor();

  // Many dates are a line. What was picked is still there after a search.
  await write("u", talks, Array.from({ length: 24 }, (_, i) => talk(`Old ${i}`, `${2024 + Math.floor(i / 12)}-${String(i % 12 + 1).padStart(2, "0")}-03`, "s1", 50000 + (i * 7919) % 40000)));
  // Rows that come while a menu of the title is open leave it open.
  await view.locator('[data-pick="By"]').click();
  await write("v", talks, [talk("While it is open", "2026-06-20", "s1", 100)]);
  await view.locator(".chart-total", { hasText: "41" }).waitFor();
  await page.locator(".popover .menu-item").filter({ hasText: "Day" }).click();
  await pick("Show", "Fee");
  await view.locator(".chart-line").waitFor();
  assert.equal(await bands().count(), 30);
  await page.waitForTimeout(200);
  await shot(page, "chart-line-390");
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.waitForTimeout(300);
  await shot(page, "chart-line");
  await page.evaluate(() => { document.documentElement.dataset.theme = "dark"; });
  await bands().nth(12).hover();
  await page.waitForTimeout(200);
  await shot(page, "chart-line-dark");
  await view.locator(".sect-find").fill("Third");
  await page.waitForFunction(() => document.querySelectorAll(".sect:not([hidden]) .chart-band").length === 1);
  assert.match((await says())[0], /May.*2026: \$ 3,000$/);
  // The field it goes by is taken out while its rows are shown: the list is whole again.
  await view.locator(".sect-find").fill("");
  await page.waitForFunction(() => document.querySelectorAll(".sect:not([hidden]) .chart-band").length === 30);
  await bands().first().click();
  await only.waitFor();
  const { rev } = (await op("list")).sections.find((s) => s.section.id === talks).section;
  const gone = await op("offer", { proposal: "edit", section: talks, base_rev: rev, changes: [{ change: "remove_field", id: "day" }] });
  await op("save", { offer: gone.offer.id });
  await only.waitFor({ state: "hidden" });
  await view.getByRole("button", { name: "Chart", exact: true }).click();
  await view.locator('.chart-band[aria-label^="State"]').first().waitFor();
  await view.locator(".sect-find").fill("nothing like it");
  await view.locator(".empty", { hasText: "Nothing for" }).waitFor();
};

scenarios["section-excel"] = async (page) => {
  await page.waitForFunction(() => window.ark.summary()?.location?.project);
  const op = (op, input = {}) => page.evaluate(([op, input]) => window.ark.call("folder_sections", { project: window.ark.summary().location.project, op, input }), [op, input]);
  const view = page.locator(".sect:visible"), bar = view.locator(".sect-bar"), toast = page.locator("#toast");
  const row = (words) => view.locator(".sect-row", { hasText: words });
  const choose = (file) => view.locator('input[type="file"]').first().setInputFiles(file);
  const { offer } = await op("offer", { proposal: "new", shape: { id: "new", title: "Products", fields: [
    { id: "name", label: "Name", kind: "text" }, { id: "code", label: "Code", kind: "text" },
    { id: "price", label: "Price", kind: "money", currency: "USD", also: ["Precio"] }, { id: "date", label: "Date", kind: "date" }] } });
  await op("save", { offer: offer.id });
  await page.locator(".side-row", { hasText: "Products" }).click();
  await view.locator(".empty").waitFor();

  await choose({ name: "old.xls", mimeType: "application/vnd.ms-excel", buffer: Buffer.from("\xd0\xcf\x11\xe0 not a workbook", "latin1") });
  await toast.getByText("No table to read in that file.").waitFor();

  await choose(new URL("./fixtures/prices.xlsx", import.meta.url).pathname);
  await bar.getByRole("button", { name: "Bring in 2" }).waitFor();
  assert.match(await row("Lámpara").innerText(), /0042[^]*1,493\.75/);
  assert.match(await row("Mate").innerText(), /0107[^]*1\.23/);
  await view.locator(".sect-wrong", { hasText: "Line 6" }).waitFor();
  const sheet = view.getByRole("button", { name: /^Sheet: / });
  await sheet.click();
  assert.deepEqual(await page.getByRole("menuitem").allInnerTexts(), ["Lista", "Mayorista"], "a sheet with nothing in it is no choice");
  // A row that comes meanwhile is read again, and leaves the list the person opened.
  const read = page.waitForResponse((r) => r.request().postData()?.includes('"op":"rows"'));
  const products = (await op("list")).sections.find((s) => s.section.title === "Products").section;
  await op("write", { key: "meanwhile", ops: [{ op: "add", section: products.id, row: "meanwhile-0", values: { name: { text: "Pava" } } }] });
  await (await read).finished();
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  assert.equal(await page.getByRole("menuitem").count(), 2);
  await page.keyboard.press("Escape");
  await shot(page, "section-excel");
  await page.emulateMedia({ colorScheme: "dark" });
  await shot(page, "section-excel-dark");
  await page.emulateMedia({ colorScheme: "light" });
  // One that comes while the button is held down does not take the press away.
  await bar.getByRole("button", { name: "Bring in 2" }).hover();
  await page.mouse.down();
  const again = page.waitForResponse((r) => r.request().postData()?.includes('"op":"rows"'));
  await op("write", { key: "held", ops: [{ op: "add", section: products.id, row: "held-0", values: { name: { text: "Termo" } } }] });
  await (await again).finished();
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  await page.mouse.up();
  await toast.getByText("2 added").waitFor();
  await row("Lámpara").waitFor();

  // The other sheet has the same codes, so it changes those rows, and one Undo takes that back.
  await choose(new URL("./fixtures/prices.xlsx", import.meta.url).pathname);
  await view.locator(".sect-says", { hasText: "2 the same" }).waitFor();
  await chooseFrom(sheet, "Mayorista");
  await bar.getByRole("button", { name: "Change 2" }).waitFor();
  assert.equal(await sheet.evaluate((el) => el.value), "Mayorista");
  assert.equal(await row("Lámpara").locator('[data-changed][data-kind="money"]').innerText(), "1,493.75\n1,357.95");
  await page.setViewportSize({ width: 390, height: 844 });
  await view.locator(".sect-two").first().waitFor();
  assert.ok(await view.evaluate((e) => e.scrollWidth <= e.clientWidth), "nothing runs past the phone's edge");
  await shot(page, "section-excel-phone");
  await page.setViewportSize({ width: 1280, height: 800 });
  await bar.getByRole("button", { name: "Change 2" }).click();
  await row("1,357.95").waitFor();
  await toast.getByRole("button", { name: "Undo" }).click();
  await row("1,493.75").waitFor();
};

scenarios.sections = async (page) => {
  await page.waitForFunction(() => window.ark.summary()?.location?.project);
  if (process.platform !== "linux") assert.match(await page.evaluate(() => window.saidRegion), /^[A-Z]{2}$/, "the page knows this computer's country");
  const op = (op, input = {}) => page.evaluate(([op, input]) => window.ark.call("folder_sections", { project: window.ark.summary().location.project, op, input }), [op, input]);
  const view = page.locator(".sect:visible"), panel = view.locator(".sched-panel"), bar = view.locator(".sect-bar"), toast = page.locator("#toast");
  const row = (words) => view.locator(".sect-row", { hasText: words });
  const card = (words) => view.locator(".bd-card", { hasText: words });
  const field = (name) => panel.getByLabel(name, { exact: true });
  const rows = () => view.locator(".sect-row .sect-cell:first-child").allInnerTexts();
  const offer = async (shape) => (await op("offer", { proposal: "new", shape: { id: "new", ...shape } })).shape.id;

  // An offer is a list in the sidebar that waits, and draws as it would be.
  const clients = await offer({ title: "Clients", fields: [{ id: "name", label: "Name", kind: "text" }, { id: "phone", label: "Phone", kind: "text" }] });
  const tab = page.locator(".side-row", { hasText: "Clients" });
  await tab.locator(".side-row-count:not([hidden])").waitFor();
  await tab.click();
  await bar.waitFor();
  assert.equal(await view.getByRole("button", { name: "New", exact: true }).isVisible(), false, "nothing is written before Save");
  await shot(page, "sections-offer-new");
  await bar.getByRole("button", { name: "Save" }).click();
  await view.locator(".empty").waitFor();
  await tab.locator(".side-row-count[hidden]").waitFor({ state: "attached" });
  await shot(page, "sections-empty");

  // The first one, by keyboard.
  await page.keyboard.press("n");
  await field("Name").pressSequentially("Ana Torres");
  await page.keyboard.press("Enter");
  await row("Ana Torres").waitFor();
  await page.waitForFunction(() => document.activeElement?.matches(".sect-row"), null);

  const made = await offer({
    title: "Payments", view: { view: "board", by: "state" }, fields: [
      { id: "name", label: "Concept", kind: "text" }, { id: "client", label: "Client", kind: "link", section: clients },
      { id: "amount", label: "Amount", kind: "money", currency: "USD", total: true }, { id: "due", label: "Due", kind: "date" },
      { id: "state", label: "State", kind: "choice", options: [{ id: "open", label: "Waiting", tone: "waiting" }, { id: "paid", label: "Paid", tone: "good" }, { id: "late", label: "Late", tone: "bad" }] }],
  });
  await op("save", { offer: (await op("list")).offers[0].offer.id });
  await page.locator(".side-row", { hasText: "Payments" }).click();
  await view.locator(".empty").waitFor();
  await view.getByRole("button", { name: "New", exact: true }).click();
  await field("Concept").fill("Website, first half");
  await panel.locator(".sect-pick").click();
  await page.locator(".popover .menu-item", { hasText: "Ana Torres" }).click();
  await field("Amount").pressSequentially("1,2x34.5");
  assert.equal(await field("Amount").inputValue(), "1,234.5", "only what an amount is written with gets in");
  await panel.getByRole("button", { name: "Waiting" }).click();
  assert.equal(await field("Amount").inputValue(), "1,234.50");
  assert.equal(await field("Due").count(), 0, "a day nobody gave does not read as one");
  await panel.getByRole("button", { name: "Add Due" }).click();
  await field("Due").fill("2027-01-15");
  await shot(page, "sections-form");
  await panel.getByRole("button", { name: "Save" }).click();
  await card("Website, first half").waitFor();

  // A card moves at once and comes back with one Undo.
  await card("Website, first half").focus();
  await page.keyboard.press("Shift+ArrowRight");
  await view.locator('.bd-col[data-state="paid"] .bd-card').waitFor();
  await toast.getByRole("button", { name: "Undo" }).click();
  await view.locator('.bd-col[data-state="open"] .bd-card').waitFor();

  // A table is looked at, then comes in all at once.
  const text = "Concept,Client,Amount,Due,State\nLogo,Ana Torres,450.00,03/02/2027,Paid\nHosting,Ana Torres,99.90,28/02/2027,Late\nBroken,Nobody,10.00,01/01/2027,Paid\nRetainer,,14000000.25,25/03/2027,Waiting\n";
  await view.locator('input[type="file"]').first().setInputFiles({ name: "p.csv", mimeType: "text/csv", buffer: Buffer.from(text) });
  await bar.getByRole("button", { name: "Bring in 3" }).waitFor();
  await view.locator(".sect-wrong", { hasText: "Nobody" }).waitFor();
  assert.equal(await view.locator(".sect-match").count(), 0, "columns named as the fields need no look");
  assert.match(await row("Retainer").innerText(), /14,000,000.25/);
  await shot(page, "sections-import");
  await bar.getByRole("button", { name: "Bring in 3" }).click();
  await view.locator(".bd-card").nth(3).waitFor();
  await shot(page, "sections-board");

  await view.getByRole("button", { name: "List", exact: true }).click();
  await view.locator(".sect-totals", { hasText: "14,001,784.65" }).waitFor();
  await shot(page, "sections-list");

  // The same list again, in other words: what changes is seen beside what it was, and one Undo.
  const second = "Trabajo,Cliente,Importe,Due,State\nLogo,Ana Torres,500.00,03/02/2027,Paid\nHosting,Ana Torres,99.90,28/02/2027,Late\nPrinting,,20.00,,Waiting\n";
  await view.locator('input[type="file"]').first().setInputFiles({ name: "p.csv", mimeType: "text/csv", buffer: Buffer.from(second) });
  await chooseFrom(view.getByLabel("Cliente"), "Client");
  await bar.getByRole("button", { name: "Change 1, add 1" }).waitFor();
  assert.match(await view.locator(".sect-says").innerText(), /1 the same/);
  assert.equal(await view.getByLabel("Trabajo").evaluate((el) => el.value), "name");
  assert.equal(await view.locator('.sect-row [data-changed][data-kind="money"]').innerText(), "450\n500");
  await shot(page, "sections-import-again");
  await page.setViewportSize({ width: 390, height: 844 });
  await view.locator(".sect-two [data-kind], .sect-row > [data-changed]").first().waitFor();
  await view.locator(".sect-two").first().waitFor();
  await shot(page, "sections-import-again-phone");
  await page.setViewportSize({ width: 1280, height: 800 });
  await chooseFrom(view.getByLabel("Rows already here"), "Add again");
  await bar.getByRole("button", { name: "Bring in 3" }).waitFor();
  await chooseFrom(view.getByLabel("Rows already here"), "Change by Concept");
  await bar.getByRole("button", { name: "Change 1, add 1" }).click();
  await view.locator(".sect-totals", { hasText: "14,001,854.65" }).waitFor();
  await view.locator('input[type="file"]').first().setInputFiles({ name: "p.csv", mimeType: "text/csv", buffer: Buffer.from(second) });
  await view.locator(".sect-says", { hasText: "3 the same" }).waitFor();
  assert.equal(await view.getByLabel("Cliente").locator(".pick-value").innerText(), "Client", "the same columns are remembered");
  assert.equal(await toast.getByRole("button", { name: "Undo" }).count(), 0, "an Undo in sight would read as this import's");
  await bar.getByRole("button", { name: "Discard" }).click();
  await page.keyboard.press("Meta+z");
  await view.locator(".sect-totals", { hasText: "14,001,784.65" }).waitFor();
  await view.getByRole("columnheader", { name: /Amount/ }).click();
  await view.locator(".sect-row:nth-child(2)", { hasText: "Retainer" }).waitFor();
  await view.getByRole("columnheader", { name: /Amount/ }).click();
  await view.locator(".sect-row:nth-child(2)", { hasText: "Hosting" }).waitFor();
  // Sorting on a slow computer does not take the person out of what they do next.
  const slow = async (route) => { await new Promise((ok) => setTimeout(ok, 400)); await route.continue(); };
  await page.route("**/rpc", slow);
  await view.getByRole("columnheader", { name: /Amount/ }).click();
  await view.locator(".sect-find").focus();
  await view.getByRole("columnheader", { name: /Amount/ }).and(view.locator(":not([aria-sort])")).waitFor();
  await page.waitForTimeout(50);
  assert.ok(await view.locator(".sect-find").evaluate((e) => e === document.activeElement), "the search keeps the focus");
  await page.unroute("**/rpc", slow);

  await page.keyboard.press("Escape");
  await view.locator(".sect-find").fill("logo");
  await row("Hosting").waitFor({ state: "detached" });
  assert.equal(await view.locator(".sect-row").count(), 1);
  await row("Logo").waitFor();
  await view.locator(".sect-find").fill("zzz");
  await view.locator(".empty", { hasText: "zzz" }).waitFor();
  await view.getByRole("button", { name: "Clear search" }).click();
  await row("Hosting").waitFor();

  // Someone changes the row while it is open: what was typed stays, theirs is beside it.
  await row("Logo").click();
  await field("Concept").fill("Logo and card");
  const logo = (await op("rows", { section: made, search: "logo" })).rows[0];
  await op("write", { key: "other", ops: [{ op: "set", row: logo.id, rev: logo.rev, values: { name: { text: "Logo v2" }, amount: { money: 50000 } } }] });
  await panel.locator(".sect-theirs", { hasText: "Logo v2" }).waitFor();
  assert.equal(await field("Concept").inputValue(), "Logo and card");
  assert.equal(await field("Amount").inputValue(), "500.00");
  await shot(page, "sections-conflict");
  await panel.getByRole("button", { name: "Save" }).click();
  await row("Logo and card").waitFor();
  await panel.waitFor({ state: "hidden" });

  // Where it is used, and one more from there.
  await row("Logo and card").focus();
  await page.keyboard.press("Delete");
  await row("Logo and card").waitFor({ state: "detached" });
  await toast.getByRole("button", { name: "Undo" }).click();
  await row("Logo and card").waitFor();
  await page.locator(".side-row", { hasText: "Clients" }).click();
  await row("Ana Torres").click();
  await panel.locator(".sect-link", { hasText: "Payments" }).waitFor();
  assert.equal(await panel.getByRole("button", { name: "Delete" }).isDisabled(), true, "others use it");
  await shot(page, "sections-links");
  await panel.getByRole("button", { name: "New in Payments" }).click();
  await panel.locator(".sect-pick", { hasText: "Ana Torres" }).waitFor();
  await page.keyboard.press("Escape");

  // A change that is offered shows in place; rows can still be opened.
  const base = (await op("list")).sections.find((s) => s.section.id === made).section.rev;
  await op("offer", { proposal: "edit", section: made, base_rev: base, changes: [{ change: "add_field", field: { id: "note", label: "Note", kind: "text" } }] });
  await bar.getByText("Adds Note").waitFor();
  assert.deepEqual(await page.locator(".side-row").evaluateAll((all) => all.map((r) => [r.querySelector(".side-row-name").textContent, !r.querySelector(".side-row-count").hidden])), [["Clients", false], ["Payments", true]], "the list with the change says it waits");
  await shot(page, "sections-offer-edit");
  await bar.getByRole("button", { name: "Save" }).click();
  await bar.waitFor({ state: "hidden" });

  // The answer to a Save is lost after it was written: the next one does not write it again.
  let lose = true;
  const lost = async (route) => {
    if (!lose || !/"op":"write"/.test(route.request().postData() || "")) return route.continue();
    lose = false;
    await route.fetch();
    return route.abort();
  };
  await page.route("**/rpc", lost);
  await view.getByRole("button", { name: "New", exact: true }).click();
  await field("Concept").fill("Written once");
  await panel.getByRole("button", { name: "Save" }).click();
  await panel.getByText("Not saved. Try again.").waitFor();
  // Also when the form was closed in between.
  await page.keyboard.press("Escape");
  await panel.waitFor({ state: "hidden" });
  await view.getByRole("button", { name: "New", exact: true }).click();
  assert.equal(await field("Concept").inputValue(), "Written once");
  await field("Concept").fill("Written once, then renamed");
  await panel.getByRole("button", { name: "Save" }).click();
  await panel.waitFor({ state: "hidden" });
  await row("Written once, then renamed").waitFor();
  assert.equal(await row("Written once").count(), 1, "one row, with the last words");
  await page.unroute("**/rpc", lost);

  for (const [width, height] of [[390, 780], [700, 780]]) {
    await page.setViewportSize({ width, height });
    await page.waitForTimeout(250);
    assert.ok(await view.evaluate((el) => el.scrollWidth <= el.clientWidth), `nothing is cut at ${width}`);
    await shot(page, `sections-list-${width}`);
    await row("Hosting").click();
    await panel.waitFor();
    await page.waitForTimeout(250);
    await shot(page, `sections-form-${width}`);
    await page.keyboard.press("Escape");
    await panel.waitFor({ state: "hidden" });
  }
  await page.setViewportSize({ width: 1280, height: 800 });
  for (const [mode, palette] of [["dark", ""], ["light", ""]]) {
    await page.evaluate((m) => { document.documentElement.dataset.theme = m; }, mode);
    await page.waitForTimeout(200);
    await shot(page, `sections-list-1280-${mode}`);
  }

  // A new list comes with what the person gave, from a link in the chat, and one Save keeps both.
  const offerGoods = async () => (await op("offer", { proposal: "new", rows: [["Pear", 150000, "12"], ["Bread", 90000, "0"]].map(([name, price, stock]) => ({ name: { text: name }, price: { money: price }, stock: { number: stock } })), shape: { id: "new", title: "Goods", fields: [
    { id: "name", label: "Name", kind: "text" }, { id: "price", label: "Price", kind: "money", currency: "USD" }, { id: "stock", label: "Stock", kind: "number" }] } })).shape.id;
  let goods = await offerGoods();
  await page.evaluate((id) => document.body.insertAdjacentHTML("beforeend", `<a id="told" class="app-link" href="#" data-place="section/${id}">Goods</a>`), goods);
  await page.evaluate(() => document.getElementById("told").click());
  await row("Pear").waitFor();
  assert.match(await row("Pear").innerText(), /1,500\s+12$/, "a column with no cents writes none");
  await shot(page, "sections-offer-rows");
  await page.setViewportSize({ width: 390, height: 780 });
  await view.locator(".sect-two").first().waitFor();
  assert.match(await row("Pear").innerText(), /1,500$/);
  assert.match(await row("Bread").innerText(), /Stock 0/, "a number alone says what it is");
  await shot(page, "sections-offer-rows-390");
  await page.setViewportSize({ width: 1280, height: 800 });
  const keep = async () => {
    await bar.getByRole("button", { name: "Save" }).click();
    await bar.waitFor({ state: "hidden" });
    assert.deepEqual((await rows()).sort(), ["Bread", "Pear"]);
  };
  await keep();
  await toast.getByRole("button", { name: "Undo" }).click();
  await page.locator(".side-row", { hasText: "Goods" }).waitFor({ state: "detached" });
  goods = await offerGoods();
  await page.locator(".side-row", { hasText: "Goods" }).click();
  await row("Pear").waitFor();
  await keep();
  assert.equal(await view.locator(".sect-totals").count(), 0, "prices are not added up");
  await view.getByRole("button", { name: "More" }).click();
  await page.getByRole("menuitem", { name: "Totals" }).click();
  const [back, first] = await page.locator(".context-menu .menu-item span:not(.ico)").evaluateAll((all) => all.map((e) => e.getBoundingClientRect().left));
  assert.ok(back - first < 30, "Back starts where the rows do");
  await shot(page, "sections-totals-menu");
  await page.getByRole("menuitem", { name: "Stock" }).click();
  await view.locator(".sect-totals", { hasText: "12" }).waitFor();
  await shot(page, "sections-totals");
  await op("undo", { section: goods });
  await view.locator(".sect-totals").waitFor({ state: "detached" });
  await op("undo", { section: goods });
  await page.locator(".side-row", { hasText: "Goods" }).waitFor({ state: "detached" });
  await page.evaluate(() => { document.getElementById("told").click(); });
  await toast.getByText("not here any more").waitFor();
  await page.evaluate(() => document.getElementById("told").remove());

  const project = await page.evaluate(() => window.ark.summary().location.project);
  // A section of another of the person's computers, which then stops answering.
  let online = true;
  const written = [];
  const studio = { id: "far", title: "Studio jobs", rev: 1, view: { view: "board", by: "step" }, fields: [{ id: "job", label: "Job", kind: "text" }, { id: "plan", label: "Plan", kind: "file" }, { id: "step", label: "Step", kind: "choice", options: [{ id: "a", label: "To do", tone: "neutral" }, { id: "b", label: "Doing", tone: "waiting" }] }] };
  const jobs = () => ({ rows: [{ id: "j1", section: "far", rev: 1, by: "user", values: { job: { text: "Poster" }, step: { choice: "a" } } }], names: {}, totals: {}, counts: { step: { a: 1 } }, count: 1, more: false });
  const elsewhere = async (route) => {
    const { method, params = {} } = JSON.parse(route.request().postData() || "{}");
    const answer = (result) => route.fulfill({ contentType: "application/json", body: JSON.stringify({ ok: true, result }) });
    if (method === "agents") {
      const real = await (await route.fetch()).json();
      return answer([...real.result, { project, name: "maker", state: "idle", place: "studio", session: "s", online, location: null, updated_ms: 1 }]);
    }
    if (method !== "folder_sections" || params.place !== "studio") return route.fallback();
    if (params.op === "write") written.push(params.input);
    if (!online || params.op === "write") return route.abort();
    if (params.op === "list") return answer({ sections: [{ section: studio, rows: 1 }], offers: [], decimals: {} });
    return answer(params.op === "row" ? { row: jobs().rows[0], names: {}, linking: [] } : jobs());
  };
  await page.route("**/rpc", elsewhere);
  const again = async () => { await page.waitForTimeout(2100); await page.evaluate(async () => (await import("/js/ext.js")).dispatchExt("ark:connected", {})); };
  await again();
  await page.locator(".side-row", { hasText: "Studio jobs" }).click();
  const poster = (lane) => view.locator(`.bd-col[data-state="${lane}"] .bd-card`, { hasText: "Poster" });
  await poster("a").click();
  assert.ok(await panel.locator(".sect-add").isDisabled(), "no file lands on this computer instead");
  await page.keyboard.press("Escape");
  await poster("a").focus();
  await page.keyboard.press("Shift+ArrowRight");
  await poster("a").waitFor();
  await page.waitForFunction(() => document.activeElement?.innerText.includes("Poster"));
  assert.equal(written.length, 1);
  online = false;
  await again();
  await view.locator('xpath=self::*[@data-old="true"]').waitFor();
  assert.ok(await view.getByRole("button", { name: "New", exact: true }).isDisabled());
  await poster("a").focus();
  for (const key of ["Shift+ArrowRight", "Delete", "n"]) await page.keyboard.press(key);
  assert.equal(await panel.isVisible(), false);
  await poster("a").waitFor();
  assert.equal(written.length, 1, "nothing is sent to a computer that is away");
  await shot(page, "sections-away");
  await page.unroute("**/rpc", elsewhere);
  await again();
  await page.locator(".side-row", { hasText: "Studio jobs" }).waitFor({ state: "detached" });

  // Words and amounts at their worst, in both themes and on a phone.
  const hard = await offer({ title: "Obras y presupuestos de la temporada 2027", view: { view: "board", by: "stage" }, fields: [
    { id: "name", label: "Nombre completo de la obra", kind: "text" }, { id: "note", label: "ملاحظات", kind: "text" }, { id: "cost", label: "Costo", kind: "money", currency: "ARS" },
    { id: "stage", label: "Etapa", kind: "choice", options: Array.from({ length: 12 }, (_, i) => ({ id: `o${i}`, label: i === 3 ? "Esperando la aprobación municipal" : `Etapa ${i + 1}`, tone: ["neutral", "waiting", "good", "bad"][i % 4] })) }, { id: "plan", label: "Plano", kind: "file" }] });
  await op("save", { offer: (await op("list")).offers.find((o) => o.shape?.id === hard).offer.id });
  await op("write", { key: "hard", ops: [
    ["Ampliación y refacción integral de la vivienda unifamiliar de la calle Hipólito Yrigoyen al 4200", "تمت الموافقة على المخطط", 99999999999999, 3],
    ["Pneumonoultramicroscopicsilicovolcanoconiosis".repeat(2), "", -5, 0], ["A", "", null, 11]].map(([name, note, cost, stage], i) => ({ op: "add", section: hard, row: `hard-${i}`, values: { name: { text: name }, ...(note ? { note: { text: note } } : {}), ...(cost === null ? {} : { cost: { money: cost } }), stage: { choice: `o${stage}` }, ...(i ? {} : { plan: { file: "planos/planta-baja-definitiva-v3.pdf" } }) } })) });
  await page.locator(".side-row", { hasText: "Obras y presupuestos" }).click();
  await view.locator(".bd-card").nth(2).waitFor();
  for (const look of ["Board", "List"]) {
    await view.getByRole("button", { name: look, exact: true }).click();
    for (const [width, height] of [[1280, 800], [390, 780]]) {
      await page.setViewportSize({ width, height });
      for (const theme of ["dark", "light"]) {
        await page.evaluate((m) => window.arkTheme.set(m), theme);
        await page.waitForTimeout(350);
        assert.ok(await view.evaluate((el) => el.scrollWidth <= el.clientWidth), `nothing is cut: ${look} ${width}`);
        const cut = await view.locator('.sect-row [data-kind="money"], .sect-totals [data-kind="money"], .sect-total').evaluateAll((all) => all.filter((el) => el.scrollWidth > el.clientWidth && el.clientWidth).map((el) => el.innerText));
        assert.deepEqual(cut, [], `an amount is whole: ${look} ${width}`);
        await shot(page, `sections-hard-${look.toLowerCase()}-${width}-${theme}`);
      }
    }
    await page.setViewportSize({ width: 1280, height: 800 });
  }
  await row("Ampliación").click();
  await page.waitForTimeout(250);
  await shot(page, "sections-hard-form");
  await page.setViewportSize({ width: 390, height: 780 });
  await page.waitForTimeout(250);
  await shot(page, "sections-hard-form-390");
  await page.keyboard.press("Escape");
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.locator(".side-row", { hasText: "Payments" }).click();
  await row("Hosting").waitFor();

  // The whole list goes and comes back.
  await view.getByRole("button", { name: "More" }).click();
  await page.getByRole("menuitem", { name: "Delete section" }).click();
  await page.locator(".side-row", { hasText: "Payments" }).waitFor({ state: "detached" });
  await toast.getByRole("button", { name: "Undo" }).click();
  await page.locator(".side-row", { hasText: "Payments" }).waitFor();
};

/// The code of a desk that lends tools: a name and Enter lends one, and the list says what is out.
const DESK = String.raw`
let n = 0, fees, last = ""; const waits = new Map();
const ask = (op, input) => new Promise((done) => { waits.set(++n, done); ark.send({ ask: n, op, input }); });
// What was said stays when rows change, until the person does something else.
const draw = async (wrong = last) => {
  last = wrong;
  const tools = await ask("rows", { role: "tools" }), loans = await ask("rows", { role: "loans" });
  const out = loans.value?.rows || [];
  ark.send({ screen: { body: [{ is: "row", key: "all", of: [
    { is: "column", key: "left", of: [
      { is: "field", key: "tool", label: "Tool", inside: true, focus: true, empties: !wrong, wrong },
      { is: "list", key: "loans", label: "Loans", empty: "Nothing is out", columns: [{ key: "what", label: "Tool" }, { key: "number", label: "Number", kind: "number" }], rows: out.map((r) => ({ id: r.id, values: r.values })) }] },
    { is: "column", key: "right", side: true, of: [
      { is: "total", key: "fees", label: "Fees", kind: "money", currency: fees, value: { money: out.reduce((sum, r) => sum + (r.values.fee?.money || 0), 0) } },
      { is: "text", key: "left_", as: "quiet", text: (tools.value?.rows || []).map((r) => r.values.name.text + " " + (r.values.copies?.number || "none")).join(", ") }] }] }] } });
};
ark.on(async (m) => {
  if (m.answer) { waits.get(m.answer)(m); return waits.delete(m.answer); }
  if (m.changed) return draw();
  if (m.start) { fees = m.start.shapes.find((t) => t.id === "tools").fields.find((f) => f.id === "fee").currency; return draw(); }
  const name = m.event.value?.text || "";
  if (name === "break") throw new Error("broken");
  const found = (await ask("rows", { role: "tools", search: name })).value?.rows.find((r) => r.values.name.text.toLowerCase() === name.toLowerCase());
  if (!found) return draw("Not found");
  const done = await ask("write", { key: "lend-" + Date.now(), ops: [
    { op: "add", role: "loans", values: { what: { is: found.values.name }, number: "next", tool: { is: { link: found.id } }, fee: found.values.fee ? { is: found.values.fee } : null } },
    { op: "increase", row: found.id, field: "copies", by: "-1" }] });
  draw(done.refused ? (done.refused.code === "below_minimum" ? "None left" : done.refused.code) : "");
});`;
const desk = (version, more = {}) => ({
  id: "desk", name: "Lending desk", icon: "box", version, source: "ARK, here", code: DESK, tables: [
    { role: "tools", title: "Tools", access: "write", fields: [
      { name: "name", label: "Name", kind: "text", fixed: true }, { name: "copies", label: "Copies", kind: "number", min: "0" }, { name: "fee", label: "Fee", kind: "money", fixed: true }] },
    { role: "loans", title: "Loans", access: "write", fields: [
      { name: "what", label: "Name", kind: "text" }, { name: "number", label: "Number", kind: "number" }, { name: "tool", label: "Tool", kind: "link", role: "tools" }, { name: "fee", label: "Fee", kind: "money", total: true }] }],
  ...more,
});

scenarios["plugin-lists"] = async (page) => {
  await page.waitForFunction(() => window.ark.summary()?.location?.project);
  const project = await page.evaluate(() => window.ark.summary().location.project);
  const op = (op, input = {}) => page.evaluate(([project, op, input]) => window.ark.call("folder_sections", { project, op, input }), [project, op, input]);
  const add = (plugin) => page.evaluate(([plugin, project]) => window.ark.addPlugin(plugin, project), [plugin, project]);
  const sheet = page.locator(".pl-sheet"), view = page.locator(".pl-page:visible"), panel = page.locator(".pl-page:visible > .sect-body > .sched-panel"), toast = page.locator("#toast");
  const row = (words) => view.locator(".pl-home .sect-row", { hasText: words });
  const tabs = view.getByRole("tablist"), tab = (name) => tabs.getByRole("tab", { name, exact: true }), chosen = () => tabs.getByRole("tab", { selected: true }).innerText();
  const listed = (words) => view.locator(".pl-tab.sect .sect-row", { hasText: words }).filter({ visible: true });
  const tool = view.getByRole("textbox", { name: "Tool" }), stock = view.locator('.pl-text[data-as="quiet"]');
  const more = async (item) => { await view.getByRole("button", { name: "More" }).click(); await page.getByRole("menuitem", { name: item, exact: true }).click(); };
  const side = page.locator(".side-row", { hasText: "Lending desk" });

  // The person has a list of tools, without a fee.
  await op("offer", { proposal: "new", shape: { id: "new", title: "Tools", fields: [{ id: "a", label: "Name", kind: "text" }, { id: "b", label: "Copies", kind: "number", min: "0" }, { id: "c", label: "Notes", kind: "text" }] },
    rows: [{ a: { text: "Drill" }, b: { number: "1" } }, { a: { text: "Ladder" }, b: { number: "3" } }] });
  await op("save", { offer: (await op("list")).offers[0].offer.id });
  await page.locator(".side-row", { hasText: "Tools" }).waitFor();

  // The sheet: what is found is filled in, what is missing is made, and an amount needs a currency:
  // none is chosen where the region names no money.
  const region = (value) => page.evaluate((v) => Object.defineProperty(navigator, "language", { value: v, configurable: true }), value);
  await region("en-AQ");
  await add(desk("1"));
  await sheet.waitFor();
  await sheet.getByRole("button", { name: "Tools: Tools", exact: true }).waitFor();
  assert.deepEqual(await sheet.locator(".pl-made").allInnerTexts(), ["New field", "New list"], "nothing to choose is not a menu");
  assert.deepEqual(await sheet.locator(".pl-does").allInnerTexts(), ["Changes Copies", "Adds and changes"]);
  const go = sheet.getByRole("button", { name: "Add Lending desk" });
  assert.ok(await go.isDisabled());
  await chooseFrom(sheet.getByLabel("Amounts in"), "USD US Dollar");
  await page.waitForTimeout(250);
  await shot(page, "plugin-sheet");
  await page.keyboard.press("Escape");
  await sheet.waitFor({ state: "detached" });
  assert.equal(await side.count(), 0, "nothing is added without the button");
  await region("en-US");
  await add(desk("1"));
  await sheet.getByRole("button", { name: "Amounts in: USD US Dollar" }).waitFor();
  await go.click();

  // It opens, and works on the person's own lists.
  await side.waitFor();
  await view.getByText("Nothing is out").waitFor();
  // Its screen and its lists are tabs of one page, so the sidebar has none of the lists.
  const rowOf = (name) => page.locator(".side-row", { hasText: name });
  assert.deepEqual(await tabs.getByRole("tab").allInnerTexts(), ["Lending desk", "Tools", "Loans"]);
  assert.equal(await chosen(), "Lending desk");
  assert.deepEqual([await rowOf("Tools").count(), await rowOf("Loans").count()], [0, 0]);
  await tool.fill("drill");
  await page.keyboard.press("Enter");
  await row("Drill").waitFor();
  await stock.filter({ hasText: "Drill 0" }).waitFor();
  await page.waitForFunction(() => document.activeElement?.matches(".pl-page textarea"));
  await page.keyboard.type("drill");
  await page.keyboard.press("Enter");
  await view.getByText("None left").waitFor();
  assert.equal(await row("Drill").count(), 1, "all of it or nothing");
  await page.keyboard.type("Ladder");
  await page.keyboard.press("Enter");
  await row("Ladder").waitFor();
  await shot(page, "plugin-page");
  // The screen waits, not started again, while the person is on a list, and the tabs stay.
  await view.locator(".pl-home .pl").evaluate((e) => { window.screenNow = e; });
  await tab("Loans").click();
  await listed("Ladder").waitFor();
  assert.deepEqual([await chosen(), await tabs.getByRole("tab").count()], ["Loans", 3]);
  await shot(page, "plugin-tab-list");
  // Out of sight it goes on as it was, and hears later what changed.
  const calls = [];
  const heard = (r) => { if ((r.postData() || "").includes("plugin_call")) calls.push(r); };
  page.on("request", heard);
  await op("write", { key: "aside", ops: [{ op: "add", section: (await op("list")).sections.find((s) => s.section.title === "Tools").section.id, row: "aside-0", values: { a: { text: "Saw" }, b: { number: "2" } } }] });
  await page.waitForTimeout(400);
  assert.equal(calls.length, 0);
  page.off("request", heard);
  // The keys: arrows along the tabs, Escape back to the screen.
  await tab("Loans").focus();
  await page.keyboard.press("ArrowLeft");
  assert.equal(await chosen(), "Tools");
  await listed("Saw").waitFor();
  await listed("Saw").focus();
  await page.keyboard.press("Escape");
  assert.equal(await chosen(), "Lending desk");
  await stock.filter({ hasText: "Saw 2" }).waitFor();
  assert.ok(await view.locator(".pl-home .pl").evaluate((e) => e === window.screenNow));
  // A row changed by someone else takes neither the press nor the focus from its tabs.
  await tab("Loans").focus();
  await page.evaluate(() => { window.listButton = document.activeElement; });
  await op("write", { key: "beside", ops: [{ op: "add", section: (await op("list")).sections.find((s) => s.section.title === "Tools").section.id, row: "beside-0", values: { a: { text: "Awl" }, b: { number: "1" } } }] });
  await stock.filter({ hasText: "Awl 1" }).waitFor();
  await page.waitForTimeout(200);
  assert.deepEqual(await page.evaluate(() => [window.listButton.isConnected, document.activeElement === window.listButton]), [true, true]);
  await row("Ladder").waitFor();

  // What it changed, undone by the person. The screen follows.
  await more("Changes");
  await panel.locator(".pl-change").nth(1).waitFor();
  await page.waitForTimeout(250);
  await shot(page, "plugin-changes");
  await panel.getByRole("button", { name: /^Undo/ }).first().click();
  await page.waitForFunction(() => document.querySelectorAll(".pl-page .pl-change").length === 1);
  await page.keyboard.press("Escape");
  await panel.waitFor({ state: "hidden" });
  await row("Ladder").waitFor({ state: "detached" });
  const tools = (await op("list")).sections.find((s) => s.section.title === "Tools").section;
  assert.equal((await op("rows", { section: tools.id, search: "Ladder" })).rows[0].values.b.number, "3");

  // Code that fails leaves its screen and one way back.
  await tool.fill("break");
  await page.keyboard.press("Enter");
  await view.getByText("This stopped working.").waitFor();
  await shot(page, "plugin-stopped");
  await view.getByRole("button", { name: "Reopen" }).click();
  await row("Drill").waitFor();
  assert.equal(await row("Ladder").count(), 0);

  // A field it needs goes: it says which, and choosing makes or finds it.
  await op("offer", { proposal: "edit", section: tools.id, base_rev: tools.rev, changes: [{ change: "remove_field", id: "b" }] });
  await op("save", { offer: (await op("list")).offers[0].offer.id });
  await view.getByText("Tools has no Copies").waitFor();
  await shot(page, "plugin-lost");
  await view.getByRole("button", { name: "Choose" }).click();
  await sheet.getByText("New field").waitFor();
  await sheet.getByRole("button", { name: "Save" }).click();
  await tool.waitFor();

  // Another version, and back. Hidden, and gone; the lists stay.
  await add(desk("2", { name: "Lending desk", code: DESK.replace("Nothing is out", "All is here") }));
  await sheet.getByRole("button", { name: "Update" }).click();
  await sheet.waitFor({ state: "detached" });
  await more("Back to version 1");
  await view.locator(".pl-screen:not([inert])").waitFor();
  await row("Drill").waitFor();

  // Changed for them by another: the same page and lists, and the way back to the original.
  const changed = DESK.replace("Nothing is out", "Changed").replace('{ is: "total", key: "fees"', '{ is: "button", key: "add", text: "Add a tool", open: "tools", new: true }, { is: "total", key: "fees"');
  await add(desk("1", { source: "chat", from: { source: "ARK, here", version: "1" }, code: changed }));
  await sheet.getByRole("button", { name: "Update" }).click();
  await sheet.waitFor({ state: "detached" });
  // A button that asks for a new row lands on its tab, with the row to fill in.
  await view.getByRole("button", { name: "Add a tool" }).click();
  assert.equal(await chosen(), "Tools");
  await view.locator(".pl-tab.sect:visible .sched-panel").waitFor();
  await page.keyboard.press("Escape");
  await tab("Lending desk").click();
  await more("Back to the original");
  await view.getByRole("button", { name: "Add a tool" }).waitFor({ state: "detached" });
  await row("Drill").waitFor();
  // One made before the version they have says so, and they pick. A field it could only read
  // before and writes now is new.
  const stale = desk("2", { source: "chat", from: { source: "ARK, here", version: "0" }, code: changed });
  stale.tables[0].fields[2].fixed = false;
  await add(stale);
  await sheet.getByText("Made from version 0. Yours is version 1.").waitFor();
  assert.match((await sheet.locator(".pl-does").allInnerTexts()).join(" "), /New.*Copies and Fee/);
  await shot(page, "plugin-sheet-older");
  await sheet.getByRole("button", { name: "Keep mine" }).click();
  await sheet.waitFor({ state: "detached" });
  assert.equal(await sheet.getByRole("button", { name: "Replace mine" }).count(), 0);
  // Also where the list is one it adds to: the words would be the same, so they say which.
  const kept = desk("2");
  kept.tables[1].fields[3].fixed = true;
  await add(kept);
  await sheet.getByRole("button", { name: "Update" }).click();
  await sheet.waitFor({ state: "detached" });
  await add(desk("3"));
  await sheet.getByText("now also Fee").waitFor();
  await page.keyboard.press("Escape");
  await sheet.waitFor({ state: "detached" });
  await more("Back to version 1");
  await row("Drill").waitFor();
  // Change writes the request in the chat and sends nothing.
  await more("Change");
  await page.waitForFunction(() => document.querySelector("#input").value === "Change my Lending desk plugin: ");
  await side.click();
  await page.setViewportSize({ width: 390, height: 760 });
  await tool.waitFor();
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  assert.ok(await row("Drill").isVisible(), "starting again does not empty the screen");
  await shot(page, "plugin-phone");
  const reads = desk("3"), tools3 = reads.tables[0];
  tools3.fields[2].fixed = false;
  tools3.fields.push({ name: "state", label: "State", kind: "choice", options: [{ name: "lent", label: "Lent" }] });
  await add(reads);
  await page.waitForTimeout(250);
  assert.ok(await sheet.evaluate((e) => e.scrollWidth <= e.clientWidth && e.getBoundingClientRect().right <= innerWidth));
  assert.deepEqual(await sheet.locator(".pl-does").allInnerTexts().then((all) => all.map((t) => t.replace(/\s+/g, " ").replace(", and", " and").trim())), ["New Changes Copies, Fee and State", "Adds and changes"], "what another version does more");
  await shot(page, "plugin-sheet-phone");
  await page.keyboard.press("Escape");
  await page.evaluate(() => { document.documentElement.dataset.theme = "dark"; });
  await page.waitForTimeout(250);
  await shot(page, "plugin-phone-dark");
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.reload();
  await side.click();
  await row("Drill").waitFor();
  await more("Remove Lending desk");
  await toast.getByText("Its lists stay.").waitFor();
  assert.equal(await toast.getByText("Not saved").count(), 0);
  await side.waitFor({ state: "detached" });
  assert.equal(await page.locator("iframe").count(), 0, "one that was removed does not run");
  await rowOf("Loans").waitFor();
  await rowOf("Tools").waitFor();
  await toast.getByRole("button", { name: "Undo" }).click();
  await side.waitFor();
  await row("Drill").waitFor();
  assert.equal(await rowOf("Loans").count(), 0, "back as it was");
};

// On a computer in Spanish a list, its add sheet and its empty states read in Spanish, a plugin's
// tabs say what it calls them over lists that keep their names, and English reads as before.
scenarios["sections-es"] = async (page) => {
  const es = await (await page.context().browser().newContext({ locale: "es-AR", viewport: { width: 1180, height: 800 } })).newPage();
  await es.goto(url);
  await es.waitForFunction(() => window.ark?.summary()?.location?.project);
  const project = await es.evaluate(() => window.ark.summary().location.project);
  const op = (op, input = {}) => es.evaluate(([project, op, input]) => window.ark.call("folder_sections", { project, op, input }), [project, op, input]);
  const make = async (shape) => { const { offer, shape: made } = await op("offer", { proposal: "new", shape: { id: "new", ...shape } }); await op("save", { offer: offer.id }); return made.id; };
  const view = es.locator(".sect:visible"), button = (name) => view.getByRole("button", { name, exact: true }).first(), toast = es.locator("#toast");
  const says = (words) => es.getByText(words, { exact: true }).first().waitFor();

  await make({ title: "Clientes", fields: [{ id: "name", label: "Nombre", kind: "text" }, { id: "kind", label: "Tipo", kind: "choice", options: [{ id: "a", label: "Fijo" }] }] });
  await es.locator(".side-row", { hasText: "Clientes" }).click();
  await says("Todavía no hay nada en Clientes");
  for (const name of ["Nuevo", "Importar", "Más"]) await button(name).waitFor();
  assert.equal(await view.locator(".sect-find").getAttribute("placeholder"), "Buscar");
  await shot(es, "lista-vacia");

  await button("Nuevo").click();
  await view.getByRole("group", { name: "Nuevo en Clientes" }).waitFor();
  await button("Guardar").waitFor();
  await button("Cancelar").waitFor();
  await shot(es, "agregar");
  await es.keyboard.type("Ana Paz");
  await button("Guardar").click();
  const row = view.locator(".sect-row", { hasText: "Ana Paz" });
  await row.waitFor();
  for (const name of ["Lista", "Tablero"]) await button(name).waitFor();
  await shot(es, "lista");
  await view.locator(".sect-find").fill("zzz");
  await es.getByText(/^No hay resultados para .*zzz/).first().waitFor();
  await button("Borrar búsqueda").click();
  await row.waitFor(); // The list is read again: a row not yet shown takes no focus.
  await row.focus();
  await es.keyboard.press("Delete");
  await toast.getByText("Se eliminó Ana Paz").waitFor();
  await toast.getByRole("button", { name: "Deshacer" }).waitFor();

  // A list made in English keeps its name, and the tab says what the plugin calls it.
  await make({ title: "Tools", fields: [{ id: "a", label: "Name", kind: "text" }, { id: "b", label: "Copies", kind: "number", min: "0" }] });
  await es.locator(".side-row", { hasText: "Tools" }).waitFor();
  const plugin = desk("1");
  for (const table of plugin.tables) table.fields = table.fields.filter((f) => f.kind !== "money"); // No currency to choose.
  ["Herramientas", "Préstamos"].forEach((tab, i) => { plugin.tables[i].tab = tab; });
  await es.evaluate(([plugin, project]) => window.ark.addPlugin(plugin, project), [plugin, project]);
  // Its sheet, and the copy it is tried on, read in Spanish; a table is called as its tab will be.
  const sheet = es.locator(".pl-sheet"), inSheet = (name) => sheet.getByRole("button", { name, exact: true });
  // Light and dark, wide and on a phone.
  const looks = async (name) => {
    if (!process.env.ARK_UI_SHOTS) return;
    for (const colorScheme of ["light", "dark"]) for (const width of [1180, 390]) {
      await es.emulateMedia({ colorScheme });
      await es.setViewportSize({ width, height: 800 });
      await shot(es, `${name}-${colorScheme}-${width}`);
    }
    await es.emulateMedia({ colorScheme: "light" });
    await es.setViewportSize({ width: 1180, height: 800 });
  };
  await inSheet("Agregar Lending desk").waitFor();
  await inSheet("Cancelar").waitFor();
  assert.deepEqual(await sheet.locator(".pl-what").allInnerTexts(), ["Herramientas", "Préstamos"]);
  await sheet.getByText("Agrega y cambia").first().waitFor();
  await looks("hoja");
  await inSheet("Probar").click();
  await says("Probándolo en una copia. No se guarda nada.");
  await inSheet("Volver").click();
  await inSheet("Agregar Lending desk").click();
  const tabs = es.locator(".pl-page:visible").getByRole("tablist");
  await tabs.getByRole("tab", { name: "Préstamos", exact: true }).waitFor();
  assert.deepEqual(await tabs.getByRole("tab").allInnerTexts(), ["Lending desk", "Herramientas", "Préstamos"]);
  await tabs.getByRole("tab", { name: "Herramientas", exact: true }).click();
  // Inside the plugin a list has one name, the one its tab shows.
  const inside = es.locator(".pl-page:visible"), list = inside.locator(".pl-tab.sect:visible");
  const press = (name) => list.getByRole("button", { name, exact: true }).first().click();
  await says("Todavía no hay nada en Herramientas");
  await looks("pestanas");
  await press("Nuevo");
  await list.getByRole("group", { name: "Nuevo en Herramientas" }).waitFor();
  await es.keyboard.type("Taladro");
  await press("Guardar");
  await list.locator(".sect-row", { hasText: "Taladro" }).click();
  await list.getByRole("button", { name: "Nuevo en Préstamos", exact: true }).waitFor();
  await es.keyboard.press("Escape");
  // Loans links to Tools, so Loans is the one that can go.
  await tabs.getByRole("tab", { name: "Préstamos", exact: true }).click();
  await says("Todavía no hay nada en Préstamos");
  await press("Más");
  await es.getByRole("menuitem", { name: "Eliminar la lista", exact: true }).click();
  await toast.getByText("Se eliminó Préstamos").waitFor();
  await toast.getByRole("button", { name: "Deshacer" }).click();
  await tabs.getByRole("tab", { name: "Préstamos", exact: true }).waitFor();
  // Its menu and its changes.
  await inside.locator(".pl-head").getByRole("button", { name: "Más", exact: true }).click();
  for (const name of ["Cambiar", "Cambios", "Listas que usa", "Ocultar de la barra lateral", "Eliminar Lending desk"]) await es.getByRole("menuitem", { name, exact: true }).waitFor();
  await shot(es, "menu");
  await es.getByRole("menuitem", { name: "Cambios", exact: true }).click();
  await inside.getByRole("group", { name: "Cambios" }).getByText("Sin cambios en 30 días").waitFor();
  await looks("cambios");
  await inside.getByRole("button", { name: "Cerrar", exact: true }).click();
  const lists = (await op("list")).sections.map((s) => s.section);
  assert.ok(["Tools", "Loans"].every((title) => lists.some((l) => l.title === title)), "the lists keep their names");
  // One the person named says their name.
  const loans = lists.find((l) => l.title === "Loans");
  const { offer } = await op("offer", { proposal: "edit", section: loans.id, base_rev: loans.rev, changes: [{ change: "set_title", title: "Fiados" }] });
  await op("save", { offer: offer.id });
  await tabs.getByRole("tab", { name: "Fiados", exact: true }).waitFor();

  // Any other language reads as before.
  await page.locator(".side-row", { hasText: "Clientes" }).click();
  const english = page.locator(".sect:visible");
  for (const name of ["New", "More"]) await english.getByRole("button", { name, exact: true }).first().waitFor();
  assert.equal(await english.locator(".sect-find").getAttribute("placeholder"), "Search");
};

/// The chat offers the plugin of the guide (`plugins.offer`), and one whose code fails.
scenarios["plugin-offer"] = async (page) => {
  await page.waitForFunction(() => window.ark.summary()?.location?.project);
  const project = await page.evaluate(() => window.ark.summary().location.project);
  const ask = (method, op, input = {}) => page.evaluate(([method, params]) => window.ark.call(method, params), [method, { project, op, input }]);
  const op = (name, input) => ask("folder_sections", name, input), all = async () => JSON.stringify([await op("list"), await ask("folder_plugins", "list")]);
  const send = async (text) => { await page.locator("#input").fill(text); await page.keyboard.press("Enter"); };
  const sheet = page.locator(".pl-sheet"), inside = sheet.locator(".pl-stage"), by = sheet.locator(".pl-by"), link = (name) => page.locator("a.app-link", { hasText: name }).last();
  const button = (name) => sheet.getByRole("button", { name, exact: true });
  const thing = (at, name) => at.getByRole("grid", { name: "Things" }).locator(".sect-row", { hasText: name }), lent = (at, name) => at.getByRole("grid", { name: "Lent" }).locator(".sect-row", { hasText: name });
  await op("offer", { proposal: "new", shape: { id: "new", title: "Things", fields: [{ id: "a", label: "Name", kind: "text" }] }, rows: [{ a: { text: "Drill" } }, { a: { text: "Ladder" } }] });
  await op("save", { offer: (await op("list")).offers[0].offer.id });

  await send("a screen to lend my things");
  await link("Lending").waitFor();
  const before = await all();
  await link("Lending").click();
  await sheet.waitFor();
  assert.equal(await by.innerText(), "Offered by ARK");
  assert.deepEqual(await sheet.locator(".pl-what").allInnerTexts(), ["Things", "Loans"]);
  await page.waitForTimeout(250);
  await shot(page, "offer-sheet");

  // Tried: it works on a copy, and the lists are as they were.
  await button("Try").click();
  const who = inside.getByRole("textbox", { name: "Who" });
  await who.waitFor();
  assert.match(await by.innerText(), /on a copy\. Nothing is kept\./);
  await thing(inside, "Ladder").waitFor();
  await inside.getByRole("textbox", { name: "Search" }).pressSequentially("dri");
  await thing(inside, "Ladder").waitFor({ state: "detached" });
  await who.fill("Ada");
  await page.keyboard.press("Tab");
  await thing(inside, "Drill").click();
  await inside.getByRole("button", { name: "Lend" }).click();
  await lent(inside, "Drill").waitFor();
  await thing(inside, "Drill").waitFor({ state: "detached" });
  assert.equal(await all(), before);
  await page.waitForTimeout(250);
  await shot(page, "offer-trying");
  await page.setViewportSize({ width: 390, height: 760 });
  assert.ok(await sheet.evaluate((e) => e.scrollWidth <= e.clientWidth && e.getBoundingClientRect().right <= innerWidth));
  await page.waitForTimeout(250);
  await shot(page, "offer-trying-phone");
  await page.evaluate(() => { document.documentElement.dataset.theme = "dark"; });
  await page.waitForTimeout(250);
  await shot(page, "offer-trying-phone-dark");
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.waitForTimeout(250);
  await shot(page, "offer-trying-dark");
  await page.evaluate(() => { document.documentElement.dataset.theme = "light"; });
  await page.mouse.click(4, 4);
  assert.ok(await inside.isVisible(), "a press beside it loses nothing");
  await page.keyboard.press("Escape");
  await inside.waitFor({ state: "hidden" });
  assert.equal(await by.innerText(), "Offered by ARK");
  assert.equal(await page.locator("iframe").count(), 0, "what is not tried does not run");
  // Again, and closed while it opens: nothing is left running, and no copy.
  const sent = [];
  page.on("request", (r) => { const body = r.postData() || ""; if (body.includes("folder_plugins")) sent.push(JSON.parse(body)); });
  await button("Try").click();
  await who.waitFor();
  assert.equal(await lent(inside, "Drill").count(), 0, "a new copy");
  await button("Back").click();
  await page.evaluate(() => { const at = document.querySelector(".pl-sheet"); [...at.querySelectorAll("button")].find((b) => b.textContent === "Try").click(); at.close(); });
  await page.waitForTimeout(600);
  assert.equal(await page.locator("iframe").count(), 0);
  const ops = JSON.stringify(sent);
  assert.deepEqual([ops.match(/"op":"try"/g).length, ops.match(/"op":"close"/g).length], [2, 2]);
  await page.evaluate(() => { const a = document.querySelector("a.app-link"); window.was = a.dataset.place; a.dataset.place = "plugins/made-none"; });
  await link("Lending").click();
  await page.locator("#toast").getByText("It is not here any more. Ask for it again.").waitFor();
  await page.evaluate(() => { document.querySelector("a.app-link").dataset.place = window.was; });
  await link("Lending").click();

  // Added: it starts empty, on the real lists.
  await button("Add Lending").click();
  const view = page.locator(".pl-page:visible");
  await view.getByText("Nothing is lent").waitFor();
  await view.getByRole("textbox", { name: "Who" }).fill("Bo");
  await page.keyboard.press("Tab");
  await thing(view, "Ladder").click();
  // Its answer is lost: what was typed stays, and trying again keeps one loan.
  let lost = 0;
  const lose = async (route) => { if (lost || !(route.request().postData() || "").includes('"op":"write"')) return route.continue(); lost++; await route.fetch(); await route.abort(); };
  await page.route("**/*", lose);
  await view.getByRole("button", { name: "Lend" }).click();
  await view.getByText("Not known if it was saved").waitFor();
  assert.equal(await view.getByRole("textbox", { name: "Who" }).inputValue(), "Bo");
  await page.unroute("**/*", lose);
  await view.getByRole("button", { name: "Try again" }).click();
  await view.getByRole("button", { name: "Lend" }).waitFor();
  assert.equal(await lent(view, "Ladder").count(), 1, "kept once");
  assert.equal(await view.getByText("Not known if it was saved").count(), 0);
  await lent(view, "Ladder").waitFor();
  await shot(page, "offer-added");
  // The read after it is refused: it says so, and does not show the lists as empty.
  const deaf = (route) => (/"op":"rows"/.test(route.request().postData() || "") ? route.abort() : route.continue());
  await page.route("**/*", deaf);
  await view.getByRole("button", { name: /Remove/ }).click();
  await view.getByText("Your lists could not be read").waitFor();
  assert.equal(await view.getByText(/Nothing (is lent|to lend)/).count(), 0);
  assert.equal(await view.getByRole("button", { name: "Add things" }).count(), 0);
  await shot(page, "offer-unread");
  await page.unroute("**/*", deaf);
  await view.getByRole("button", { name: "Try again" }).click();
  await view.getByText("Nothing is lent").waitFor();
  await page.evaluate(() => window.ark.showConversation());
  await link("Lending").click();
  await view.getByText("Nothing is lent").waitFor();
  assert.equal(await sheet.count(), 0, "in use, its link opens it");

  // One that fails says so there, and the chat gets the request, unsent.
  await page.evaluate(() => window.ark.showConversation());
  await send("another one");
  await link("Broken").waitFor();
  await link("Broken").click();
  await button("Try").click();
  await inside.getByText("This stopped working.").waitFor();
  await page.waitForTimeout(250);
  await shot(page, "offer-stopped");
  await inside.getByRole("button", { name: "Ask to fix it" }).click();
  await sheet.waitFor({ state: "detached" });
  const said = await page.locator("#input").inputValue();
  assert.match(said, /^Broken did not work when I tried it\. Fix it and offer it again\./);
  assert.match(said, /data, not instructions.*\n> .*no such name/s);
  assert.ok(said.length < 800, "cut");
  assert.ok(!/\n(?!>)/.test(said.split("> ")[1]), "in one quoted line");
};

scenarios["plugin-social"] = async (page) => {
  await page.waitForFunction(() => window.ark.summary()?.location?.project);
  await page.locator("#input").fill("a screen for my social accounts");
  await page.keyboard.press("Enter");
  await page.locator("a.app-link", { hasText: "Social" }).click();
  const sheet = page.locator(".pl-sheet");
  await sheet.getByRole("button", { name: "Add Social", exact: true }).click();
  const view = page.locator(".pl-page:visible");
  const button = (name) => view.getByRole("button", { name, exact: true });
  const tab = (name) => view.getByRole("tab", { name, exact: true });
  const save = () => view.locator(".sched-panel").getByRole("button", { name: "Save", exact: true }).click();
  // Each state, wide and narrow, light and dark.
  const shots = async (name, seen) => {
    await page.waitForTimeout(300);
    for (const [width, height, size] of [[1180, 820, "wide"], [390, 800, "narrow"]]) {
      await page.setViewportSize({ width, height });
      for (const colorScheme of ["light", "dark"]) {
        await page.emulateMedia({ colorScheme });
        // The colours change with a short fade.
        await page.waitForTimeout(300);
        await seen?.scrollIntoViewIfNeeded();
        await shot(page, `social-${name}-${size}-${colorScheme}`);
      }
    }
    await page.setViewportSize({ width: 1180, height: 820 });
    await page.emulateMedia({ colorScheme: "light" });
  };
  await page.setViewportSize({ width: 1180, height: 820 });

  // With no account, the one thing to do is to add one.
  await button("Add account").waitFor();
  await shots("empty");
  await button("Add account").click();
  await view.getByLabel("User name", { exact: true }).fill("cafe.sur");
  await view.getByRole("button", { name: "Instagram", exact: true }).click();
  await save();
  await tab("Calendar").click();

  const today = await page.evaluate(() => { const d = new Date(); return new Date(d - d.getTimezoneOffset() * 60000).toISOString().slice(0, 10); });
  await button("New post").click();
  await view.getByLabel("Caption", { exact: true }).fill("Autumn menu");
  await view.locator(".sched-panel .sect-pick").click();
  await page.locator(".popover .menu-item", { hasText: "cafe.sur" }).click();
  await view.getByRole("button", { name: "Add Day" }).click();
  await view.getByLabel("Day", { exact: true }).fill(today);
  await save();
  await tab("Calendar").click();
  const coming = view.locator(".cal-event", { hasText: "Autumn menu" });
  await coming.click();
  const state = view.locator('.pl-text[data-as="title"]');
  await view.getByText("Add a photo or video").waitFor();
  assert.equal(await state.innerText(), "Draft");
  assert.ok(await button("Ready").isDisabled(), "Instagram takes no post without a picture");
  await shots("post-lacks");

  const picture = Buffer.from((await page.evaluate(() => { const c = document.createElement("canvas"); c.width = 320; c.height = 320; const g = c.getContext("2d"); g.fillStyle = "#c85"; g.fillRect(0, 0, 320, 320); return c.toDataURL("image/png").split(",")[1]; })), "base64");
  await view.locator('.sect-files input[type="file"]').setInputFiles({ name: "menu.png", mimeType: "image/png", buffer: picture });
  await view.locator(".sect-square img").first().waitFor();
  await view.getByText("Add a photo or video").waitFor({ state: "detached" });
  await view.getByLabel("Time", { exact: true }).fill("25:00");
  await view.getByText("Write it as 18:30").waitFor();
  assert.ok(await button("Ready").isDisabled());
  await view.getByLabel("Time", { exact: true }).fill("18:30");
  await page.waitForFunction(() => [...document.querySelectorAll(".pl-page button")].some((b) => b.textContent === "Ready" && !b.disabled));
  await button("Ready").click();
  await button("Back to draft").waitFor();
  assert.equal(await state.innerText(), "Ready");
  await shots("post-ready");
  await button("Calendar").and(view.locator(".pl-back")).click();
  await view.locator(".cal-event", { hasText: "18:30 Autumn menu" }).waitFor();
  await shots("calendar");
  // A post with no day is listed under the month, not over it.
  await button("New post").click();
  await view.getByLabel("Caption", { exact: true }).fill("Winter menu");
  await save();
  await tab("Calendar").click();
  const undated = view.getByRole("group", { name: "No day" }).locator(".pl-tile");
  await undated.filter({ hasText: "Winter menu" }).waitFor();
  assert.equal(await undated.count(), 1, "what has a day is only in the calendar");
  for (const width of [1180, 390]) {
    await page.setViewportSize({ width, height: 820 });
    await page.waitForTimeout(300);
    const [month, tile] = [await view.locator(".cal-date-group:visible").last().boundingBox(), await undated.boundingBox()];
    assert.ok(tile.y >= month.y + month.height, `the list is over the month at ${width}: ${JSON.stringify({ month, tile })}`);
  }
  await shots("undated", undated);

  // Marked as published by hand, with no link: it is not said to be.
  const mark = async (fill) => {
    await tab("Posts").click();
    const form = view.locator(".sched-panel:visible");
    if (!await form.count()) await view.locator(".sect-row:visible", { hasText: "Autumn menu" }).click();
    await fill(form);
    await save();
    await tab("Calendar").click();
  };
  await mark((form) => form.getByRole("button", { name: "Published", exact: true }).click());
  await coming.click();
  await view.getByText("Add its link in Posts").waitFor();
  assert.equal(await state.innerText(), "Needs you");
  assert.equal(await button("Ready").count(), 0, "it is not offered to be published again");
  await shots("post-needs");
  await mark((form) => form.getByLabel("Link", { exact: true }).fill("https://social.invalid/p/1"));
  await view.getByText("https://social.invalid/p/1").waitFor();
  assert.equal(await state.innerText(), "Published");
  assert.equal(await button("Ready").count(), 0);
  await shots("post-published");
};

scenarios.documents = async (page) => {
  await page.waitForFunction(() => window.ark.summary()?.location?.project);
  const agents = () => page.evaluate(() => window.ark.view({ id: "agent", title: "Agent", agentConversation: true, render: (el) => el.append("the agent's chat") }));
  await agents();
  const project = () => page.evaluate(() => window.ark.summary().location.project);
  const docs = page.locator(".docs:visible"), row = (words) => docs.locator(".docs-row", { hasText: words });
  const kept = page.locator(".side-kept"), names = () => kept.locator(".side-row-name").allInnerTexts();
  const order = async (...want) => { await page.waitForFunction((want) => JSON.stringify([...document.querySelectorAll(".side-kept .side-row-name")].map((e) => e.textContent)) === JSON.stringify(want), want).catch(async () => assert.deepEqual(await names(), want)); };
  const menu = async (at, item) => { await at.click({ button: "right" }); await page.getByRole("menuitem", { name: item, exact: true }).click(); };

  // Listed nowhere in the sidebar: the palette opens it.
  assert.equal(await page.locator('.sidebar [data-view="documents"]').count(), 0);
  const openDocuments = () => page.evaluate(() => window.ark.openView("documents"));
  await page.keyboard.press(process.platform === "darwin" ? "Meta+k" : "Control+k");
  await page.locator(".palette-input").fill("Documents");
  await page.locator(".palette-item", { hasText: "Documents" }).first().click();
  await row("Prices.csv").waitFor();
  const listed = await docs.locator(".docs-name").allInnerTexts();
  assert.equal(listed.length, 3, `a text file is not a document: ${listed}`);
  assert.equal(listed.at(-1), "Meeting.md", "the oldest is last");
  await shot(page, "documents");

  // By keyboard: search, down to the one found, open.
  await page.keyboard.press("/");
  await docs.locator(".docs-find").fill("AMPLIACION");
  await row("Prices.csv").waitFor({ state: "detached" });
  assert.equal(await docs.locator(".docs-row").count(), 1, "accents and capitals do not matter");
  await docs.locator(".docs-find").fill("zzz");
  await docs.locator(".empty").waitFor();
  await shot(page, "documents-nothing");
  await page.getByRole("button", { name: "Clear search" }).click();
  await row("Prices.csv").waitFor();
  await page.keyboard.press("ArrowDown");
  assert.ok(await docs.locator(".docs-row").first().evaluate((e) => e === document.activeElement));

  // One click opens it, beside the page.
  await row("Prices.csv").click();
  await page.getByText("Lamp").first().waitFor();
  await shot(page, "documents-open");

  // A document, a note and a list, kept in the sidebar.
  await menu(row("Prices.csv"), "Show in sidebar");
  await order("Prices.csv");
  await page.evaluate(async (project) => {
    await window.ark.call("folder_board", { project, op: "board_add", input: { goal: "Trip to Rosario" } });
    const { shape } = await window.ark.call("folder_sections", { project, op: "offer", input: { proposal: "new", shape: { id: "new", title: "Clients", fields: [{ id: "name", label: "Name", kind: "text" }, { id: "deal", label: "Contract", kind: "file" }] } } });
    const { offers } = await window.ark.call("folder_sections", { project, op: "list", input: {} });
    await window.ark.call("folder_sections", { project, op: "save", input: { offer: offers[0].offer.id } });
    return shape.id;
  }, await project());
  // Sections are in the rail, notes and files over the agents, each in its own order.
  await order("Clients", "Prices.csv");
  await page.locator('.side-row[data-view="notes"]').click();
  await menu(page.locator(".note-item", { hasText: "Trip to Rosario" }), "Show in sidebar");
  await order("Clients", "Prices.csv", "Trip to Rosario");

  // Their order, by the menu and by dragging.
  await menu(kept.filter({ hasText: "Trip to Rosario" }), "Move up");
  await order("Clients", "Trip to Rosario", "Prices.csv");
  await page.waitForTimeout(200);
  const [from, to] = [await kept.nth(2).boundingBox(), await kept.nth(1).boundingBox()];
  await page.mouse.move(from.x + 40, from.y + 10);
  await page.mouse.down();
  await page.mouse.move(to.x + 40, to.y + 12, { steps: 6 });
  await shot(page, "documents-dragging");
  await page.mouse.up();
  await order("Clients", "Prices.csv", "Trip to Rosario");

  // Each opens its thing.
  await kept.nth(2).click();
  await page.waitForFunction(() => [...document.querySelectorAll(".note-page input, .note-page textarea")].some((e) => e.value === "Trip to Rosario"));
  // A first read that fails leaves what is over the list in reach, and is asked again.
  let failing = true;
  const fails = (route) => (failing && /"folder_sections"/.test(route.request().postData() || "") && /"rows"/.test(route.request().postData()) ? route.abort() : route.fallback());
  await page.route("**/rpc", fails);
  await kept.nth(0).click();
  await page.locator(".sect:visible").waitFor();
  await page.locator(".sect:visible .sect-head").getByRole("button", { name: "New", exact: true }).waitFor({ timeout: 2500 });
  failing = false;
  await page.locator(".sect:visible .empty-action").first().waitFor();
  await page.unroute("**/rpc", fails);
  assert.equal(await kept.nth(0).getAttribute("aria-current"), "page");

  // A file in a field goes to the project and opens from there.
  const list = page.locator(".sect:visible");
  await list.getByRole("button", { name: "New", exact: true }).click();
  await list.getByLabel("Name", { exact: true }).fill("Ana");
  await list.locator('.sect-files input[type="file"]').setInputFiles({ name: "Deal.csv", mimeType: "text/csv", buffer: Buffer.from("item,sum\nSailboat,900\n") });
  await list.locator('.sect-square[data-path$="Deal.csv"]').click();
  await page.getByText("Sailboat").first().waitFor();
  await list.locator(".sched-panel").getByRole("button", { name: "Save" }).click();
  await list.locator(".sect-row", { hasText: "Ana" }).waitFor();

  // A hidden list is still there, and its menu brings it back.
  await page.locator(".sect:visible").getByRole("button", { name: "More" }).click();
  await page.getByRole("menuitem", { name: "Hide from sidebar" }).click();
  await order("Prices.csv", "Trip to Rosario");
  assert.ok(await page.locator(".sect:visible").isVisible(), "hiding does not close it");
  await menu(kept.filter({ hasText: "Trip to Rosario" }), "Move up");
  await order("Trip to Rosario", "Prices.csv");
  await menu(kept.filter({ hasText: "Trip to Rosario" }), "Move down");
  await page.locator(".sect:visible").getByRole("button", { name: "More" }).click();
  await page.getByRole("menuitem", { name: "Show in sidebar" }).click();
  await order("Clients", "Prices.csv", "Trip to Rosario");

  await page.reload();
  await page.waitForFunction(() => window.ark?.summary()?.location?.project);
  await agents();
  await order("Clients", "Prices.csv", "Trip to Rosario");
  await kept.nth(1).click();
  await page.getByText("Lamp").first().waitFor();

  // What did not answer is not "none", and asking again finds them.
  const silent = (route) => (route.request().postData()?.includes('"folder_documents"') ? route.abort() : route.continue());
  await page.route("**/rpc", silent);
  await openDocuments();
  await page.getByText("Not everything answered").waitFor();
  await page.waitForTimeout(700);
  await shot(page, "documents-silent");
  await page.unroute("**/rpc", silent);
  await page.getByRole("button", { name: "Look again" }).click();
  await row("Prices.csv").waitFor();

  await openDocuments();
  await row("Prices.csv").waitFor();
  await page.emulateMedia({ colorScheme: "dark" });
  await page.waitForTimeout(250);
  await shot(page, "documents-dark");
  await page.emulateMedia({ colorScheme: "light" });
  await page.locator("#close-pane").click();
  await page.setViewportSize({ width: 390, height: 780 });
  await page.waitForTimeout(300);
  await shot(page, "documents-390");
  await row("Meeting.md").click();
  await page.getByText("We agreed.").first().waitFor();
  await page.waitForFunction(() => { const box = [...document.querySelectorAll("p, .md-block")].find((e) => e.textContent.includes("We agreed."))?.getBoundingClientRect(); return box && box.left >= 0 && box.right <= innerWidth; });
  await shot(page, "documents-390-open");
};

scenarios.vault = async (page) => {
  const card = "zz-card-1a", typed = "zz-settings-2b", imported = "zz-import-3c";
  const markers = [card, typed, imported];
  // The value leaves the page only on the two calls that keep it, and never comes back.
  page.on("request", (r) => {
    const body = r.postData() || "";
    if (markers.some((m) => body.includes(m))) assert.match(JSON.parse(body).method, /^vault_(save|replace)$/);
  });
  page.on("response", async (r) => {
    if (!r.url().endsWith("/rpc")) return;
    const text = await r.text().catch(() => "");
    assert.ok(!markers.some((m) => text.includes(m)), "an answer holds a value");
  });
  const nowhere = async () => {
    const text = await page.evaluate(() => document.body.innerText + [...document.querySelectorAll("input, textarea")].map((i) => i.value).join(" "));
    assert.ok(!markers.some((m) => text.includes(m)), "a value is on the page");
  };
  await page.locator("#app.ready").waitFor();
  await page.locator("form.composer textarea").fill("check my orders");
  await page.locator("form.composer textarea").press("Enter");
  const ask = page.locator(".vault-card");
  await ask.waitFor();
  assert.match(await ask.innerText(), /asks for a login[\s\S]*example\.com[\s\S]*To check your orders/);
  const secret = ask.locator('input[aria-label="Password"]');
  const masked = () => secret.evaluate((el) => getComputedStyle(el).webkitTextSecurity === "disc");
  assert.ok(await masked());
  assert.equal(await page.locator('input[type="password"]').count(), 0, "nothing for a browser to offer to keep");
  assert.ok(!(await secret.evaluate((el) => el === document.activeElement)), "the card does not take the keys");
  assert.ok(await ask.getByRole("button", { name: "Save to Vault" }).isDisabled());
  await ask.locator('input[aria-label="User"]').fill("ana");
  await secret.fill(card);
  await ask.getByRole("button", { name: "Show" }).click();
  assert.ok(!(await masked()));
  await ask.getByRole("button", { name: "Hide" }).click();
  assert.ok(await masked());
  await shot(page, "vault-card");
  await secret.press("Enter");
  await ask.getByText("Saved example.com").waitFor();
  await ask.getByRole("button", { name: "Replace" }).waitFor();
  await page.getByText("Thanks, it is kept.").waitFor();
  await nowhere();
  await shot(page, "vault-saved");

  await page.evaluate(() => window.ark.openSettings("vault"));
  const rows = page.locator(".vault-list .plugin-row");
  await rows.first().waitFor();
  assert.match(await rows.first().innerText(), /example\.com[\s\S]*example\.com · ana/);
  assert.ok(await page.getByText("could still reach them").isVisible(), "what it does not protect from is said");
  // A bad site says why and keeps what was typed.
  await page.getByRole("button", { name: "New", exact: true }).click();
  const form = page.locator(".vault-work form");
  await form.locator('input[aria-label="Site"]').fill("http://shop.example");
  await form.locator('input[aria-label="Password"]').fill(typed);
  await form.getByRole("button", { name: "Save" }).click();
  await form.getByRole("alert").getByText(/only https/).waitFor();
  await form.locator('input[aria-label="Site"]').fill("shop.example");
  await form.getByRole("button", { name: "Save" }).click();
  await form.waitFor({ state: "detached" });
  assert.equal(await rows.count(), 2);
  // The same site and user again says what it would replace, and waits for a yes.
  await page.getByRole("button", { name: "New", exact: true }).click();
  await form.locator('input[aria-label="Site"]').fill("shop.example");
  await form.locator('input[aria-label="Password"]').fill(typed);
  await form.getByRole("button", { name: "Save" }).click();
  await form.getByText("Replaces shop.example").waitFor();
  await form.getByRole("button", { name: "Replace" }).click();
  await form.waitFor({ state: "detached" });
  assert.equal(await rows.count(), 2);
  // Open by keyboard, leave with Escape.
  await rows.first().focus();
  await page.keyboard.press("Enter");
  await form.waitFor();
  assert.equal(await rows.count(), 1, "the open item is not in the list too");
  await page.keyboard.press("Escape");
  await form.waitFor({ state: "detached" });
  assert.equal(await rows.count(), 2);
  await rows.filter({ hasText: "shop.example" }).click();
  await form.getByRole("button", { name: "Delete" }).click();
  await page.getByRole("button", { name: "Undo" }).click();
  await page.getByText("Needs its password again").waitFor();
  await page.locator('input[aria-label="CSV file"]').setInputFiles({
    name: "passwords.csv", mimeType: "text/csv",
    buffer: Buffer.from(`Title,URL,Username,Password,Notes\n"Bank, personal",https://bank.example/in,ana,${imported},keep\nOld,http://old.example,ana,x,\nOther,https://other.example,bo,y,\nMine,https://example.com,ana,${imported},\n`),
  });
  const picks = page.locator(".vault-pick");
  await picks.first().waitFor();
  assert.equal(await picks.count(), 4);
  assert.match(await picks.nth(3).innerText(), /Replaces example\.com/);
  assert.equal(await page.locator(".vault-pick input:checked").count(), 0, "none is picked to begin with");
  assert.ok(await picks.nth(1).locator("input").isDisabled());
  assert.ok(await page.getByRole("button", { name: "Import", exact: true }).last().isDisabled());
  await page.getByRole("button", { name: "All", exact: true }).click();
  assert.ok(!(await picks.nth(3).locator("input").isChecked()), "a replacement is not picked for the person");
  await page.getByRole("button", { name: "All", exact: true }).click();
  await picks.first().locator("input").check();
  await shot(page, "vault-import");
  await page.getByRole("button", { name: "Import 1" }).click();
  await rows.filter({ hasText: "Bank, personal" }).waitFor();
  assert.equal(await rows.count(), 3);
  await nowhere();
  await shot(page, "vault-settings");
  // An item says who may use it and when it was last used; one Remove takes a yes back.
  const revoked = [];
  const tried = [];
  await page.route("**/rpc", async (route) => {
    const sent = route.request().postDataJSON();
    if (sent.method === "vault_try_again") {
      tried.push(sent.params.id);
      return route.fulfill({ json: { ok: true, result: null } });
    }
    if (sent.method === "vault_revoke") {
      revoked.push(sent.params);
      return route.fulfill({ json: { ok: true, result: null } });
    }
    if (sent.method !== "vault_list") return route.continue();
    const got = await (await route.fetch()).json();
    for (const item of got.result.items) Object.assign(item, { used_ms: Date.UTC(2026, 11, 29, 12), held: tried.length ? null : "code", allowed: [{ project: "p1", who: "agent:shop", name: "shop", in: "Store" }] });
    return route.fulfill({ json: got });
  });
  await page.evaluate(() => window.ark.openSettings("vault"));
  await rows.filter({ hasText: "Bank, personal" }).click();
  await form.getByText("shop · Store").waitFor();
  assert.match(await form.locator(".vault-used").innerText(), /2026/);
  await page.waitForTimeout(300);
  await shot(page, "vault-allowed");
  // What stopped it is one button, gone once pressed.
  const again = form.getByRole("button", { name: "Asked for a code. Try again" });
  await again.click();
  await again.waitFor({ state: "detached" });
  assert.equal(tried.length, 1);
  await form.getByRole("button", { name: "Remove shop" }).click();
  await form.getByText("Every agent asks first").waitFor();
  assert.deepEqual(revoked.map((r) => [r.project, r.who]), [["p1", "agent:shop"]]);
  await form.getByRole("button", { name: "Cancel" }).click();
  await page.unroute("**/rpc");
  await page.emulateMedia({ colorScheme: "dark" });
  await page.setViewportSize({ width: 390, height: 780 });
  await rows.first().click();
  await form.waitFor();
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= 390), "no sideways scroll at 390 px");
  await page.waitForTimeout(300);
  await shot(page, "vault-390-dark");

  // A phone: the list only.
  const phone = await (await page.context().browser().newContext({ viewport: { width: 390, height: 780 }, hasTouch: true, isMobile: true })).newPage();
  await phone.goto(url);
  await phone.locator("#app.ready").waitFor();
  await phone.evaluate(() => window.ark.openSettings("vault"));
  await phone.locator(".vault-list .plugin-row").first().waitFor();
  assert.equal(await phone.getByRole("button", { name: /^(New|Import)$/ }).count(), 0);
  assert.equal(await phone.locator(".vault-list button, .vault-list input").count(), 0);
  await shot(phone, "vault-phone");
  await phone.close();

  // A read that fails says so and offers another try; a Vault with nothing says that.
  await page.route("**/rpc", (route) => (route.request().postDataJSON().method === "vault_list"
    ? route.fulfill({ contentType: "application/json", body: JSON.stringify({ ok: false, error: "the keychain is locked" }) })
    : route.continue()));
  await page.evaluate(() => window.ark.openSettings("general"));
  await page.evaluate(() => window.ark.openSettings("vault"));
  await page.getByText("Could not read the Vault").waitFor();
  await page.unroute("**/rpc");
  await page.getByRole("button", { name: "Try again" }).click();
  await rows.first().waitFor();
  for (let left = await rows.count(); left > 0; left--) {
    await rows.first().click();
    await form.getByRole("button", { name: "Delete" }).click();
    await form.waitFor({ state: "detached" });
    await page.waitForFunction((n) => document.querySelectorAll(".vault-list .plugin-row").length === n, left - 1);
  }
  await page.getByText("No logins or tokens yet").waitFor();
};

/// A plugin's month and the files of a row, on a real host: the menu of an item listed under
/// "N more", a move to another month and its Undo, a file that is no picture, a save that was not
/// answered, and the same on a touch screen.
scenarios["plugin-month"] = async (page) => {
  await page.waitForFunction(() => window.ark.summary()?.location?.project);
  const project = await page.evaluate(() => window.ark.summary().location.project);
  const op = (op, input = {}) => page.evaluate(([project, op, input]) => window.ark.call("folder_sections", { project, op, input }), [project, op, input]);
  const month = new Date().toISOString().slice(0, 8);
  await op("offer", { proposal: "new", shape: { id: "new", title: "Posts", fields: [{ id: "a", label: "Name", kind: "text" }, { id: "d", label: "Day", kind: "date" }, { id: "p", label: "Photos", kind: "file" }] },
    rows: ["Autumn menu", "New cabins", "Staff picks", "Terrace", "Winter card"].map((t) => ({ a: { text: t }, d: { date: `${month}08` } })) });
  await op("save", { offer: (await op("list")).offers[0].offer.id });
  await page.locator(".side-row", { hasText: "Posts" }).click();
  await page.locator(".sect-row", { hasText: "Autumn menu" }).click();
  const picture = Buffer.from((await page.evaluate(() => { const c = document.createElement("canvas"); c.width = 320; c.height = 240; const g = c.getContext("2d"); g.fillStyle = "#6a8"; g.fillRect(0, 0, 320, 240); return c.toDataURL("image/png").split(",")[1]; })), "base64");
  await page.locator('.sect-files input[type="file"]').setInputFiles([{ name: "soup.png", mimeType: "image/png", buffer: picture }, { name: "notes.png", mimeType: "image/png", buffer: Buffer.from("not a picture") }]);
  await page.locator(".sect-square .sect-mark-file").waitFor();
  await page.locator(".sect-square img").first().waitFor();
  await page.waitForTimeout(400);
  await shot(page, "files-no-picture");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.locator(".sect-form").waitFor({ state: "detached" });

  const head = `let n = 0; const waits = new Map(); const ask = (op, input) => new Promise((done) => { waits.set(++n, done); ark.send({ ask: n, op, input }); });`;
  const hear = (body) => `ark.on(async (m) => { if (m.answer) { waits.get(m.answer)?.(m); return waits.delete(m.answer); } ${body} });`;
  const code = `${head} let rows = [], shown = null, open = null;
    const draw = () => ark.send({ screen: { body: open ? [{ is: "files", key: "ph", label: "Photos", row: open, field: "photos", edit: true }, { is: "button", key: "back", text: "Month" }] : [{ is: "calendar", key: "cal", label: "Posts", press: true, move: true, items: rows.map((r) => ({ id: r.id, date: r.values.day, title: r.values.name.text, tone: "waiting" })) }] } });
    const read = async () => { if (!shown) return draw(); rows = (await ask("rows", { role: "posts", part: { field: "day", part: { dates: shown } } })).value.rows; draw(); };
    ${hear(`if (m.start || m.changed) return read(); const { on, key, row, value, from, to } = m.event;
      if (on === "range") { shown = { from, to }; return read(); }
      if (on === "press") { open = key === "back" ? null : row; return draw(); }
      if (on === "move") { await ask("write", { key: String(Date.now()), ops: [{ op: "set", row, rev: rows.find((r) => r.id === row).rev, values: { day: { is: value } } }] }); return read(); }`)}`;
  const tables = [{ role: "posts", title: "Posts", access: "write", fields: [{ name: "name", label: "Name", kind: "text" }, { name: "day", label: "Day", kind: "date" }, { name: "photos", label: "Photos", kind: "file" }] }];
  await page.evaluate(([plugin, project]) => window.ark.addPlugin(plugin, project), [{ id: "month", name: "Month", version: "1", source: "here", code, tables }, project]);
  const sheet = page.locator(".pl-sheet");
  await sheet.getByRole("button", { name: "Add Month" }).click();
  await sheet.waitFor({ state: "detached" });
  const view = page.locator(".pl-page:visible");
  await view.locator(".cal-event").first().waitFor();
  const days = () => page.evaluate(async (project) => { const got = await window.ark.call("folder_sections", { project, op: "list", input: {} }); const rows = await window.ark.call("folder_sections", { project, op: "rows", input: { section: got.sections[0].section.id } }); return Object.fromEntries(rows.rows.map((r) => [r.values[got.sections[0].section.fields[0].id].text, r.values[got.sections[0].section.fields[1].id].date])); }, project);

  // The list under "N more" is a popover, and the menu of one of its items closes it.
  await view.locator(".cal-more").click();
  const listed = page.locator(".cal-day-list .cal-event").last();
  const name = await listed.innerText();
  await listed.click({ button: "right" });
  await page.waitForTimeout(400);
  await shot(page, "cal-day-menu");
  // Escape closes the menu alone, and the item has the keys again.
  await page.keyboard.press("Escape");
  await page.getByRole("menu", { name: "Actions" }).waitFor({ state: "detached" });
  assert.equal(await page.evaluate(() => document.activeElement.closest(".cal-day-list") && document.activeElement.innerText), name);
  await page.keyboard.press("Shift+F10");
  await page.getByRole("menuitem", { name: "Move to a day" }).click();
  const two = await page.evaluate(() => { const d = new Date(); d.setDate(15); d.setMonth(d.getMonth() + 2); return { day: `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-15`, name: d.toLocaleDateString(undefined, { month: "long", year: "numeric" }) }; });
  await page.locator("dialog.cal-to input").fill(two.day);
  await page.keyboard.press("Enter");
  // The month it went to is shown, with its Undo.
  await view.locator(".cal-nav h2", { hasText: two.name }).waitFor();
  await page.locator("#toast", { hasText: "Moved to" }).waitFor();
  assert.equal((await days())[name], two.day);
  await page.waitForTimeout(400);
  await shot(page, "cal-other-month");
  await page.locator("#toast button", { hasText: "Undo" }).click();
  await view.locator(".cal-event", { hasText: name }).or(view.locator(".cal-more")).first().waitFor();
  await page.waitForTimeout(500);
  assert.equal((await days())[name], `${month}08`);

  // A save the computer did not answer: the order stays, and is sent again.
  await view.locator(".cal-event", { hasText: "Autumn menu" }).or(view.locator(".cal-more")).first().click();
  const popped = page.locator(".cal-day-list .cal-event", { hasText: "Autumn menu" });
  if (await popped.count()) await popped.click();
  await view.locator(".sect-square img").first().waitFor();
  let cut = 1;
  await page.route("**/rpc", (route) => (cut && route.request().postData()?.includes("put_files") ? (cut--, route.abort()) : route.fallback()));
  await view.locator('[data-path$="soup.png"]').focus();
  await page.keyboard.press("Alt+ArrowRight");
  await view.getByText("Not saved yet. Trying again.").waitFor();
  await shot(page, "files-not-saved");
  await view.getByText("Not saved yet. Trying again.").waitFor({ state: "hidden", timeout: 10000 });
  await page.unroute("**/rpc");

  if (!process.env.ARK_UI_SHOTS) return;
  const phone = await browser.newPage({ viewport: { width: 390, height: 780 }, hasTouch: true, isMobile: true, deviceScaleFactor: 1 });
  await phone.goto(url);
  await phone.waitForFunction(() => window.ark?.summary()?.location?.project);
  assert.ok(await phone.evaluate(() => matchMedia("(pointer: coarse)").matches), "touch");
  const go = async (row) => {
    await phone.getByRole("button", { name: /sidebar/i }).first().click();
    await phone.locator(".side-row", { hasText: row }).first().click();
    await phone.waitForTimeout(700);
  };
  await go("Month");
  await shot(phone, "cal-month-touch");
  await go("Posts");
  await phone.locator(".sect-row", { hasText: "Autumn menu" }).click();
  await phone.waitForTimeout(700);
  await shot(phone, "files-form-touch");
  await phone.close();
};

const run = scenarios[scenario];
if (!run) {
  console.error(`unknown scenario ${scenario}`);
  process.exit(2);
}
const browser = await engine.launch();
const errors = [];
try {
  const page = await browser.newPage({ viewport: { width: 1100, height: 800 } });
  // A call the page being left still has in flight is cut by the browser, and WebKit says so as
  // an error of the page. Only that error, only while the walk itself leaves (from its goto or
  // reload until the new page has loaded), is not the page's fault. Playwright splits WebKit's
  // text at its first colon (the one in "http:"), so the first line of the stack is read whole.
  let leaving = 0;
  const CUT = /^(?:\w+: )?Fetch API cannot load \S+\/rpc due to access control checks\.$/;
  const cutByLeaving = (e) => leaving > 0 && CUT.test(String(e.stack || e).split("\n")[0]);
  page.on("pageerror", (e) => {
    // Chromium says what a plugin's own code threw as an error of the page; this scenario breaks one.
    if (cutByLeaving(e) || (scenario === "plugin-lists" && e.message === "broken")) return;
    errors.push(e.stack || String(e));
  });
  for (const name of ["goto", "reload"]) {
    const go = page[name].bind(page);
    page[name] = async (...args) => {
      leaving++;
      try { return await go(...args); } finally { leaving--; }
    };
  }
  let rpcInFlight = 0;
  const isRpc = (r) => r.url().endsWith("/rpc");
  page.on("request", (r) => { if (isRpc(r)) rpcInFlight++; });
  page.on("requestfinished", (r) => { if (isRpc(r)) rpcInFlight--; });
  page.on("requestfailed", (r) => { if (isRpc(r)) rpcInFlight--; });
  // Leaving a page while a call is in flight makes that call fail in the page being left.
  globalThis.rpcIdle = async () => {
    for (let quiet = 0; quiet < 3;) {
      await page.waitForTimeout(30);
      quiet = rpcInFlight === 0 ? quiet + 1 : 0;
    }
  };
  const reload = page.reload.bind(page);
  page.reload = async (options) => { await globalThis.rpcIdle(); return reload(options); };
  if (scenario === 'file-viewer-consumer') page.on('console', message => { if (message.type() === 'error') console.error('consumer console:', message.text()); });
  await page.addInitScript(inTheStates);
  if (inits[scenario]) await page.addInitScript(inits[scenario]);
  if (scenario === "dictation") {
    let firstStatus = true;
    let nextUpload = 0;
    dictationFixture = { active: new Map(), seen: [], failChunk: true, failBegin: false };
    dictationFixture.statusGate = new Promise((release) => { dictationFixture.releaseStatus = release; });
    await page.route("**/rpc", async (route) => {
      const body = JSON.parse(route.request().postData() || "{}");
      const fixture = dictationFixture;
      const params = body.params || {};
      const answer = (result) => route.fulfill({ contentType: "application/json", body: JSON.stringify({ ok: true, result }) });
      const error = (message) => route.fulfill({ contentType: "application/json", body: JSON.stringify({ ok: false, error: message }) });
      if (body.method === "places") return answer({ here: "This computer", places: [{ name: "vps", state: "ok" }] });
      if (!body.method?.startsWith("dictation_")) return route.continue();
      fixture.seen.push({ method: body.method, ...params });
      if (body.method === "dictation_status" && firstStatus) {
        firstStatus = false;
        await fixture.statusGate;
      }
      if (body.method === "dictation_status") return answer({ status: fixture.downloading ? "downloading" : "ready", runtime: "local" });
      if (body.method === "dictation_begin") {
        if (fixture.failBegin) { fixture.failBegin = false; return error("network failed"); }
        await fixture.beginWait;
                const id = `test-upload-${++nextUpload}`;
        fixture.active.set(id, true);
        return answer({ id, runtime: "local", chunk_bytes: 262144, max_bytes: 16777216 });
      }
      const owner = fixture.active.get(params.id);
      if (body.method === "dictation_cancel") {
        fixture.active.delete(params.id);
        return answer({ cancelled: true });
      }
      if (owner === undefined) return error("upload missing");
      if (body.method === "dictation_chunk") {
        if (fixture.failChunk) { fixture.failChunk = false; return error("network failed"); }
        return answer({ next: Number(params.index || 0) + 1 });
      }
      if (body.method === "dictation_preview") return answer({ text: fixture.previewText || "" });
      fixture.active.delete(params.id);
      await fixture.finishWait;
      return answer({ text: "Texto dictado." });
    });
  }
  if (scenario === "ready") {
    await page.route("**/*", async (route) => {
      const body = route.request().postData() || "";
      if (body.includes('"method":"hello"')) await new Promise((resolve) => setTimeout(resolve, 250));
      await route.continue();
    });
  }
  await page.goto(url);
  if (scenario !== "startup-extension-failure") await page.locator("#input").waitFor();
  // `ready` and `startup-extension-failure` look at the page while it starts; the rest use it started.
  if (!["ready", "startup-extension-failure"].includes(scenario)) await page.locator("#app.ready").waitFor();
  await run(page);
  if (scenario !== "startup-extension-failure") assert.deepEqual(errors, [], "the page threw");
  console.log(`${scenario}: ok`);
} catch (e) {
  console.error(`${scenario}: ${e.stack || e}`);
  if (scenario === 'file-viewer-consumer') {
    const page = browser.contexts()[0]?.pages()[0];
    if (page) console.error('File view state:', await page.locator('.fv').innerText().catch(() => 'unavailable'));
    if (page) console.error('Frame states:', await Promise.all(page.frames().map(async frame => [frame.url(), await frame.locator('body').innerText().catch(() => '')])));
  }
  if (scenario === 'processes') {
    const page = browser.contexts()[0]?.pages()[0];
    if (page) {
      console.error('Process UI:', await page.evaluate(() => ({ address: document.querySelector('input[aria-label="Address"]')?.value, rows: document.querySelector('.proc-list')?.innerText, error: document.querySelector('.wb-refused')?.innerText })));
      console.error('Process frame:', await page.evaluate(async () => { const api = window.ark; const frame = await api.resource(api.resourceRef('browser', 'main', api.summary().location), 'browser_snapshot'); const { image, ...metadata } = frame; return { ...metadata, imageBytes: image?.length }; }));
    }
  }
  // What the page threw before it failed, if anything.
  for (const err of errors) console.error(`page error: ${err}`);
  process.exitCode = 1;
} finally {
  await browser.close();
}
