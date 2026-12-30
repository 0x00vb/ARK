// Every Settings section ARK draws, on narrow screens: no text under a control, nothing cut,
// nothing scrolling sideways, no title squeezed to a sliver.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { resolve, sep } from "node:path";
import { test } from "node:test";
import { webkit } from "playwright-core";

const root = resolve(import.meta.dirname, "../../web");

async function fixture({ width, touch }, run) {
  const html = (await readFile(resolve(root, "index.html"), "utf8")).replace(/<script\b[\s\S]*?<\/script>/g, "");
  const server = createServer(async (req, res) => {
    const path = new URL(req.url, "http://fixture").pathname;
    if (path === "/") { res.setHeader("content-type", "text/html; charset=utf-8"); return res.end(html); }
    if (path === "/session") return res.end(JSON.stringify({ pairing: true }));
    const file = resolve(root, path.slice(1));
    if (!file.startsWith(root + sep)) { res.writeHead(404); return res.end(); }
    const type = { css: "text/css", js: "text/javascript", svg: "image/svg+xml" }[path.split(".").pop()];
    if (type) res.setHeader("content-type", type);
    try { res.end(await readFile(file)); } catch { res.writeHead(404); res.end(); }
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const browser = await webkit.launch();
  try {
    const page = await browser.newPage({ viewport: { width, height: 800 }, hasTouch: touch, isMobile: touch });
    await page.goto(`http://127.0.0.1:${server.address().port}`);
    await page.evaluate(async () => {
      const { registry } = await import("/js/ext.js");
      const settings = await import("/js/settings.js");
      const { registerComputers } = await import("/js/computers.js");
      const { registerVault } = await import("/js/vault.js");
      const { registerDevices } = await import("/js/devices.js");
      const day = Date.UTC(2027, 0, 30);
      const answers = {
        computers: { can_add: true, can_invite: true, join_command: "curl -fsSL https://get.example.com/join | sh -s -- {url} {code}", home: "studio-in-the-office", here: 12,
          stays: [{ agent: "clicker", title: "Clicker of the accounting screens", why: "Uses this computer's screen" }],
          computers: [{ name: "studio-in-the-office", target: "valentina@studio-in-the-office.local", state: "too_old", linger: false }] },
        places: { places: [{ name: "studio-in-the-office" }] },
        computer_hosts: [{ name: "build-server-in-the-basement", user: "valentina", hostname: "build.example.com" }],
        computer_tailnet: { state: "on", computers: [{ name: "laptop-of-the-workshop", system: "macOS", address: "laptop.example.ts.net" }] },
        computer_invite: { code: "ABCD-EFGH", ends_ms: Date.now() + 600000 },
        vault_list: { items: [{ id: "a", kind: "login", name: "Accounting of the company", site: "accounting.example-company.com", user: "valentina.rossi@example-company.com", note: "",
          allowed: [{ who: "w", project: "p", name: "Bookkeeper of the month end", in: "Company accounts" }], used_ms: day, needs_value: true }] },
        devices_signed_in: [{ name: "d", device: "Valentina's iPhone in the workshop", notified: true, expires_ms: day }],
        push_devices: [{ id: "p", name: "Firefox on the office desktop", added_ms: day }],
      };
      const ark = {
        on: () => () => {}, toast() {}, call: async (method) => {
          if (method === "computer_add") throw new Error("ssh could not check build-server-in-the-basement.example.com: Host key verification failed");
          return structuredClone(answers[method] ?? {});
        },
        pairCode: async () => ({ code: "482 913", expires_ms: day }),
        updates: { auto: async () => true, setAuto: async () => {} },
        setting: (s) => registry.settings.set(s.id, s),
      };
      window.ark = ark;
      settings.registerAppearance(ark);
      await settings.registerUpdates(ark);
      await registerComputers(ark);
      registerVault(ark);
      await registerDevices(ark);
      const view = document.createElement("div");
      view.className = "view";
      view.dataset.view = settings.SETTINGS;
      const stage = document.querySelector("#stage");
      stage.hidden = false;
      stage.closest(".app").dataset.view = settings.SETTINGS;
      stage.append(view);
      window.settings = settings.settingsView.render(view, {});
    });
    await run(page);
  } finally { await browser.close(); server.closeAllConnections(); await new Promise((done) => server.close(done)); }
}

/// What does not fit in the page shown, as lines of words.
const problems = (page) => page.evaluate(() => {
  const body = document.querySelector(".settings-body");
  const edge = Math.min(innerWidth, body.getBoundingClientRect().right);
  const seen = (el) => el.checkVisibility({ visibilityProperty: true, opacityProperty: false });
  const name = (el) => `${el.tagName.toLowerCase()}${[...el.classList].map((c) => `.${c}`).join("")} "${(el.getAttribute("aria-label") || el.textContent).trim().slice(0, 40)}"`;
  const out = new Set();
  const controls = [...body.querySelectorAll("button, input:not([type=radio], [type=checkbox]), label.switch, select")].filter(seen);
  const walker = document.createTreeWalker(body, NodeFilter.SHOW_TEXT);
  const texts = [];
  while (walker.nextNode()) {
    const node = walker.currentNode, el = node.parentElement;
    if (!node.textContent.trim() || !seen(el) || el.closest("option")) continue;
    const range = document.createRange();
    range.selectNodeContents(node);
    texts.push({ el, rects: [...range.getClientRects()] });
  }
  const hit = (a, b) => Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1;
  for (const c of controls) {
    const box = c.getBoundingClientRect();
    if (box.right > edge + 1 || box.left < -1) out.add(`past the edge: ${name(c)}`);
    if (c.tagName === "BUTTON" && c.scrollWidth > c.clientWidth + 1) out.add(`cut: ${name(c)}`);
    for (const t of texts) if (!c.contains(t.el) && t.rects.some((r) => hit(r, box))) out.add(`text under a control: ${name(t.el)} / ${name(c)}`);
    for (const d of controls) if (d !== c && !c.contains(d) && !d.contains(c) && hit(box, d.getBoundingClientRect())) out.add(`controls overlap: ${name(c)} / ${name(d)}`);
  }
  for (const { el, rects } of texts) {
    if (rects.some((r) => r.right > edge + 1)) out.add(`text past the edge: ${name(el)}`);
    if (el.scrollWidth > el.clientWidth + 1 && getComputedStyle(el).overflowX !== "visible") out.add(`cut: ${name(el)}`);
  }
  for (const main of body.querySelectorAll(".setting-row > .plugin-main")) {
    if (seen(main) && main.getBoundingClientRect().width < 140) out.add(`title squeezed to ${Math.round(main.getBoundingClientRect().width)}px: ${name(main)}`);
  }
  for (const el of [document.documentElement, body, body.closest(".view")]) {
    if (el.scrollWidth > el.clientWidth + 1) out.add(`scrolls sideways: ${name(el).slice(0, 30)} (${el.scrollWidth} > ${el.clientWidth})`);
  }
  return [...out];
});

/// The sections and the states a press opens in them.
const STATES = [
  ["general", "appearance"],
  ["computers", "computers"],
  ["computers", "computers-stays", (p) => p.getByRole("button", { name: "1 stays here" }).click()],
  ["computers", "computers-remove", (p) => p.getByRole("button", { name: "Remove studio-in-the-office" }).click()],
  ["computers", "computers-command", (p) => p.getByRole("button", { name: "Add with a command" }).click()],
  ["computers", "computers-failed", (p) => p.locator("button.computer-host", { hasText: "basement" }).click()],
  ["vault", "vault"],
  ["vault", "vault-new", (p) => p.getByRole("button", { name: "New", exact: true }).click()],
  ["vault", "vault-item", (p) => p.locator(".vault-row").click()],
  ["devices", "devices", (p) => p.getByRole("button", { name: "Add a device" }).click()],
];

async function visit(page, [section, state, press]) {
  await page.evaluate(() => window.settings.update({ section: "general" }));
  if (section !== "general") await page.evaluate((section) => window.settings.update({ section }), section);
  await page.locator(`.settings-section[data-id="${section === "general" ? "updates" : section}"] > *`).first().waitFor({ state: "attached" });
  await page.waitForTimeout(150);
  // On touch the Vault's rows are not buttons: there is nothing to open.
  if (press && !(/^vault-/.test(state) && !(await page.locator("button.vault-row").count()))) await press(page);
  await page.waitForTimeout(100);
}

test("every Settings section fits a narrow screen", async () => {
  const found = [];
  for (const [width, touch] of [[390, true], [390, false], [320, true], [320, false]]) {
    await fixture({ width, touch }, async (page) => {
      for (const state of STATES) {
        await visit(page, state);
        for (const line of await problems(page)) found.push(`${width}${touch ? " touch" : ""} ${state[1]}: ${line}`);
      }
    });
  }
  assert.deepEqual(found, []);
});

test("the cards of a Settings page keep one gap between them", async () => {
  for (const [width, touch] of [[390, true], [1180, false]]) {
    await fixture({ width, touch }, async (page) => {
      for (const section of ["computers", "devices"]) {
        await visit(page, [section, section]);
        const gaps = await page.locator(`.settings-section[data-id="${section}"]`).evaluate((el) => {
          const cards = [...el.querySelectorAll(".plugin-list")].map((c) => c.getBoundingClientRect()).filter((r) => r.height);
          return cards.slice(1).map((r, i) => Math.round(r.top - cards[i].bottom));
        });
        assert.ok(gaps.length, `${width} ${section}: two cards`);
        assert.deepEqual(gaps, gaps.map(() => 12), `${width} ${section}`);
      }
    });
  }
});
