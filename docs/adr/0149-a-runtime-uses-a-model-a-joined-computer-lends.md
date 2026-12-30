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
| Switch | `lend_sign_ins` (bool) in the computer's store, on by default. Off: `lend_offers` answers nothing and a call gets `not_lent`. The `lend_sign_ins` call reads and sets it |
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

## Who may use a lent sign-in (2026-12-30)

A lent sign-in is one person's plan, and a shared ARK has others in it. A call is lent only for
work the owner of the runtime started there: a chat turn from its own window or paired phone,
and what continues that turn. Unknown means no.

Refused: anything a joined computer asked for, group chats, schedules, tasks an agent started
(the owner's colleagues too), board and handed-off work, and a call nothing was said about. The
list of models leaves lent ones out for another computer, and the call checks again before it
goes to the lender (`per_agent::started_by_owner`, `may_borrow`).

A joined computer is refused even when it is the owner's: the runtime does not keep whose a
computer is. Telling them apart needs the person recorded when a computer joins and the
asking computer kept on each turn.

Not covered: the runtime does not know that a joined computer that lends belongs to its owner.
