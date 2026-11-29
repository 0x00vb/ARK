# 0146. A request waits for a place; streams have their own

Status: Accepted. Date: 2026-11-28.

## Context

The owner runtime (Desktop 0.23.0 on ARK v0.57.0, behind a Cloudflare tunnel and kamal-proxy)
failed about 1 fresh browser link in 2. Every answer is `Connection: close`, so a proxy opens
one connection per request, and the page loads about 55 modules at once. The listener took one
of 16 places per connection at accept and answered `503 connection limit reached` at once when
none was free. The page's event stream kept a place as long as the page was open. A refused
module stopped the page before it showed the sidebar (card e4d8ca24).

## Decision

| Part | Rule |
|---|---|
| Open | A listener holds at most 128 connections that are not streams or carried dials. One more is refused at once: 503 with `Retry-After: 1` on the full listener, at most 64 such answers at a time (past that the connection is closed unanswered); closed on the client listener (as before) |
| Head | A request's head must arrive within 10 s, else 408 (answered like a refusal, below); the whole request within 30 s (as before) |
| Working | After its head, a request waits up to 5 s for a working place: 16 on the full listener, 32 on the client listener. Then 503 with `Retry-After: 1`. The body is read with the place (a body may be 32 MB) |
| Streams | `/events` and `/client/v1/events` give their open and working places back and take one of 32 stream places. None free: 503 with `Retry-After: 1` |
| Waiting elsewhere | `/hub/v1/reach` gives its working place back while it waits on another computer; a carried dial holds no place (ADR 0138) |
| Refusal | A 503 or a head timeout's 408 is followed by a half-close and a read of what the client still sends (at most 1 s), so the client reads the answer and not a reset |
| In code | `serve.rs` `Limits` (the four counts) and `Places` (what one connection holds: `kept`, its open place or its stream place, and `working`) |

## Why not raise the limit

A larger try-once limit only moves the burst size that fails, and streams still eat it. A short
wait turns a burst into a queue; the open cap and the head timeout keep the queue bounded.
