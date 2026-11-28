# 0133. One header row, sized by tokens an app's stylesheet can read

Status: Accepted. Date: 2026-11-28.

## Context

The title bar was 44 px, the Mac window of ARK Desktop made it 36 px, and the sidebar's tiles
carry 64 px faces and 13.5 px names. The header read as a different, smaller product. The page
a browser gets from a served runtime has to look and move like the window.

## Decision

| Rule | Detail |
|---|---|
| One row | `--header-h` (52 px) is the height of `.sidebar-top`, `.topbar` and `.pane-head`, plus `env(safe-area-inset-top)` |
| Sizes in tokens | `--header-control` 36 px, `--header-icon` 18 px, `--header-face` 28 px. A stylesheet an app adds may read them; ARK never reads an app's |
| Shell kind, not app | `data-shell` (`desktop` or `browser`) and `data-os` say how the page is hosted. Nothing in ARK says which app |
| Look is the app's | The header band, the rounded page sheet and ghost header buttons are drawn by the app's stylesheet, for every shell. Only the Mac window's native blur and the clearance for its window buttons depend on `data-os="macos"` in a desktop shell |
| Phones | `viewport-fit=cover`; header rows and dock pad their own edges; fields are 16 px on touch screens; `theme-color` follows `--bg` |

## Consequences

An app that styles the header must follow ARK's tag: its stylesheet reads `--header-h`, which
older pages do not define. ARK is released first, then the app bumps its pin.

## Alternatives

| Option | Why not |
|---|---|
| Keep 44 px and enlarge only the face | The row stays smaller than the sidebar tiles; the owner saw the mismatch |
| Draw the band in ARK for browsers | ARK never carries an app's look (workspace boundaries); ARK alone stays plain |
