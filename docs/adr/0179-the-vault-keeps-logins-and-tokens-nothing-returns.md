# 0179. The Vault keeps logins and tokens, and nothing returns them

Status: Accepted
Date: 2026-12-29
Amends: 0028 (secrets), 0155 (accounts driven by the browser)

## Context

A person gives agents logins and tokens by pasting them into a chat, where they are stored and
sent to the model. ADR 0155 says ARK never types a password, so there is nowhere else to put one.

## Decision

| Question | Decision |
|---|---|
| What is kept | One record kind `vault_item`: id, kind (`login` or `token`), name, site, user, note, time, and whether it needs its value again |
| Where the value is | Only in `Secrets` (ADR 0028), under the item's id (`vault:<uuid>`). Vault items now share that store with account tokens and API keys |
| Reading it | No call, to a page or a model, returns a value. Its type has no `Debug` or `Serialize` |
| Site | One exact https host, parsed where it enters |
| In a chat | `vault.ask { site, kind, why }` waits as a question, also in Auto. ARK draws a card from the question and sends back the site and kind it shows; the host refuses another. The value goes from the card to the host by `vault_save`, apart from the answer. The answer only says the person is done with the card (Cancel is the same answer with nothing saved). The model hears `saved: <name>` or `the person did not give it`. A phone or a terminal can still answer Deny, which the model hears as a refusal |
| Saving over an item | Refused unless the person said to replace it. An empty name or note keeps the old one |
| Delete | The value goes at once. Undo brings back the item without it |
| Clients | The window manages it. A phone browser lists it. A teammate's computer, a hub, a connected program and the iPhone app have no call for it |
| 0155 | The model never types a password. The host may fill one, only from the Vault. Filling is not built yet: no action uses a saved value |

## What the Vault does not protect from

It protects from copies of the store, from other people and from what the model reads.

| Not protected | Why |
|---|---|
| A program the person's agent runs as the person | It can read what the person can: the OS keychain may ask, a server's `secrets.key` does not. It is not walled off |
| An agent that drives the person's screen or a browser window while a value is being typed or revealed | The card is on that screen |
| An agent that drives the person's screen can press the buttons too | It can press Delete, Replace or Save. It cannot read a value back |
| A phone's browser signed in to the server | "A phone only lists" is a rule of the page, not a wall: its session can make the same calls as the window |
| A secret typed anywhere else | A password pasted into a message, a note, a site or a file is an ordinary word |
| The connection to a server the person opens in a browser | The value crosses it once, as protected as that connection is |
| The name, site, user and note | They are not secrets and are stored in plain text. A CSV import leaves notes and one-time codes behind |
