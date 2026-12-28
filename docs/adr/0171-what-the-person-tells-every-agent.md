# ADR 0171: What the person tells every agent

Status: accepted (2026-12-28). Extends ADR 0116, 0139 and 0170.

## Context

An agent keeps the role its person gives it (ADR 0116). A direction for all of them ("ask who
will use it before you build it") had to be repeated to each agent, and again to each new one.

## Decision

| Point | Decision |
|---|---|
| One text | `ark_runtime::instructions`: one record in the store, at most 4000 characters, written in Settings, Agents. No text changes nothing in any prompt |
| Where it goes | After an agent's own instructions in the system prompt, for every agent, helper and ARK itself. The agent's own role wins where the two disagree |
| Cache | The text is part of the stable system prompt. It changes only when the person changes it, so a provider's prefix cache is written again once per change |
| Who writes it | The person, in a window (`instructions_set`), on any of their computers. No tool writes it |
| Every computer | `instructions_share` crosses to linked and joined computers, both ways. The newest text wins by the time it was written; a new text is always later than the one it replaces, so a clock that runs ahead cannot hold an old text. Two texts written on computers that did not see each other are ordered by their clocks |
| A computer that is away | It hears the text when it answers again, with the listing of its agents |
| An older ARK | It does not know the call and keeps its own agents as they were |

## Consequences

A computer that joined the team can change the text for all agents. It can already make agents
and give them instructions (ADR 0170), so this opens nothing new. Up to about 1000 tokens are
added to each request while a text is set.
