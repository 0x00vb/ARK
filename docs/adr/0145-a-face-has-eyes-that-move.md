# 0145. A face has eyes that move

Status: Accepted. Date: 2026-11-28.

## Context

The owner on 2026-11-28: "minimal UI changes: the eyes of the pet assets moving, like Grok bots,
and if the mouse is close, follow the mouse." Pets are drawn by the app as a background image
of a face, so the page cannot move what is painted into it.

## Decision

| Part | Rule |
|---|---|
| Markup | `agentFace` (and `ark.faceEyes(el)` for an app's own avatar) adds two empty `span.face-eye` children, `aria-hidden`, `data-side="l"` and `"r"`, and marks the face `data-eyes` |
| Default look | `.face-eye { display: none }`. A page whose app styles nothing is unchanged. The app's CSS shows and places them, and may swap the face to an image without painted eyes under `[data-eyes]` |
| Motion | `face-eyes.js` writes only `translate` and `scale` on the eyes; the CSS transition on `translate` eases looks and glances. A blink is two instant changes (every eased frame costs a repaint). No frame loop |
| Blink | Every 3 to 7 s, closed for 110 ms, sometimes twice |
| Many faces | Past 6 live faces the blink and glance timers stretch in proportion, so thirty faces do about the work of six |
| Glance | Every 4 to 9 s a small offset held under a second |
| Follow | A fine pointer within 200 px of a face: the eyes ease toward it, at most 5 % of the face wide and 4 % high; they ease back when it leaves, on blur or when it leaves the window |
| Small and touch | A face under 24 px only blinks. A touch pointer or a device without hover never follows |
| Cost | Only faces in view (`IntersectionObserver`) and only while the tab is visible. One `pointermove` listener coalesced by `requestAnimationFrame`, installed while a face is alive. Rectangles are cached and refreshed on scroll, resize or after a second |
| Reduced motion | `prefers-reduced-motion: reduce`: eyes stay still, live when the setting changes |

## Why not draw the eyes in canvas or SVG

A face is a background image in every app; replacing it per app would put app art in ARK. Two
empty children keep ARK generic: the app owns the art and where the eyes sit.

## Consequences

| Effect | Note |
|---|---|
| Public page API | `ark.faceEyes(el)` |
| Apps without eye art | See no change |
