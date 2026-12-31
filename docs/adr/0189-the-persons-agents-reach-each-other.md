# 0189. The person's agents reach each other from the start

Status: Accepted. Date: 2026-12-31. Amends 0117 and 0130 (who an agent may reach).

## Context

Every New agent form saved `delegates_to: []` (the page, the phone, ARK Desktop, `/agent new`).
A lead could not hand work to the agent made next to it, the refusal showed only inside Steps,
and the answer under it said the work was done.

## Decision

| Part | Decision |
|---|---|
| Rule | An agent the person makes with no list of its own gets `delegates_to: ["*"]`: every agent of the project, also ones made later. A list somebody wrote stays. No new field: `*` already means this, and the canvas already edits it |
| Who makes | The page (`create_chat_agent`), the phone (`create_once`), the chat's `agents.create` without `contacts`, and `spawn_for_person` (ARK Desktop, `/agent new`) |
| Who does not change | `Orchestrator::spawn` (library apps), agents an outside program made (ADR 0163), agents an agent or a group made, schedule agents, edits of an existing agent |
| Older agents | Once per project, an empty list becomes `*` on the person's top-level agents. Skipped whole when one of the person's agents already has a list: there an empty one may have been meant |
| Permission | None added. Handed work runs under the receiver's setting and asks when the sender's turn asks (ADR 0175). Work from an outside program stays marked and asks (ADR 0163) |
| Refusal | A hand-off that did not happen (`agents.delegate`, `agents.start`) says `<name> did not get the work: <objective>`. The chat shows that line outside Steps (`Activity::notice`); the model is told not to report it done |

## Consequences

- `*` also reaches agents a program or another agent made in the project.
- Scheduled, delegated and group work of these agents reaches the others too. ADR 0130 kept that
  narrow; the owner asked for agents that work together without setup.
- A list emptied by hand (every line removed on the canvas) looked like a list never written. In a
  project where it was the only list ever written, the one-time step opens it.

## Not covered

A colleague that got the work and then failed is reported to the model in the result, with no line
of its own in the chat.
