# 0164. A server on another computer opens here as localhost; tailnet computers are offered

Status: Accepted. Date: 2026-12-27. Builds on 0052, 0114, 0138, 0147.

## Context

A chat or agent on a linked computer starts a server on port N. A click on `localhost:N` here
opens this computer's port N, which is the wrong one or nothing. The owner wants every computer to
feel like this one.

## Decision

| Part | Decision |
|---|---|
| Where bytes go | One route on the runtime, `GET /ports/v1/<port>` with `Upgrade: ark-port`. After 101 the connection is the TCP connection to loopback port `<port>` there. It rides the link as it is: SSH tunnel, dial stream or address |
| Probe | The same route without `Upgrade` answers `{"listening", "ark"}`. `ark`: a process ARK started serves it (null where the system cannot tell) |
| Here | The window call `port_open {runtime, port, offered}` listens on `127.0.0.1` and `::1` only, on N, else a free port, and says which |
| Life | Kept through sleep and network changes: each new connection uses the link as it is then. Closed when three probes in a row find nothing listening there (about 10 s), when the computer is removed or refuses the token, and when the app ends. A computer that does not answer keeps the forward |
| Offered | ARK offers only the address of a process it started (Processes, "Open in your browser"). Any other port opens only when the person clicks a printed `localhost:N` link or types it |
| Old versions | `hello` says `ports: true`. Without it the page offers nothing and `port_open` refuses |
| Tailnet | `computer_tailnet` runs `tailscale status --json` when the program is found, reads it and keeps nothing. Add a computer lists the peers that are on, with name and system. A tap fills the address. No program or no answer: no list |

## Security

| Threat | Rule |
|---|---|
| Someone else's browser or phone asks this computer to listen | `port_open` is for the window of this computer. `/rpc` refuses it for saved tokens and sessions (phones, linked runtimes, pages from elsewhere); only the app's window and the local one-time-token page may call it |
| A joined member opens ports | A stream a computer opens is served as a member: the route does not exist for it. A member's `hello` has no `ports` |
| A hub opens ports through a joined computer | The route takes the hub token: the person at the hub's window already has a shell there (0138, amended). `/rpc` `port_open` stays closed to it |
| A browser page on the far side's address uses the person's cookie | The route takes only an `Authorization` header with an owner or hub token. No cookie, no query token |
| An external client or computer credential | Refused: not an owner or hub token |
| An agent acts alone | No tool, extension or command calls `port_open` |
| The far side is used to reach other hosts or metadata addresses | The request names a port and nothing else. The far side dials `127.0.0.1` then `::1`. A query (`?host=`) is refused |
| ARK's own ports (its server, its forwards, its agent browser's DevTools) | Kept in one list (`ark_os::ports`) and refused on the far side, port 0 too |
| Other computers on this network reach the forward | It listens on loopback only |
| A local server is shadowed by the forward | A port that answers on loopback here counts as taken |
| A removed or revoked token keeps a connection | Open connections check the token every 2 s and end |

## Not covered

| Item | Why |
|---|---|
| Other users of this computer reach the forward | As with `ssh -L`. Loopback is not per user |
| Another ARK program's ports on the far side | They ask for their own tokens. The owner has a shell there anyway |
| Links printed in the Terminal | The Terminal makes no links today. Type the address in the Browser panel, then open it in your browser |
| A proxy that passes only WebSocket upgrades | A computer added by address behind one cannot forward |
| UDP | TCP only |

## Rejected

| Option | Why not |
|---|---|
| A new frame kind in the dial | SSH and address links would need their own path too |
| `ssh -L` per port | Only SSH computers; a second process per port |
| Forwarding every listening port by itself | Opens what nobody asked for |

## Check

`crates/ark-ui/tests/ports.rs` and unit tests in `ark-reach::tailnet`.
