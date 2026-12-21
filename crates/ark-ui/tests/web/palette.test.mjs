import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { extname, resolve } from 'node:path';
import test from 'node:test';

const WEB = resolve(import.meta.dirname, '../../web');
const LIGHT = ['light', 'grok-light', 'github', 'xcode', 'solarized-light', 'catppuccin-latte', 'gruvbox-light'];
const DARK = ['dark', 'grok-dark', 'monokai', 'dracula', 'solarized-dark', 'nord', 'tokyo-night', 'catppuccin-mocha', 'gruvbox-dark', 'one-dark'];
const NAMES = {
  light: 'Light', dark: 'Dark', 'grok-light': 'Grok Light', 'grok-dark': 'Grok Dark', monokai: 'Monokai', dracula: 'Dracula',
  github: 'GitHub', xcode: 'Xcode', 'solarized-light': 'Solarized Light', 'solarized-dark': 'Solarized Dark', nord: 'Nord',
  'tokyo-night': 'Tokyo Night', 'catppuccin-latte': 'Catppuccin Latte', 'catppuccin-mocha': 'Catppuccin Mocha',
  'gruvbox-light': 'Gruvbox Light', 'gruvbox-dark': 'Gruvbox Dark', 'one-dark': 'One Dark',
};
const block = (css, theme) => css.match(new RegExp(`:root\\[data-theme="${theme}"\\]\\s*\\{([^}]*)\\}`))?.[1];

function hsl(r, g, b) {
  [r, g, b] = [r, g, b].map(v => v / 255);
  const max = Math.max(r, g, b), min = Math.min(r, g, b), l = (max + min) / 2, d = max - min;
  if (d === 0) return { h: 0, s: 0 };
  const s = d / (1 - Math.abs(2 * l - 1));
  const h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return { h: (h * 60 + 360) % 360, s };
}

test('no palette uses a cyan colour', async () => {
  const css = (await readFile(resolve(import.meta.dirname, '../../web/app.css'), 'utf8')).replace(/\/\*[\s\S]*?\*\//g, '');
  // Solarized's published base colours are teal: only its base surfaces, its neutral greys and their preview swatches are exempt.
  // Accents, status colours and syntax tokens stay checked.
  const SURFACES = ['--bg', '--sidebar', '--pane', '--card', '--sunken', '--code-bg', '--term-bg', '--bubble', '--seg-on', '--grid-head',
    '--text', '--text-2', '--text-3', '--term-fg', '--tok-com', '--seg-6', '--seg-8', '--hover', '--active', '--hair', '--grid-line'];
  const exempt = (selector, name) => /solarized-(?:dark|light)/.test(selector) && SURFACES.includes(name);
  const previewExempt = (selector, name) => /data-palette="solarized-/.test(selector) && ['--preview-bg', '--preview-rail'].includes(name);
  const cyan = [];
  for (const [, selector, body] of css.matchAll(/([^{}]*)\{([^{}]*)\}/g)) {
    for (const [, name, value] of body.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) {
      if (exempt(selector, name) || previewExempt(selector, name)) continue;
      const colours = [...value.matchAll(/#([0-9a-f]{6})\b/gi)].map(([, x]) => [0, 2, 4].map(i => parseInt(x.slice(i, i + 2), 16)));
      colours.push(...[...value.matchAll(/rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)/g)].map(m => m.slice(1, 4).map(Number)));
      for (const rgb of colours) {
        const { h, s } = hsl(...rgb);
        if (h >= 160 && h <= 205 && s > 0.12) cyan.push(`${selector.trim().slice(-60)} ${name}: ${value.trim()}`);
      }
    }
  }
  assert.deepEqual(cyan, []);
});

test('selected text is visible on every palette and stays readable', async () => {
  const { webkit } = await import('playwright-core');
  const css = await readFile(resolve(import.meta.dirname, '../../web/app.css'), 'utf8');
  const lum = ([r, g, b]) => { const f = v => (v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b); };
  const contrast = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
  const browser = await webkit.launch();
  try {
    const page = await browser.newPage();
    const seen = {};
    for (const [theme, floor] of [...LIGHT.map(t => [t, 1.5]), ...DARK.map(t => [t, 2])]) {
      await page.setContent(`<html data-theme="${theme}"><style>${css}</style><body><p>Selected words</p></body></html>`);
      const { bg, selection, text } = await page.evaluate(() => {
        const ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
        const paint = (...colours) => { ctx.clearRect(0, 0, 1, 1); for (const c of colours) { ctx.fillStyle = c; ctx.fillRect(0, 0, 1, 1); } return [...ctx.getImageData(0, 0, 1, 1).data].slice(0, 3); };
        const bg = getComputedStyle(document.body).backgroundColor;
        const sel = getComputedStyle(document.querySelector('p'), '::selection').backgroundColor;
        return { bg: paint(bg), selection: paint(bg, sel), text: paint(getComputedStyle(document.body).color) };
      });
      seen[theme] = { selection: +contrast(selection, bg).toFixed(2), text: +contrast(text, selection).toFixed(1) };
      assert.ok(seen[theme].selection >= floor, `${theme}: ${JSON.stringify(seen[theme])}`);
      assert.ok(seen[theme].text >= 4.5, `${theme}: ${JSON.stringify(seen[theme])}`);
    }
  } finally { await browser.close(); }
});

const lumOf = ([r, g, b]) => { const f = v => (v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b); };
const ratio = (a, b) => { const [x, y] = [lumOf(a), lumOf(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };

test('every palette sets the variables the classic palettes set', async () => {
  const css = await readFile(resolve(WEB, 'app.css'), 'utf8');
  const names = (theme) => [...block(css, theme).matchAll(/(--[\w-]+)\s*:/g)].map(m => m[1]);
  const expected = names('monokai').filter(n => n !== '--selection');
  for (const theme of [...LIGHT, ...DARK].filter(t => !['light', 'dark'].includes(t))) {
    assert.ok(block(css, theme), `${theme} has a block`);
    const set = names(theme);
    assert.deepEqual(expected.filter(n => !set.includes(n)), [], `${theme} leaves variables unset`);
    const scheme = block(css, theme).match(/color-scheme:\s*(\w+)/)?.[1];
    assert.equal(scheme, DARK.includes(theme) ? 'dark' : 'light', `${theme} color-scheme`);
  }
});

test('text, secondary text, status colours and button labels read on every palette', async () => {
  const { webkit } = await import('playwright-core');
  const css = await readFile(resolve(WEB, 'app.css'), 'utf8');
  const browser = await webkit.launch();
  try {
    const page = await browser.newPage();
    const seen = {}, failures = [];
    for (const theme of [...LIGHT, ...DARK]) {
      if (!['light', 'dark'].includes(theme)) assert.ok(block(css, theme), `${theme} has a block`);
      await page.setContent(`<html data-theme="${theme}"><style>${css}</style><body></body></html>`);
      const [bg, text, text2, accent, fg, sidebar, err, warn] = await page.evaluate(() => {
        const ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
        const read = (name) => {
          const probe = document.body.appendChild(document.createElement('i'));
          probe.style.color = `var(${name})`;
          const c = getComputedStyle(probe).color;
          probe.remove();
          ctx.clearRect(0, 0, 1, 1); ctx.fillStyle = c; ctx.fillRect(0, 0, 1, 1);
          return [...ctx.getImageData(0, 0, 1, 1).data].slice(0, 3);
        };
        return ['--bg', '--text', '--text-2', '--accent', '--accent-fg', '--sidebar', '--err', '--warn'].map(read);
      });
      seen[theme] = { text: +ratio(text, bg).toFixed(2), text2: +ratio(text2, bg).toFixed(2), button: +ratio(fg, accent).toFixed(2), text2Sidebar: +ratio(text2, sidebar).toFixed(2), err: +ratio(err, bg).toFixed(2), warn: +ratio(warn, bg).toFixed(2) };
      const r = seen[theme];
      for (const [label, value, floor] of [['--text on --bg', r.text, 4.5], ['--text-2 on --bg', r.text2, 3], ['--text-2 on --sidebar', r.text2Sidebar, 3],
        ['--err on --bg', r.err, 3], ['--warn on --bg', r.warn, 3], ['--accent-fg on --accent', r.button, 4.5]]) {
        // The classic Dark and Light accents are user-set (--app-accent-*), so their label colour is not held to the button floor.
        if (label === '--accent-fg on --accent' && ['light', 'dark'].includes(theme)) continue;
        if (value < floor) failures.push(`${theme} ${label}: ${value} < ${floor}`);
      }
    }
    assert.deepEqual(failures, []);
    console.log(JSON.stringify(seen));
  } finally { await browser.close(); }
});

test('every dark palette sets the dark shadows', async () => {
  const css = await readFile(resolve(WEB, 'app.css'), 'utf8');
  const rule = css.match(/:root:is\(([^)]*)\)\s*\{[^}]*--shadow-float:[^}]*\}/)?.[1] ?? '';
  const listed = [...rule.matchAll(/data-theme="([\w-]+)"/g)].map(m => m[1]);
  const own = DARK.filter(t => t === 'dark' || /--shadow-float/.test(block(css, t) ?? ''));
  assert.deepEqual(DARK.filter(t => !listed.includes(t) && !own.includes(t)), []);
});

async function serve() {
  const types = { '.js': 'text/javascript', '.css': 'text/css', '.html': 'text/html' };
  const server = createServer(async (req, res) => {
    const path = req.url.split('?')[0];
    if (path === '/') {
      res.setHeader('content-type', 'text/html');
      res.end(`<!doctype html><html data-theme-default=""><head><link rel="stylesheet" href="/app.css">${req.url.includes('notheme') ? '' : '<script src="/js/theme.js"></script>'}</head><body><div id="host" style="${new URL(req.url, 'http://x').searchParams.has('width') ? `width:${new URL(req.url, 'http://x').searchParams.get('width')}px` : ''}"></div>
<script type="module">
import { registerAppearance } from "/js/settings.js";
let section; registerAppearance({ setting: (s) => { section = s; } });
section.render(document.getElementById("host"));
</script></body></html>`);
      return;
    }
    try {
      const body = await readFile(resolve(WEB, '.' + path));
      res.setHeader('content-type', types[extname(path)] || 'application/octet-stream');
      res.end(body);
    } catch { res.statusCode = 404; res.end(); }
  });
  await new Promise(ok => server.listen(0, '127.0.0.1', ok));
  return { server, url: `http://127.0.0.1:${server.address().port}/` };
}

test('Settings lists every palette, applies it, keeps it and sorts it into light or dark', async () => {
  const { webkit } = await import('playwright-core');
  const { server, url } = await serve();
  const browser = await webkit.launch();
  try {
    const page = await browser.newPage({ colorScheme: 'light' });
    await page.goto(url);
    const theme = () => page.evaluate(() => document.documentElement.dataset.theme);
    const open = () => page.evaluate(() => { document.querySelector('.settings-options').open = true; });
    await open();
    const labels = () => page.locator('.appearance-palette-grid .appearance-choice-name').evaluateAll(els => els.map(e => e.textContent));
    assert.deepEqual(await labels(), LIGHT.map(id => NAMES[id]));
    assert.deepEqual(await page.evaluate(() => arkTheme.palettes()), LIGHT);
    assert.equal(await page.locator('.appearance-palette-grid .appearance-preview').count(), LIGHT.length);

    for (const id of LIGHT.slice(1)) {
      await page.locator('.appearance-palette-grid .appearance-choice', { hasText: new RegExp(`^${NAMES[id]}$`) }).click();
      assert.equal(await theme(), id);
      assert.equal(await page.evaluate(() => document.documentElement.dataset.colorScheme), 'light');
      assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).colorScheme), 'light');
      await page.reload();
      await open();
      assert.equal(await theme(), id, `${id} persists`);
    }

    await page.evaluate(() => arkTheme.setMode('dark'));
    assert.deepEqual(await labels(), DARK.map(id => NAMES[id]));
    assert.deepEqual(await page.evaluate(() => arkTheme.palettes()), DARK);
    for (const id of DARK.slice(1)) {
      await page.locator('.appearance-palette-grid .appearance-choice', { hasText: new RegExp(`^${NAMES[id]}$`) }).click();
      assert.equal(await theme(), id);
      assert.equal(await page.evaluate(() => document.documentElement.dataset.colorScheme), 'dark');
      assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).colorScheme), 'dark');
      await page.reload();
      await open();
      assert.equal(await theme(), id, `${id} persists`);
    }

    // A dark palette is never offered as a light one: system mode recalls one per scheme.
    await page.evaluate(() => arkTheme.setPalette('nord'));
    await page.evaluate(() => arkTheme.setPalette('solarized-light'));
    await page.evaluate(() => arkTheme.setMode('system'));
    assert.equal(await theme(), 'solarized-light');
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.waitForFunction(() => document.documentElement.dataset.theme === 'nord');
    await page.evaluate(() => arkTheme.set('grok-dark'));
    assert.equal(await page.evaluate(() => arkTheme.mode()), 'dark');
    await page.evaluate(() => arkTheme.set('grok-light'));
    assert.equal(await page.evaluate(() => arkTheme.mode()), 'light');
    await page.evaluate(() => arkTheme.setMode('dark'));
    await page.evaluate(() => arkTheme.setPalette('grok-light'));
    assert.equal(await theme(), 'grok-dark', 'a light palette does not apply in dark mode');

    // The grid keeps four columns on a wide window and two on a narrow one.
    await page.setViewportSize({ width: 1100, height: 800 });
    const columns = () => page.locator('.appearance-palette-grid').evaluate(g => getComputedStyle(g).gridTemplateColumns.split(' ').length);
    assert.equal(await columns(), 4);
    await page.setViewportSize({ width: 360, height: 700 });
    assert.equal(await columns(), 2);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  } finally { await browser.close(); server.close(); }
});

test('Settings still lists every light palette when the theme script is missing', async () => {
  const { webkit } = await import('playwright-core');
  const { server, url } = await serve();
  const browser = await webkit.launch();
  try {
    const page = await browser.newPage({ colorScheme: 'light' });
    await page.goto(`${url}?notheme`);
    await page.evaluate(() => { document.querySelector('.settings-options').open = true; });
    const labels = await page.locator('.appearance-palette-grid .appearance-choice-name').evaluateAll(els => els.map(e => e.textContent));
    assert.deepEqual(labels, LIGHT.map(id => NAMES[id]));
  } finally { await browser.close(); server.close(); }
});

test('no palette name is clipped in the grid at the widths Settings gives it', async () => {
  const { webkit } = await import('playwright-core');
  const { server, url } = await serve();
  const browser = await webkit.launch();
  try {
    const page = await browser.newPage({ colorScheme: 'light' });
    const clipped = [];
    // Settings is a list beside a body: a 700 px window leaves the grid about 430 px.
    for (const width of [400, 428, 448, 488, 560, 708, 900]) {
      for (const mode of ['light', 'dark']) {
        await page.goto(`${url}?width=${width}`);
        await page.evaluate((m) => { arkTheme.setMode(m); document.querySelector('.settings-options').open = true; }, mode);
        const names = await page.locator('.appearance-palette-grid .appearance-choice-name').evaluateAll(els => els.filter(e => e.scrollWidth > e.clientWidth).map(e => e.textContent));
        clipped.push(...names.map(n => `${width} ${mode} ${n}`));
      }
    }
    assert.deepEqual(clipped, []);
    await page.goto(`${url}?width=900`);
    const columns = await page.locator('.appearance-palette-grid').evaluate(g => getComputedStyle(g).gridTemplateColumns.split(' ').length);
    assert.equal(columns, 4);
  } finally { await browser.close(); server.close(); }
});
