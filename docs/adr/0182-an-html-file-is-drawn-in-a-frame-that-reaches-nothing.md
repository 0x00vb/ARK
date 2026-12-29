# 0182. An HTML file is drawn in a frame that reaches nothing

Status: Proposed. Date: 2026-12-29. Extends 0176 (documents are looked for, not kept).

## Context

Agents write HTML pages for people: a proposal of a screen, a report, a mock-up. ARK showed only
their source. The owner asked (2026-12-29) to see such a design drawn, and to have one place that
holds the truth of it.

A page an agent wrote is not trusted. It may hold text from the web, and it runs script. The window
beside it can call the runtime.

## Decision

| Part | Decision |
|---|---|
| The design | The file is the design. There is no record, no id and no copy. A design is an `.html` file with a folder named `designs` in its path (`ark_files::documents::is_design`) |
| Finding them | `documents` takes `designs: true`, in the same search and limits as 0176. A `designs` folder counts in a source tree too |
| Drawing | Every `.html` file opens as its page, with Source for its code. The file view reads it again when it changes. Widths: Phone, Tablet, Full |
| Where it runs | `web/preview.html`, in an iframe with `sandbox="allow-scripts"` and no other permission, so its origin is opaque |
| What it reaches | Nothing. `default-src 'none'`; inline style and script; images, media and fonts only from `data:` and, except fonts, `blob:` |
| Handing it over | One message from the window that holds the frame. `preview.html` puts the page in a frame of its own, with `srcdoc`. A change makes a new one |
| Leaving | The page cannot go to an address. ARK's page must allow outside frames for its Browser, so the holder in between does not: `frame-src 'none'` |
| Small ones | A policy of their own with `script-src 'none'`, and `inert`: no script, no focus |

The policy is set three times: the response header, the `<meta>` in `preview.html`, and the frame's
`sandbox`. The native window serves files without headers, so the meta and the sandbox hold there. A
person who opens `/preview.html` itself gets the header's `sandbox`. The page of ARK keeps its own
policy without change.

## Alternatives

| Option | Result |
|---|---|
| `srcdoc` | The frame inherits the policy of ARK's page, which refuses inline script. Loosening that page's policy is not an option |
| A `blob:` address | Inherits the policy too |
| A second port or host for pages | A second listener to open, protect and reach over SSH and the phone |
| Open it in the person's browser | It has the network there, and leaves ARK |
| A record for each design, with versions | The file already is it. Version control and Restore hold the versions |

## Consequences

- A page that loads a library, a font or a picture by address shows without them. The `design` skill
  tells agents to write everything into the file.
- Not covered: a name lookup (`dns-prefetch`) and WebRTC. No policy stops WebRTC: Chrome and WebKit
  do not know `webrtc 'block'` (measured 2026-12-29). A page that runs can send out what it holds
  itself. It holds nothing of ARK, the project or the person. A small one runs no script.
- A page can loop forever. It then holds its own frame, and in some engines the window. Closing the
  file ends it.
- The iPhone app shows the source until it has the same view.
