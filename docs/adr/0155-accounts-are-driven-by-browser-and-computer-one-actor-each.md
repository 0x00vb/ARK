# 0155. Accounts are driven by browser and Computer, one actor each

Status: Accepted (browser half). Date: 2026-12-17. Amends 0015 (the signed-in browser). The Computer half (WhatsApp desktop) follows in its own change.

Amended by 0179: the model never types a password; the host fills one, only from the Vault (`browser.sign_in`). A sign-in page whose login the Vault keeps does not pause the account.

## Context

A person's Instagram or WhatsApp account has no official integration ARK can use today. The route
that works is the browser the person signs in to, driven by an agent. Three things go wrong with
the one shared `signed-in` profile (ADR 0015): two accounts share cookies; its lease is memory
only and ends after 60 s idle, so an agent that waits 4 to 15 minutes between sends loses it;
and nothing stops an agent that hits a login wall, a checkpoint or a block from trying again.

## Decision

| Topic | Rule |
|---|---|
| Name | `browser.open {url, account}`. `account` is a name such as `ig:redagro.ar` or `wa:+549...`: letters, digits and `. _ - : + @`, at most 64. `account` wins over `signed_in` |
| Profile | `<store>/browser/accounts/<id>/` (folder 0700, `:` and other marks written `%XX`). A visible browser, one process per active account. Cookies never cross accounts |
| Sign-in | The person's, in that window, or `browser.sign_in` with a login they keep (ADR 0179). The model never types a password; ARK never types a code or a captcha |
| Registry | `<store>/browser/accounts.json`, no credentials. Per account: `agents` (who may use it; empty means any), `owner_system` (anything but `ark` and ARK refuses it), `daily {actions 30, sends 6}`, `min_gap_secs 240`, `max_gap_secs 900`, `window {from, to}` local, and the state: counts for the local day, last action, the gap drawn, the cooldown. A first open creates the account with the defaults |
| One actor | `<store>/browser/locks/<id>.lock`: JSON `{owner, pid, host, heartbeat_ms}`, made with `create_new`. Taken at the first action, kept until the owner's task ends or it closes the browser (`release`), refreshed every 60 s and during every wait, stale after 5 minutes without a refresh. Idle time never frees it (the 60 s lease of the signed-in browser is unchanged). Another owner waits up to 10 minutes, then fails naming the holder. Another system may write the same file to hold the account |
| Pace | Before `click`, `type` with `submit` and `upload` on an account the runtime waits until a gap drawn once in `[min, max]` has passed since the last such action (lock kept; the clock and the random source are injectable). `browser.wait {account?, seconds?}` (Observe) waits the next gap or 1 to 900 seconds |
| Caps | `actions` counts every such action, `sends` the typed submits, per local day. Over the cap: "daily limit reached (n/n)". Outside `window`: refused |
| Stop | After `open`, `click`, `type` and `upload` the page is read for a sign-in (address, a password field, WhatsApp Web's QR text), a checkpoint (address, or dialog text), a captcha frame, "action blocked" or "try again later" in a dialog, and for HTTP 403 or 429 on the site's main document, XHR or fetch (`Network.responseReceived`: status and address only). Words and addresses are in `signals.json`, English and Spanish. Text counts only in dialogs or addresses, so a post that says "try again later" is not a stop (the QR page, which is not a dialog, has its own fixed phrases) |
| After a stop | The action fails with the reason. The account gets a cooldown: sign-in, checkpoint and captcha until the person clears it (`BrowserService::clear_pause`); a 403 or 429 for 24 hours, 72 if another came within 7 days. The lock is released. Any later action on it fails at once. The person is told: `BrowserService::attention()` carries the account and the reason, and the error starts with `needs the person` for what only they can fix |

Review amendment (2026-12-18): `browser.type` refuses a password input (type `password`, or autocomplete `current-password` or `new-password`) before it focuses it. A stale lock is taken over by one taker at a time under a file lock, and a live lock moved by mistake goes back. Each `Locks` instance writes its own token (pid and uuid), so two processes with one agent name never both hold an account. A lost hold fails the next action on that account. An upload opens the file it checked (device and inode, no link followed).

## Alternatives

| Option | Why not |
|---|---|
| Keep the 60 s lease and tell the model to hurry | Pacing waits of minutes are the point; the lock would be lost in each |
| One profile, accounts by cookie swap | ARK would handle session cookies; the profile folder keeps them where Chrome keeps them |
| Retry after a block | A retry after a block is what raises it; the cooldown is the rule |
| A database lock in the store | The browser crate has no store; a file works across processes and for another system |

## Consequences

- A person clears a pause by `clear_pause` (or by editing `accounts.json`). A window that lists accounts and offers this is not built yet.
- The attention channel reaches a front-end only when the app wires it, as for the Computer's activity. Until then the person sees the failed run and its reason. The push with a screenshot waits on that wiring.
- `browser.wait` waits inside the runtime. The harness must not count it as a stalled step (an `ActionDescriptor` flag, changed in `ark-runtime`, not here).
- A count is taken when an action starts, so a failed action still counts. This keeps the account under its caps.
- Two ARK processes on one store share the lock file but not the registry's in-process guard; a second writer can overwrite a count.
