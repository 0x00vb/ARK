// The one place the tests start a browser. On some computers WebKit starts and then never opens
// its first page, about one time in five: nothing fails, the test waits for ever. A browser is
// handed over once it has opened a page, and one that does not is closed and started again.

import playwright from "playwright-core";

const TRIES = 6;
const FIRST_PAGE_MS = 10_000;

/// `work`'s answer, or false after `ms`.
async function within(ms, work) {
  let timer;
  const late = new Promise((done) => { timer = setTimeout(done, ms, false); });
  try { return await Promise.race([work, late]); } finally { clearTimeout(timer); }
}

const starts = (type) => ({
  async launch(options) {
    for (let left = TRIES; left > 0; left--) {
      const browser = await type.launch(options);
      const opened = browser.newPage().then((page) => page.close()).then(() => true);
      opened.catch(() => {}); // Closed below while it still waited.
      if (await within(FIRST_PAGE_MS, opened)) return browser;
      await within(2000, browser.close());
    }
    throw new Error(`the browser started ${TRIES} times and never opened a page`);
  },
});

export const webkit = starts(playwright.webkit);
const chromium = starts(playwright.chromium);
/// The browser `ARK_UI_BROWSER` names, else WebKit, the engine of ARK's window on a Mac.
export const engine = process.env.ARK_UI_BROWSER === "chromium" ? chromium : webkit;
