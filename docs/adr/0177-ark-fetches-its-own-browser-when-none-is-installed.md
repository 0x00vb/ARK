# ADR 0177: ARK fetches its own browser when none is installed

- Status: accepted (2026-12-28). Amends ADR 0015 and ADR 0052.
- Plan: `board/evidence/browser-get-20261228/PLAN.md` in the workspace repo

## Context

A computer with no Chrome, Edge or Brave gave the Browser pane "no Chrome, Edge or Brave found
on this computer (set ARK_BROWSER_BIN to one)". The person could not fix that from the pane, a
linked computer felt different from this one, and ADR 0015 said such a person gets no Browser.
A browser installed later was never seen: the path was read once, when the service was made.

## Decision

| Point | Rule |
|---|---|
| Order | `ARK_BROWSER_BIN` (a developer's override, never shown), then an installed Chrome, Edge or Brave, then ARK's own copy. Looked up at each start, so one installed later is used at the next start |
| The copy | A pinned Chrome for Testing, fetched on first need by the computer where the agent runs. Nothing is fetched in advance |
| Where it comes from | `https://storage.googleapis.com/chrome-for-testing-public/<version>/<platform>/chrome-<platform>.zip`, https only, redirects refused, `Content-Length` equal to the pinned size |
| Trust | The pinned sha256 of the whole archive, checked before anything is unpacked. md5 (`x-goog-hash`) is only a transfer check in the pin script. No Team ID or code signature check |
| Pins | `crates/ark-browser/src/get/pins.rs`, written only by `scripts/browser-pins.mjs`, which downloads each archive twice and refuses a pin unless both hashes agree, the size equals `Content-Length`, the md5 matches Google's and the program is in the archive |
| Platforms | mac-arm64, mac-x64, linux64, win64. Others (Linux arm64, Windows arm64) say Install |
| Unpacking | Every name goes through `ark_files::inside`. A link is kept only if its target stays inside the folder. Setuid and setgid are dropped. At most 50,000 entries and 2 GiB. Five minutes, with a stop flag |
| Check | On Unix the unpacked program runs `--version` before it is kept. A program that will not run is deleted and says Install |
| On disk | `<store>/browser/chrome/`, mode 0700. `<version>-<platform>/` exists only when complete. `.get-<id>/` holds `lock`, `archive.zip` and `unpack/` |
| One fetch per computer | The lock is an OS file lock, and its modification time is touched on every byte batch. A waiter waits only while another lock is held and touched within 30 s. A lock that is held but not touched is a frozen holder: the waiter fetches its own copy. A dead process's lock can be taken, and its archive is resumed with a range request |
| Winner | The finished copy is renamed into place. After a failed rename, if the program is already there, ours is deleted and the other is used. Otherwise 5 tries 200 ms apart, then Waiting |
| State | `GetState` moves only through `GetState::apply`. One `Getter` per process owns the task. Idle means not running, so there is no flag |
| Retries | Network and disk: 2 s doubling to 60 s. A wrong hash or a failed unpack: 3 quick tries, then up to 1 hour. No retries when nobody asked within 10 s: the next need starts again. No space and Install are terminal until Try again |
| What a window sees | `Unready` (`getting` with percent, stalled and stuck, or `unavailable` with `install` or `no_space`). No free text crosses a link. An older runtime sends none, so a newer page treats the answer as a frame |
| What an agent sees | `browser.*` waits up to 10 minutes for the copy. Getting answers OK with `{"status":"preparing"}`, never an error. Install and No space are tool errors in plain words |
| Words | After 10 minutes with no new byte: "Install Chrome on {computer} to use the Browser." No space: "Free up 1 GB on {computer} for the Browser." Everything else is a bar and "Getting the browser ready" |
| Off | `ARK_BROWSER_GET=off`. `scripts/ci.sh` sets it, so no test fetches a browser |

## Sizes (measured 2026-12-28, version 159.0.8154.112)

| Platform | Download | Unpacked |
|---|---:|---:|
| mac-arm64 | 201,509,367 | 395,011,977 |
| mac-x64 | 213,195,981 | 405,720,593 |
| linux64 | 209,036,698 | 432,772,500 |
| win64 | 218,390,088 | 476,170,167 |

The copy needs about 600 MB free while it is unpacked, and about 400 to 480 MB after.

## Consequences

- `BrowserService::browser()` returns `Option<PathBuf>` and fetches nothing (Breaking).
- ADR 0052's "Missing Chromium is shown with Try again" now applies only after ARK could not get
  its own: Install on a platform with no build, a program that will not run, or ten minutes
  with no byte.
- ADR 0015's "A person without Chrome, Edge or Brave gets no Browser" no longer holds.
- A computer pays one download of about 200 MB the first time its Browser is used.
- The pins age. A release runs `scripts/browser-pins.mjs`, which prints their age.
- Not run: Windows (the fixtures run on macOS), `--version` on Linux (checked by the fixture
  only), the page in Desktop's own window.
