# 0156. The browser uploads files from the project

Status: Accepted. Date: 2026-12-17. Amends 0015 and 0046.

## Context

An agent posting a picture or a video must give a page a file. The browser had no way to: a file
input listed as a text box, hidden inputs (Instagram, WhatsApp Web) were not listed, and a button
that opens the computer's file dialog would stop an unattended run on a window nobody sees.

## Decision

`browser.upload {ref?, files, via?}` (Mutate, volatile, asked like `browser.click`). The engine stays
the native DevTools client, no Playwright (ADR 0015).

| Topic | Rule |
|---|---|
| Files | 1 to 10 paths, each `ark_files::inside(workspace, rel)`. No project folder, no upload. Extensions jpg, jpeg, png, webp, heic, mp4, mov, pdf; the first bytes must match the extension (JPEG, PNG, WebP, `ftyp` brands for HEIC against MP4 and MOV, `%PDF-`). Images and PDFs up to 30 MB, video up to 650 MB, empty files refused |
| Copy | After the checks and the target is known, files are copied to `<store>/browser/staging/<uuid>/<n>/<name>` (folders 0700, files 0600), checked again (size, first bytes) and hashed with SHA-256. The browser reads the copy, never the project. The folder goes when the action ends; copies older than 10 minutes are swept when the service starts |
| `ref` is a file input | `DOM.setFileInputFiles` with the input's object |
| `ref` is another element | `Page.setInterceptFileChooserDialog` on, the element pressed (a click, or a click made with a user gesture when it has no box), `Page.fileChooserOpened` awaited 10 s, `DOM.setFileInputFiles` on its `backendNodeId`, interception off. The computer's file dialog never opens. A single-file chooser refuses several files, an `accept` that does not take a file refuses it, both after the press and before any file is set |
| No `ref` | The page's one file input, hidden or not. None, or several, is an error that lists them |
| Result | The page after the upload, plus `upload: {via, files: [{name, bytes, sha256}]}` |
| Page list | `input[type=file]` has role `file`, with `accept` and `multiple`, hidden or not when a label or a clickable parent shows. `browser.click` on one says to use `browser.upload` |
| Approval | "Upload 2 files to the page in the browser: a.jpg, b.mp4" (`ark-interact` labels) |

Drop zones (`Input.dispatchDragEvent`) are not built.

## Consequences

- The approval card names the files, not the site or their sizes: the approval request carries the input only, and the label has neither the page's address nor the project folder.
- A file input inside an iframe is not reached.
- HEIC is accepted by ARK; a site may not accept it.
- The SHA-256 in the result lets a flow tell that a piece was already uploaded.
Review amendment (2026-12-18): the upload opens the file it checked. On macOS and Linux it opens with `O_NOFOLLOW` and refuses a file whose device and inode differ from the checked one. On Windows neither is read, so a file replaced between the check and the copy is not caught there; the path check (inside the project, no link out) still runs.

