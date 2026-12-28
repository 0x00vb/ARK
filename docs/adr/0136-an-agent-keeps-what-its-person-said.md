# 0136. An agent keeps what its person said

Status: Accepted. Date: 2026-11-28. Amends 0079 (project memory is reviewed and project scoped)
and 0116 (`role.set` reads `text` too).

## Context

The owner (2026-11-28): "agents with memory"; "no need for details showing what it remembers,
we should notice by the agents not forgetting". A fact told in one chat reached a later chat
only if the model looked it up (`conversations.search`, 0110) or rewrote its role
(`role.set`). `ark-bench` `agent-memory`: simulated 0 of 1; live Haiku 2 of 3, each through
`role.set`, 2 calls each, the first with `text` instead of `instructions`.

## Decision

| Part | Decision |
|---|---|
| What | Sentences of the person's own message that state something lasting: "remember", "from now on", "I prefer", "call me", "my X is/wants/uses", "always"/"never" at the start or after a person as subject, and the Spanish forms. Not questions; not sentences with secret words (password, passwd, passwort, contraseña, PIN, token, key, login, credentials, passport, OTP, 2FA, seed or recovery phrase, card or account number, cuenta bancaria, mot de passe...), a code with 4 or more digits, a run of 6 or more digits, a link, code or a quote; scrubbed; 15 to 300 characters, at most 3 a message, none from a message over 4000 characters, with a code fence or over 12 lines (pasted material). Code decides; no model call on the turn. Each kept sentence is also a 0166 signal |
| Whose words | Only the person's own chat turn with the agent (`own_chat_turn`), as it ends, whether it succeeded, failed or was stopped (the person said it either way). Never a brief, a colleague's result, a group turn, a tool result |
| Where | Project memory (0079) in the agent's own project (`AgentRecord.scope`), topic `person-said-<hash>`, source the person's chat, so active as a `remember` command's is. This amends 0079's "no raw-chat classifier": the person's own words are their review. Each agent has its own project, so colleagues do not see it; the agent's scheduled runs do |
| Loaded | Every task of that agent, newest 8 first, before word-matched corrections, inside 0079's cap (1000 tokens or 1/8 of the budget), under its own line: their words, the current message wins. Counted in `ContextReport.memory` |
| Same subject | A sentence's subject is its topic: "my" and every word up to its verb ("my favorite color is"), a preference verb and the first word it is about that is not a plain adjective ("prefer reports"), or the name ("my name is", "call me Sam", not "call me tomorrow"). A newer sentence on it replaces the older (0079's replacement, checked and written in one store transaction; a concurrent turn that wrote first makes it read again once). A sentence with no subject stands alone |
| Forget | "Forget that" (or "please forget ...", "olvidá eso") at the start of a sentence, not in pasted material, forgets the latest kept sentence, or every one that shares a word with what follows. A forgotten sentence said again is kept again. `/memory` lists them by their words, `forget id` removes one. No new UI. It runs when the turn starts and says what it forgot (0166). |
| Bounds | 32 kept per agent, the oldest forgotten. They do not offer `memory.suggest` |
| Not twice | A turn whose `role.set` succeeded keeps nothing as memory: the role holds it (`role.set` asks to merge earlier text, so a later call keeps it). Other lasting sentences of that one message are not kept either. Measured: with both, Haiku named the manager in 1 of 6 runs (see Measured) |
| `role.set` | Accepts `text` as its instructions (the live model's first try in 3 of 3) |

## Measured

Live Haiku, `agent-memory` (n=6 each, `../../../board/evidence/teamwork-20261128/README.md`): see
the evidence README, section "Ablation".

## Rejected

| Option | Why not |
|---|---|
| A distill model call per turn | A call per message; code catches the measured cases |
| Keep them pending for review | The owner asked for no memory UI; nothing would ever load |
| Word-match them like corrections | "Draft the report for my manager" shares no word with "Rosa Vidal wants three bullets" |

## Consequences

- About 60 to 120 tokens on every request of an agent that was told something.
- A sentence like "I prefer we stop here" is kept; the person can forget it. A preference's subject is one word, so "I prefer reports in Spanish" replaces "I prefer
  reports in English", and "I prefer email" and "I prefer email at night" share one.
- Copies stay in traces and stored turns, as for any message (0079).

## Check

`crates/ark-runtime/tests/project_memory.rs` (sentences, secrets, questions, pasted text, caps,
order, `offered`); `crates/ark-orchestrate/tests/teamwork.rs`
`the_agent_keeps_what_the_person_said_for_its_other_chats_and_only_that`. `ark-bench`
`agent-memory`.
