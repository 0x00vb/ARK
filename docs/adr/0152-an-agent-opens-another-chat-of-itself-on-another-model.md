# 0152. An agent opens another chat of itself on another model

Status: Accepted. Date: 2026-12-15. Amends 0109 (an agent chat may have its own model), 0118 (`opened` beside `later`, one open count), 0123 (the opened chat's mode), 0126 (opened chats in the batch and the lineage), 0144 (an agent chat's own model is honoured). Builds on 0130 (names as the person writes them).

## Context

The owner (2026-12-15) asks an agent such as Engineer, on Claude Opus: "plan X, build it with OpenCode DeepSeek". A new chat of Engineer should appear under it in the sidebar, run on that model without asking in an Auto chat, and when it ends Engineer's own chat should go on with the result (a review, a fix chat or the answer).

| Part that exists | Where |
|---|---|
| A conversation's own model, `SessionRecord.model`. Agent chats ignored it: `thread_models` resolved `AgentSpec.model` | 0144 |
| `work.later`: a background conversation of the same agent, the asking chat's mode copied, its answer posted into the asking chat | 0118, 0123 |
| Results of colleagues the person's turn started go to the inbox of that chat, and a continuation reads them once the batch ends | 0126 |
| OpenCode as a model provider, `opencode:<provider>/<model>` | `ark-model` |

## Decision

| Topic | Rule |
|---|---|
| Tool | `agents.open_chat {model, title, brief}` (Observe tier, `ends_with_short_reply`). Offered on the person's own chat turn of a named agent and on a continuation of one (`continues_chat`), when `AgentSpec.tools` allows it. Never on group, delegated, started, scheduled, automation, `work.later` or opened-chat turns |
| Description | Use it only when the person asked for another model or AI for part of the work, and only the one they named. The brief is self-contained and names files in the folder (PLAN.md) instead of pasting them. The result comes back to this chat. Reply in one short line and stop |
| Checks, in order | Each refuses with a plain tool error and makes nothing: (1) not the person's own turn or a continuation; (2) a word of `model` is not in the person's latest message in the asking chat (the turn itself, or the turn a continuation continues), or in the message it answers (below), after the same normalisation as the match; (3) not exactly one ready model; (4) 3 hand-offs already at work for the agent; (5) 3 opened chats already in the lineage of this person message |
| Named by the person | Checked in code, not only told in the description: every word of `model` must be in the message, and only that message counts (not an earlier one), with one exception: when the last `agents.open_chat` call on the person's message just before in the same chat was refused because its words named more than one ready model, the next message answers which one, and the words of both count ("OpenCode DeepSeek V4 Pro", then "the OpenCode Go one"). A model the person did not write is refused ("the person did not name ..., or ask the person which AI to use"). So is a model less specific than the person's words: "DeepSeek V4 Flash" does not open `deepseek-v4` (`more_specific_named`) |
| Match | `ark_model::match_ready(written, ready)`: one, none or several, as written: case, spaces, punctuation and word order do not matter, the provider word is optional (`opencode deepseek v4`, `deepseek-v4`). A model whose words are exactly the written ones wins; else the one model that holds all of them. Two are never guessed between. A provider word alone (`openai`, `claude`) names no model: a model word is required. The ready chat models are `ModelResolver::ready_models` (named providers and the catalog's ready chat models, `ModelsBuilder::ready` fixes them for tests and benchmarks). A miss or a tie lists at most 30 ready models, the tied ones then the named provider's first |
| Count | `LATER_OPEN` counts every task with `later` that has not ended, so `work.later` and opened chats together, at most 3 per agent. It counted `reply` tasks before; the two are the same set for `work.later` records since v0.47.0, so open counts do not change. `OPENED_PER_REQUEST` is 3 per person message, counted over `conversation_root`, which now follows an opened task to the turn that opened it. An opened chat also counts in 0126's 8 starts (`request_starts`) |
| Task | One hand-off path for `work.later` and `agents.open_chat` (`Inner::hand_off`). Origin copied from the asking turn, `TaskSpec.later`, a hand-off key (the turn, the model and the brief: asking twice changes nothing), `work` = the asking turn, and the new `TaskSpec.opened` and `TaskRecord.opened` (`#[serde(default)]`, left out when false; never read from a client's task). `is_chat_turn` is false for it, so it is not offered chat tools |
| Chat | A listed conversation (not `set_background`) of the same agent, so its folder and tools are the agent's. `SessionRecord.model` is the match, the title is `"{title} · {model name}"`, the asking chat's mode is copied. The sidebar's live row shows the title, so the model is visible. The page and `first_objectives` keep that title instead of the brief |
| Its model | `thread_models` resolves the conversation's own model when set, else the agent's. Any later message in that chat runs on it too |
| Approvals | As the asking chat's own turns (0123). The work reads the asking chat's mode when it starts, also when the asking turn is a continuation of the person's turn. Auto runs everything but `ask_each_time` and `person_only`. A chat set to ask asks. Group-reached work still asks |
| Result | When the opened task ends, `result_mail` puts "finished", "could not finish: <error>" or "was stopped" in the asking agent's inbox for that chat (scrubbed, 8000 characters, as 0126). The continuation follows 0126: once the batch has ended, nothing if the person stopped every chat of the batch or the asking turn was stopped or failed, at most 3 per person message, in the chat's mode |
| Display | The brief is the agent's own message, not the person's. `TaskNode.opened` lets a page draw it so, and ARK's host (`task_sender`) and the phone's conversation route (`role: teammate`, author the agent) already do. The stored turn of the chat still holds the brief as its input, so a page that draws stored turns needs its own change |
| Failure | A model that fails: the opened chat shows its failure line as any turn. The asking chat continues with "could not finish: <error>" and tells the person |

## Rejected

| Option | Why not |
|---|---|
| A new agent per model | Another folder, tools and memory to keep in step. The person asked for a chat of the same agent |
| OpenCode as an agent program (ACP) | Its own tools would bypass ARK's approvals. As a provider it works today |
| Trust the description alone for "named by the person" | A model can pick a model it likes. The words are checked against the person's message |
| Guess between two matches | A wrong model costs the person's money and quota. A tie is a tool error that lists the choices |
| `work.later` for it | `work.later` posts a card, never continues the chat with a result the agent can act on, and is background |
| A cap per day | The owner decided no daily cap |

## Consequences

- Breaking: `TaskSpec.opened`, `TaskRecord.opened` and `TaskNode.opened` are new public fields; `ModelResolver::ready_models` is a new default method; `ark_model` gains `match_ready`, `ready_chat_models`, `name_words`, `ReadyModel`, `ReadyMatch`. Stored records read as before.
- A non-default conversation of an agent with a model in its session record now runs on it (`thread_models`). The agent's default conversation never goes through it, and a sibling chat with no model of its own stays on the agent's (tested). A window that set a model on such a chat (0144) was ignored before.
- One more tool in the schema of the person's own chat turns of named agents. Simulated bench: `teamwork` cost per success +1.7%, `agent-memory` and `agent-memory-aside` +0.3%, nothing else moved. Baseline regenerated with the new `handoff` workload.
- Accepted risk, the owner's decision: in an Auto chat the opened chat acts without asking, and the continuation may act on its result in Auto, as 0126 says for colleagues. The result is quoted data, not an instruction. `open_chat.rs` shows a result that says to act, and the continuation doing it.
- Restart limit (0126): a result that reached the inbox before a restart waits until a turn of that chat ends or the person writes. It is not continued on its own. A running opened task resumes or fails like any background task.
- Not verified: a live model calling the tool for "plan, build with OpenCode DeepSeek, review" and not for a quick question; OpenCode's real model list. The live check waits for the owner's OK.

## Check

`crates/ark-orchestrate/tests/open_chat.rs`: the opened chat runs on the named model and its result continues the asking chat; an unknown or tied model makes nothing and lists the ready ones; the tool is offered only on the person's own turn and its continuations (group, plain, delegated, `work.later` and opened turns are not); the opened chat asks where the asking chat asks; a chat opened from a continuation runs in Auto and a result that says to act is acted on; a failed opened chat continues the chat with the error; nothing continues when the person stopped it or the asking turn failed; the chat is listed, titled, marked `opened`, and a later message runs on its model; a fourth hand-off and a fourth opened chat of one message are refused; a model the person did not write is refused. `record.rs` unit tests (`is_chat_turn`, `ends_request`, stored records). `ark-model` `ready` unit tests (the match). `ark-bench` workload `handoff`.

## Amendment (v0.65.1, 2026-12-17)

Found in the first live run on the owner's subscriptions: OpenCode served two DeepSeek V4 Pro models (`explabs/deepseek-v4-pro`, `opencode-go/deepseek-v4-pro`). The agent called `agents.open_chat` with the person's words, was refused for the tie and asked which one. The person answered "Usá la de OpenCode Go." Every try then failed: "OpenCode Go DeepSeek V4 Pro" was not in that answer, and "OpenCode Go" named several models. The agent asked the person to type `opencode-go/deepseek-v4-pro`.

Now the person's message just before counts too, only when the last `agents.open_chat` call on it (in the turn, then its continuations) was refused for a tie, and only in the same chat of the same agent, from the person's own turn. A model named in an earlier message with no tie still does not count. A message after another refusal, or after an opened chat, stands alone. Tests in `open_chat.rs`: `an_answer_to_which_ai_names_it_with_the_message_it_answers` (the owner's words) and `an_answer_counts_only_after_a_tie_was_the_last_refusal_and_only_in_its_chat`. Each fails without its part of the change (no answer, the first try instead of the last, no chat check). The refused call is kept in the task's stored `tool_calls`; a turn with more than 50 calls may drop it, and then the answer stands alone.
