# 0187. ARK chooses an agent's model

Status: accepted, 2026-12-30. Amends 0158.

## Context
A person with several providers picks a model for each agent by hand. ARK already lists what is
ready (0142, 0144) and runs a chain of models that falls back (0158). It ships no price table.

## Decision
1. An agent's stored model can be `auto` (people read "ARK chooses"). It is opt-in: agents keep
   today's default.
2. A pure function (`ark_model::pick`) turns the agent's kind of work (`plan`, `build`,
   `review`, `simple`, `audit`), its limits (`never`, `only`), the person's rules and the ready
   catalog into an ordinary chain.
3. The person's rules are their data, one stored record: models in order for each kind of work,
   words never to pick, and providers that may be paid per use. `agents.prefer` changes it and
   keeps the one before, so it can be undone. ARK names no model itself: with no rule, the
   default among subscriptions and local models. The simple models are also what other work goes
   on with at a limit. A model that is not ready or not allowed gives way to the next one.
4. ARK never moves work by itself to something billed per use, nor picks Fable, a second account
   or a lent sign-in. A model counts as covered only when ARK knows it is (`Backend::covered`, the
   one place that answers): Claude signed in at claude.ai, Codex signed in with ChatGPT, the
   OpenCode Go plan, a model on this computer. All else, unknown too, is billed per use and the
   model picker says so. It is taken only when picked by hand, or named in the preferences (a
   model, or its provider as allowed to be paid). Where a plan is signed in, ARK does not pass
   `ANTHROPIC_API_KEY` to Claude Code or `CODEX_API_KEY` to Codex: both would bill it instead. A sign-in that cannot be checked counts
   as a plan there. A Claude gateway (`ANTHROPIC_AUTH_TOKEN`, or an `ANTHROPIC_BASE_URL` other
   than Anthropic's) is not a plan and counts as billed per use; even there ARK withholds the key from a claude.ai
   sign-in. Changing the rules (`agents.prefer`) always asks the person, in Auto too.
   `ARK_MODEL_FALLBACK` is the person's own list (ADR 0158): after a model picked by hand it is
   followed as written; "ARK chooses" holds it to the same limits as the rest.
   The order has a place for a second account, after the preferred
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
   preferred one. A limit that stops a reply after its text was shown is tried again at once when
   another model is ready.
9. A limit that is only near (90%) does not move work: the reset may be minutes away.
10. A model fixed by hand or the default model also goes on with another ready model when its
    provider reaches its usage limit: the chosen model stays first, then the tail `pick` gives
    under the person's rules, so the same limits hold (no second account, no lent sign-in, and
    never billed per use unless the person allowed it). A limit wait stored before a restart
    tries again at once. With every model at its limit, work waits for the earliest reset. A
    safety block never moves.

## Not yet
The row in the model picker, the model named in the answer's menu, and an effort per kind of
work.

## Not chosen
A routing service; a price table; reading the kind of work from words in one language.
