# 0179. The Vault keeps logins and tokens, and nothing returns them

Status: Accepted
Date: 2026-12-29
Amends: 0028 (secrets), 0155 (accounts driven by the browser)

## Context

A person gives agents logins and tokens by pasting them into a chat, where they are stored and
sent to the model. ADR 0155 says ARK never types a password, so there is nowhere else to put one.

## Decision

What ARK may say: "ARK types your password on the site's sign-in page and does not hand it to the
agent. The site receives it, agents can then act while signed in, and an agent allowed to run
programs or control this computer is not fully walled off from it."

| Question | Decision |
|---|---|
| What is kept | One record kind `vault_item`: id, kind (`login` or `token`), name, site, user, note, time, whether it needs its value again, and when it was last used |
| Where the value is | Only in `Secrets` (ADR 0028), under the item's id (`vault:<uuid>`). Vault items now share that store with account tokens and API keys |
| Reading it | No call, to a page or a model, returns a value. Its type has no `Debug` or `Serialize`. The host takes one only to fill a sign-in form |
| Site | One exact https host, parsed where it enters. A public suffix or the root of a shared host (`co.uk`, `github.io`, `pages.dev`, the public suffix list) is refused |
| In a chat | `vault.ask { site, kind, why }` waits as a question, also in Auto. ARK draws a card from the question and sends back the site and kind it shows; the host refuses another. The value goes from the card to the host by `vault_save`, apart from the answer. The answer only says the person is done with the card (Cancel is the same answer with nothing saved). The model hears `saved: <name>` or `the person did not give it`. A phone or a terminal can still answer Deny, which the model hears as a refusal |
| Saving over an item | Refused unless the person said to replace it. An empty name or note keeps the old one |
| Delete | The value goes at once. Undo brings back the item without it |
| Clients | The window manages it. A phone browser lists it. A teammate's computer, a hub, a connected program and the iPhone app have no call for it |
| 0155 | The model never types a password. The host fills one, only from the Vault (below). Tokens are kept and not used yet |

## Signing in

`browser.sign_in { account?, item? }`. The model names at most which login.

| Question | Decision |
|---|---|
| Which login | Those of the open page's host, exactly. `item` (name or user) picks among several |
| Where it types | The top page, at `https` on exactly that host and no port, as the browser reports it. No frame |
| Filling | A script of a world of its own checks the host again and sets the value on the marked field itself, so the focus does not matter |
| Sending | The marked fields are in one form and it is valid, then `requestSubmit`. Where it goes is judged on the request, not on the form |
| Requests while it is filled and sent | Held by CDP `Fetch` and judged one by one; service workers are passed by. No address with the password goes anywhere. Anything goes to `https` on exactly that host. Elsewhere only a `GET` or `HEAD` with no body, and only a redirect, a frame, or a stylesheet, image, font, script or media. A stopped request that carried the password, or a stopped page load, fails the sign-in. Frames that run in their own process and the site's service worker are held too; a dedicated worker's requests are held with the page's. A recent click is used up before sending, so the form cannot open a window that nothing holds. The browser's waiting events are never dropped from the queue. Interception is taken off only after what waits is judged. The page is closed instead when something of it cannot be held, when it makes more than 2000 requests, or when the sign-in is dropped |
| Where the checks run | A world of their own, where the page's scripts cannot change what is read |
| Two pages | User, then password: each page is checked again |
| After it | The password field is emptied. Answer: `signed in`, `wrong user or password`, `needs you: code` (or captcha, checkpoint, the site refused, no form ARK can check), or `no login kept for <host>` |
| Tries | The item is held from before the value is read, across restarts, and only `signed in` frees it: a wrong password, a need, an error, a stop or a crash hold it until the person presses its button in the item ("Asked for a code. Try again") or gives a new password. Tries are 60 s apart. A site that shows no password field after a failed sign-in reads as signed in: the third in a row, each within 10 minutes of the last, holds it too. Further apart they are not told from a login that is needed again, so an hourly schedule on such a site goes on. There is no count per day |
| An account (ADR 0155) | A sign-in page ARK keeps the login of does not pause it. A code, a captcha or a checkpoint after sending does |
| What is a password field | One function (`secret_field.js`) for the snapshot, the refusal of `browser.type`, the sign-in detection and the fill. A field ARK filled stays one after "show password" |
| Text that leaves | Everything a browser tool returns, errors too, is compared in the host with each password typed since ARK started, setting aside spaces, case and percent escapes. A string that holds one is replaced whole, and long strings are cut only after |
| Pictures | None of a document a password was typed into, nor of a page whose text, field values or attributes hold one, nor, once one was typed, of a page with a shadow root |
| Logs | The CDP socket's two tasks log nothing: the socket library writes whole frames at trace |
| Chrome | Password saving and autofill are off in every profile ARK starts |
| Asking | `asks_first`: also in Auto and where a run may change things alone. The question says the agent can then act there, also on sites that use that sign-in. "Always for this agent" is a lasting grant of its project, `vault-sign-in:<item>@<site>@<who>` (`chat` or `agent:<name>`), shown and removed in the item, removed with the item and with the agent. After a no it is not asked again for 10 minutes; `vault.ask` for the same site likewise. A helper is another agent. A scheduled run waits on the question as needs you |
| Who is lent nothing | Work an agent on another computer handed on, work of an outside program, whatever a joined runtime or a team computer sends here (messages, tasks, schedules it sets or changes), and what any of these led to, also `work.later` (`Caller::Elsewhere`, also the default of a browser nobody told). Such a caller cannot answer a sign-in question or add words to a turn started here. Another project on this computer is served |
| Through a hub | A phone or web app that reaches this computer through your hub cannot be told from the hub: its work here cannot use kept logins and it cannot answer a sign-in question.<br>To do either, pair the device with this computer, or act on this computer |

## What the Vault does not protect from

It protects from copies of the store, from other people and from what the model reads.

| Not protected | Why |
|---|---|
| A program the person's agent runs as the person | It can read what the person can: the OS keychain may ask, a server's `secrets.key` does not. It is not walled off |
| An agent that drives the person's screen or a browser window while a value is being typed or revealed | The card is on that screen |
| An agent that drives the person's screen can press the buttons too | It can press Delete, Replace or Save. It cannot read a value back |
| A phone's browser signed in to the server | "A phone only lists" is a rule of the page, not a wall: its session can make the same calls as the window |
| The signed-in site's own scripts | They receive what is typed. Interception lasts about 8 s: a script can keep the value and send it later |
| What is not a held request | A WebSocket, WebRTC, a window the page opened before, or a shared worker is not held |
| An encoded value | A frame, an image or a `GET` redirect to another host can carry it |
| A sign-in that is shared | A yes for a host such as `accounts.google.com` opens what that account signs in to |
| The session | It stays after the sign-in, in that browser profile. Agents act signed in until the site signs it out |
| A page that rewrites the value | Reversed, re-encoded, broken up with other characters, drawn on a canvas or in CSS, or shown in a frame from another site: the comparison and the picture rule do not see it |
| Pictures of the Computer tool | `computer.look` shows the screen as it is: no comparison, no holding back |
| A page that shows the password after ARK restarts | The list of typed passwords is in memory only |
| A login with no form, in a frame, or with two password fields | Not typed: needs you |
| A login that posts to another host, or whose next page loads only from another host | Stopped, also a post to a captcha or sign-in service on another host: some real sites will not sign in. A redirect without a body is followed |
| A joined runtime (your hub) | It can type in a Terminal of the chat it shares, so it reaches what you can on this computer, a server's `secrets.key` too. It is lent no login, and it is not walled off. Work it queued or scheduled before this version counts as yours |
| The person's own calls from another computer | A schedule or a task they make there through the window's calls is theirs, not handed on |
| A host where strangers publish under paths | Only the public suffix list is refused |
| An app that collects `log` records without `tracing` | The socket library's frames are silenced for `tracing` only |
| A password of a few characters | It is still hidden everywhere, which hides much of an ordinary page |
| A secret typed anywhere else | A password pasted into a message, a note, a site or a file is an ordinary word |
| The connection to a server the person opens in a browser | The value crosses it once, as protected as that connection is |
| The name, site, user and note | They are not secrets and are stored in plain text. A CSV import leaves notes and one-time codes behind |
