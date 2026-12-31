# 0187. ARK chooses an agent's model

Status: accepted, 2026-12-30. Amends 0158.

## Context
A person with several providers picks a model for each agent by hand. ARK already lists what is
ready (0142, 0144) and runs a chain of models that falls back (0158). It ships no price table.

## Decision
1. An agent's stored model can be `auto` (people read "ARK chooses"). It is opt-in: agents keep
   today's default.
2. A pure function (`ark_model::pick`) turns the agent's kind of work (`plan`, `build`, `simple`,
   `security`), its limits (`never`, `only`) and the ready catalog into an ordinary chain.
3. Plan tries Claude Opus, Build tries Claude Sonnet, Simple and Security try DeepSeek V4.1
   Flash on the OpenCode Go plan (through the OpenCode program). A model that is not ready or not
   allowed gives way to the next one: the default among subscriptions and local models. No kind
   of work goes straight to that default.
4. ARK never picks by itself a pay-per-use API, Fable, a second account or a lent sign-in. A model
   picked by hand always wins. The order has a place for a second account, after the preferred
   models and before other providers, and it is empty: OpenAI's and OpenCode's terms forbid using
   one to get round a limit, and for Claude the owner has not decided.
5. Limits hold for every link of the chain, including those from `ARK_MODEL_FALLBACK`. When
   nothing ready fits, the work is refused and says so.
6. In every chain, a safety block ends the call. It is recognised by the provider's words, so one
   worded otherwise is not caught.
7. An older spec loads unchanged. A place that cannot choose (a plain chat) refuses `auto` with a
   plain message.
8. The chain ends with one model of every other ready subscription or local provider. An account
   at its usage limit is skipped until it resets, and work waits only when every model is at its
   limit. Work that moved stays with its model until its task ends; the next task starts with the
   preferred one. A limit that stops a reply after its text was shown is tried again in a minute
   when another model is ready.
9. A limit that is only near (90%) does not move work: the reset may be minutes away.

## Not yet
The row in the model picker, the model named in the answer's menu, the person's rules, and an
effort per kind of work.

## Not chosen
A routing service; a price table; reading the kind of work from words in one language.
