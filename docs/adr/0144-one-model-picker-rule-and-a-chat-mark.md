# 0144. One model picker rule and a chat mark in the catalog

Status: Accepted. Date: 2026-11-28.

## Context

Two pickers chose models by different rules. ARK's page opened a page of levels when a model had
levels, so the model applied only after a level was picked; Desktop's picker applied the model
on click (dogfood 2026-11-28, finding 4). Both found chat models with a `/embed/i` match on the
id, and Ollama's plain ids had no picker data at all (architecture audit step 5).

## Decision

| Part | Rule |
|---|---|
| Click | A click on a model applies it with its default level. The level is an optional second step behind a chevron on the row. ARK's page (`composer.js`) and Desktop's picker follow this one rule |
| Chat mark | `ModelOption.chat`: the catalog marks each model a person can chat with (`is_chat_model`: not an embedding model). Pickers and the phone's model list offer only those |
| Options for every backend | A backend that lists only ids (Ollama, named endpoints) gets one option per id, named without Ollama's `:latest`. `models` stays for older clients |
| Older runtimes | The page reads `chat` when present, else falls back to the name match (`chatOptions`), for a window on an older runtime |

Desktop keeps its own picker (accounts, usage, sign-in live there) and reads the same mark.

## Rejected

| Option | Why not |
|---|---|
| Desktop draws ARK's picker | Its accounts, usage limits and sign-in steps would have to move into ARK's page first |
| A `kind` per model (chat, embedding, image) | Only one distinction is used today |

## Check

`ark-ui/tests/web/work-state.test.mjs` "clicking a model with levels applies it, and only chat
models are offered" (fails before: the level page opened, a model marked not for chat was
offered). `ark-model` `option_tests`. Desktop `ui/tests/model-default.webkit.test.mjs`.

## Amendment 2026-12-15: an agent chat's own model is honoured

`thread_models` resolves the conversation's own model when `SessionRecord.model` is set, else the agent's. Agent chats ignored the field before. An agent opens a chat on the model the person names with it (0152).
