# 0149. A runtime uses a model a joined computer lends

Status: Accepted. Date: 2026-12-03. Amends 0142 (the default model), builds on 0138, 0147 and 0148.

## Context

A runtime that other computers joined and that runs elsewhere than the person's Mac has no AI of
its own: no key, no local model, and a Claude Code or Codex sign-in that lives on the person's Mac. A chat there said "Choose a model."
The person already has a Mac joined to that runtime (0138) with a Claude or ChatGPT plan.

## Decision

| Part | Rule |
|---|---|
| Design | A joined computer lends one model call at a time. The runtime sends the system prompt, the messages and the tool list; the computer runs its CLI with its own tools off and answers with text and tool calls. The runtime runs every tool, where the agent's files are. Rejected: running the whole turn on the Mac (it would hold a second home for the agent and run a cloud agent's tools, which 0139 refuses) |
| Spec | `lent:<provider>:<model>` (`lent:claude:sonnet`, `lent:claude~<id>:opus@high`). `ark-model` holds `trait Lender` and `lent::register`, like `endpoints::register`. ARK names no consumer: an app registers the lender. `ProviderError::Away { words, choose }` carries the words |
| Protocol | Only on the dial, with the hub token. `lend_offers` (`/rpc`, in `hub_scope::CALLS`) answers `[{provider, label, models, ready}]`, no identity. `POST /lend/v1/complete` answers `text/event-stream`: `{"text"}` per piece, then `{"done": {content, tool_calls, usage}}` or `{"error": {code, words}}`, and `: ping` every 15 s. The hub closing the stream ends the call and its CLI |
| Who may call | A hub token on a stream of the dial. An owner token gets 403. The LAN listener with a hub token, a phone and a member stream get 404 |
| What is lent | Only `claude`, `codex`, `opencode` and their `~<id>` accounts (OpenCode has no accounts, see the amendment). Never an API key, an endpoint or a local model. Claude runs with `--tools ""`, `--strict-mcp-config`, `--setting-sources ""`; Codex with `CODEX_FEATURES_OFF`. Each call runs in a fresh empty folder, removed after. No runtime credential reaches the CLI (0148) |
| Caps | Body 8 MiB, 4 pictures, 2 calls at once, 10 minutes a call, `LEND_DAILY` = 300 replies a day (UTC) per computer, then `busy` "Lent enough for today". Counted when a reply finishes |
| Switch | `lend_sign_ins` (bool) in the computer's store. Unset, it is on for ARK Cloud (`https://*.aiark.dev`, a runtime of one account) and off for any other runtime, whose admin may be someone else. Off: `lend_offers` answers nothing and a call gets `not_lent`. The `lend_sign_ins` call reads and sets it |
| Seen | The computer keeps how many replies it lent today and when the last was. The `lend_sign_ins` call answers `{on, today, last_ms}`, so an app can show "Lent 12 replies today". A lent call counts in `Host::busy()` |
| Which computer | The one that served this chat's last lent call, if it answers and still offers the provider; else the one that dialed last and offers it ready. One fail over, only when no text arrived and the failure was away, busy, signed out or not lent |
| Default | `default_model` takes a lent model after the runtime's own (subscription, local, API key), never a lent account. The catalog lists them as "Claude (from <computer>)" |
| Words | No computer: "No computer of yours is lending Claude right now. Open ARK on your Mac, or choose an AI." (ChatGPT for Codex). Stopped during the reply: "<name> stopped answering during the reply. Send again." Busy: "<name> is busy with other replies. Try again in a minute." Daily cap: "<name> has lent enough for today." Signed out: "Claude Code on <name> is signed out. Sign in there, or choose an AI." The page opens the model menu with the text kept when none lends or it is signed out (`turn_finished.model_away`) |

## Threat

| Threat | Control |
|---|---|
| A compromised runtime spends the person's Claude or Codex plan with any prompt | At most 2 calls at once and 300 replies a day per computer, then `busy`. The computer shows the count. The switch turns it off. The runtime can ask for text and tool calls only: no tool runs on the computer and no credential leaves it |
| A runtime reads the computer's files through the CLI | The CLI has its tools off and runs in an empty folder; project and user settings are not read |
| Another client uses the route | Hub token on the dial only (owner 403, others 404) |

Lending is on by default. The person's call is the switch.

## Amendment: OpenCode (2026-12-03)

`opencode` (the OpenCode CLI, any provider the person signed in to there) is lent the same way:
`lent:opencode:<provider>/<model>`, offered as "OpenCode", same caps, switch, folder and words
(`lent::person_name`: "OpenCode"). It is not the `opencode-go` API key provider, which is never
lent. `ark_model::cli::Cli::Opencode` runs one completion as:

| Part | Rule |
|---|---|
| Command | `opencode run --standalone --format json --agent ark [-m <provider>/<model>]`, the system prompt and transcript on stdin, in the call's folder with `PWD` set to it (OpenCode reads `PWD`, not its working directory). `--standalone`: a private server, not the person's background service. No `-m` for the model `default`; a model starting with `-` is refused |
| Tools off | `OPENCODE_CONFIG_CONTENT` defines agent `ark` with the permission `{action: "*", resource: "*", effect: "deny"}`: OpenCode offers no tool its agent denies for every resource. The policy `{action: "integration.use", resource: "mcp:*", effect: "deny"}` removes the MCP servers of the person's own configuration |
| No other config | `OPENCODE_DISABLE_PROJECT_CONFIG`, `OPENCODE_CONFIG_PROJECT_DISABLE`, `OPENCODE_DISABLE_CLAUDE_CODE`, `OPENCODE_DISABLE_AUTOUPDATE`, `OPENCODE_DISABLE_FILEWATCHER` set to 1; `OPENCODE_CONFIG` and `OPENCODE_CONFIG_DIR` removed. The person's global configuration still loads, so their own providers work |
| Reply | OpenCode has no reply schema. The model is told to answer with one JSON object (`action`, `text`, `tool_calls` with object arguments), read from the last `text` event, bare or in one code fence. Prose is the reply; text that names `tool_calls` and is not JSON is an error. Tool calls come back as with Claude Code. Text arrives when the reply is complete (`run --format json` has no text deltas) |
| Usage | `step_finish` tokens: `input`, `output`, `reasoning`, `cache.read`, `cache.write` |
| Signed in | `opencode auth list --standalone --format json` lists a connection for at least one provider. Only provider names are read, never the connections. Models come from `opencode models --standalone` after that, kept 5 minutes |
| Not lent or done | No pictures (text only), no vendor session (each call resends the transcript), no web search, no accounts (`model_account_add` refuses `opencode`), no in-app sign-in link: the page runs `opencode auth login` in a terminal like the other CLIs |

The flags and variables above were read from `opencode` 2.1.2's help and its program text. Two
live `run` calls reached the provider and got the free-usage limit error, so the success events
are taken from that source, not from a recorded reply (`../board/evidence/one-place-20261203/opencode-shape.txt`).

## Not done

Vendor terms for lending a subscription to a hosted runtime are the owner's to check before this
ships to customers.

## Check

`crates/ark-model/src/lent.rs` tests, `crates/ark-ui/tests/lend.rs`, page scenario `model-away`
in `crates/ark-ui/tests/page.rs`. OpenCode: the `opencode_*` tests in `crates/ark-model/src/cli.rs`
and `catalog.rs`, `a_lent_opencode_call_runs_there_with_its_tools_off_in_the_calls_folder`, page
scenario `models`.

## Who may use a lent sign-in (2026-12-30, amended 2026-12-31)

A lent sign-in is one person's plan, and a shared ARK has others in it. It serves only the person
who owns the runtime: the ARK Account the runtime was started for. Unknown means no.

| Part | Rule |
|---|---|
| Whose computer | A join code carries the account it was made for, and the runtime keeps it with the computer. Only the program that signed the person in gives it (`computers::invite_for`). A code shown in Settings, Computers (`computer_invite`) names nobody, whoever asks for it: the owner gives those to teammates too. The joining computer never says it. A code with no account counts as somebody else's |
| Joining again | A computer that shows the live credential this runtime gave it is the same installation. With a code for the same account, or one that names nobody, it keeps its id, name, account, agents and chats, and gets a new credential. The one before works until the first dial with the new one, and ends then: the answer to a join can be lost. Until that dial the runtime also keeps calling it with the token it had. Removing the computer ends both. The credential is sent only to the address that gave it. A name, an id or a credential with another account's code never takes a place: that computer is a new one ("NAME 2") |
| Who lends | Only a joined computer of the owner's account |
| Who is calling | Said once, where the caller is known (`per_agent::started_by_owner`): the app's window, a request with the owner's token, session or paired device (`serve::handle`), a paired device's change that waited (`resume_client_mutations`), the terminal, and a joined computer by its account. A call nobody said this of is not the owner's (`owners_call`) |
| Whose work | Written on the work when it is made (`StartedBy`) and followed to its start (`TaskRecord::started_by_owner`): what the owner asks, their schedules, group messages and tickets, what continues such work and what their agents give. Another person's, an outside program's and work whose start is not found are refused |
| A schedule | Its own times are its maker's. A run somebody asks for now is of whoever asks, and so is what carries it on. Only the owner resumes the owner's paused schedule. Another person who changes it makes it theirs |
| Work run again | Of whoever asks, unless both are the owner |
| Words of others | A message of another person does not join an owner's turn that may be lent a sign-in, also as a later model of a chain, nor its brief. It waits for a turn that is not. The result of work a chat started goes back to that chat, into a turn of the person whose work it is and no other: in a chat several people write in, each person's results continue that person's last turn |
| Where it is asked | The list of models leaves lent ones out for another person, the lender is asked only for the owner's computers, and the call checks again |
| Refused work | Ends at once with one line; it is not tried again |

A client cannot say whose its work is: the runtime writes it from who is calling.

### Kept before this

| Kept | Read as |
|---|---|
| A schedule, and its runs | The owner's, so it goes on, unless it says another computer asked for it (`from_computer`). A version before 0.77 did not write that, so a teammate's schedule from then reads as the owner's. One the owner made from their second computer cannot be told from a teammate's: it is refused until they make it again, and the refusal says so |
| A waiting message | The owner's when it says it was sent here; one from before 0.77 does not say, and is not |
| A message to an agent or a result, not yet read | Goes into the next turn, as before |
| A computer that joined | Its account is not known, so it does not lend. A runtime that has an owner asks it to join again in the answer to its dial (`ark-join: again`, kept as `Membership::join_again`). An app where the person is signed in does that by itself, with a code for them, and the computer keeps its place |

### Not covered

- A computer whose store and secrets were copied to another one shows the same credential, so it is
  the same installation here.
- A runtime started for no account lends nothing from a joined computer.
- The account is the one of the join. A computer that later signs out or changes account counts as
  the first one's until it is removed. The work itself keeps "the owner", not an account id: a
  store moved to a runtime of another account would read it as that owner's.
- A computer joined by hand, with a code from Settings, Computers, is nobody's, also when it is the
  owner's own. It has its agents, chats and files as any joined computer, but it does not lend its
  AI sign-in, and what is asked from it does not use the one the owner lends. In an app where the
  owner is signed in it joins again by itself and is then theirs; elsewhere it takes a code made
  with `invite_for`.
- What others write where the owner's agents read it (a ticket, a file, a note) still reaches
  those runs.
- Who makes the code with the account (the cloud service and the desktop app) is outside this
  repository.
