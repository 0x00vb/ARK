# 0142. The runtime owns the model it starts on

Status: Accepted. Date: 2026-11-28.

## Context

Nobody owned the default model. With no `ARK_PROVIDER`, ARK fell back to Ollama and
`qwen3:4b-instruct` in five places (`from_env`, `from_env_arc`, a model tier's provider, a bare
model in `model_spec`, and Ollama's own model). ARK Desktop then picked "the first ready
provider" in its page and saved it in its own `desktop.json`. A runtime with no page open (the
owner's runtime on a server) started on a local model that was not there, and every agent
followed it (dogfood 2026-11-28, finding 1; architecture audit step 1).

## Decision

| Part | Rule |
|---|---|
| No guess | `ark_model::from_env()` with no `ARK_PROVIDER` is `NoModel`. It describes itself as nothing, `Provider::chosen()` is false, and a turn on it fails with "Choose a model." A tier or a bare model names no provider by itself any more |
| The person's pick | Only a choice the person makes is kept: `Interaction::choose_model` (the window's `model` and `chat_model` calls, and the runtime's own pick below) writes the spec to the store (record `model_default`). Opening, reading or sending to a chat with its own model, agents' work turns, and the phone's `chat.model` (a model for that one chat) change only that chat (`switch_model`, `select_model`). `App::open` starts on the kept pick when nothing else named a model: a model given at start (`Start::model`, a person's `--model`) or by the app (a provider, `ARK_PROVIDER`) wins, and a start model is kept |
| No pick | `ark_model::default_model(catalog)`: the first ready backend the person connected, in the order subscription, local, API key, and its first chat model. Never a named endpoint an app registered (it may spend credit) and never a second account. `ArkUi::pick_default_model(true)` makes the runtime do this once at start; Desktop and the writing agent turn it on. None connected: it stays on `NoModel` and clients ask for a model. It runs again each time the models are listed while there is no model, so a provider connected after the start gives one |
| Kept | `ARK_PROVIDER=ollama` alone still means Ollama with its own default model, as `openai` and `anthropic` have theirs. That is a provider's default, chosen by naming the provider |

Clients only read the model: Desktop drops `settleDefault`, `adopt`, `desktop.use_model` and the
model in `desktop.json` (handed to the runtime once on the first launch of the new version).

## Rejected

| Option | Why not |
|---|---|
| Keep the choice in each app and give ARK a hook to read it | Two owners again; a headless runtime has no app page to settle it |
| Pick the default on every open from the catalog | The catalog runs the CLIs and probes Ollama: seconds, and tests would depend on the machine |
| Make it on by default in `ArkUi` | Library users and tests that give no provider would probe the machine at start |

## Check

`crates/ark-interact/tests/default_model.rs` (all three fail with the old Ollama fallback),
`crates/ark-ui/tests/orchestration.rs` `a_model_picked_in_one_client_is_the_one_an_agent_runs_on_after_a_restart`
(a pick in the window, a restart with no window, work sent to an agent runs on the pick; fails
when the saved pick is ignored),
`ark-model` `default_tests`. Desktop `ui/tests/model-default.webkit.test.mjs`.

## Amendment (2026-12-03): a lent model comes last

`default_model` takes a model a joined computer lends after the runtime's own (subscription,
local, API key), so a hosted runtime with no AI of its own starts on the person's Claude or
ChatGPT plan through their Mac (0149). Never a lent account. With no computer lending, it stays
on `NoModel` and the page asks for a model, as before.
