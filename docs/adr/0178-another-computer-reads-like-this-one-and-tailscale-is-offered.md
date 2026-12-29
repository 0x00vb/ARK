# 0178. Another computer reads like this one; Tailscale is offered, not installed

Status: Accepted 2026-12-28
Date: 2026-12-28

## Context
Linking a computer is optional. Once linked, its agents, files and terminals work here (ADR 0139,
0164, 0170), but the window kept saying so: the computer's name in the title, on the composer, in
the side pane's title, in Search and in results. The owner: it must feel like the same computer.
A linked computer on another network is reached over SSH or an address; Tailscale makes both easy.

## Decision
| Topic | Decision |
|---|---|
| Names | A computer is not named while it answers. It is named where the name changes what the person does: a question from there (the command runs there), an agent's details, Settings, Computers, sending a project's files there, and when it does not answer |
| Where an empty chat runs | The choice stays, as an icon. Only a computer the person just picked is named, until the chat starts |
| Tailscale | ARK does not bundle or install it. It is a network of the whole computer with its own account, its own terms and a system permission, and ARK works without it. Add a computer says what is true: Get Tailscale, Turn on Tailscale, or the computers on it |
| Turning it on | `tailscale up` with no options, only on the person's click: it connects as the person left it |

## Not done, and why
- An embedded Tailscale (`tsnet`): a second network identity to sign in, in a language ARK does not ship.
- No name on a question from another computer: a person must know where a command will run.
