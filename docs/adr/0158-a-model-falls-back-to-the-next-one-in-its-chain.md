# 0158. A model falls back to the next one in its chain

Status: Accepted. Date: 2026-12-17.

## Context

The owner runs agents on two subscriptions: OpenCode Go (DeepSeek v4) for mechanical work and Claude Code for the rest. When one is down, out of quota or not installed, a call failed and the harness sent it again to the same model (`RetryPolicy`), so the run failed. Seen 2026-12-17: `opencode:opencode-go/deepseek-v4-pro` answered "no reply" in under 0.5 s on every try.

## Decision

| Topic | Rule |
|---|---|
| Spec | A model spec may name a chain with `>`: `opencode-go:deepseek-v4-pro>claude:sonnet`. Each part is a whole `provider:model` spec. Everything that takes a spec takes a chain: the session model, `--model`, an agent's model |
| Global chain | `ARK_MODEL_FALLBACK` (comma-separated specs) is added to the end of every chain, without repeats |
| Where | `ark_model::build` builds a `Fallback` when the chain has more than one model. A model of the chain that cannot be built (not installed, no key) is left out with a warning; with none built, the first one's error |
| A call | Goes to the first model that is not resting. A failed call moves to the next model and the failed one rests 5 minutes. When every model rests, all are tried in order. With all failing, the error names each |
| A usage limit | The account is skipped by every chain until its reset, or for 5 minutes when it names none (0187) |
| Not moved on | `NoModel`, `Malformed` and `Refused`: the harness sends these again to the same model (ADR 0050). A streaming call that already sent text keeps its error, so text is never shown twice |
| What it says it is | `describe` and `model_id` are the model that answered last, so usage (`calls_by_model`) and traces show the model that did the work |
| Capabilities | Pictures only if every model reads them; the smallest context window of the chain; tools stay with the host only if every model leaves them to it |

## Consequences

- No new settings screen: the chain is part of the spec. A picker that lists models shows a chain as the agent's stored model text.
- A chain hides an outage from the person; the warning is in the log and the answering model in usage.
- Cost can change silently when the backup is a more expensive model.
