# 0190. An agent has its own copy of the folder while another works there

Date: 2026-12-31. Status: accepted. Amends ADR 0036 (a copy per task was left for later) and
ADR 0052 (an agent's folder).

## Context

Every agent of a project works in the project's folder. Two agents asked at once in one git
repository used one checkout: the second one's branch was cut on top of the first one's commit.

## Decision

- When work starts in a git repository where another agent's work is under way, its agent gets a
  git worktree of its own, on a new branch `ark/<agent>` cut from the default branch. One agent
  alone works in the person's folder.
- The copy belongs to the agent, not to the task: its next message finds the work there. Work an
  agent hands on runs where the first agent works. A run that goes on after a restart stays where
  it was.
- The copy is at `<store>/copies/<scope>.<hash of the person's folder>`, or in `.copies` of the
  work root. That it exists is the state. There is no record of it: branch, diff and "merged" are
  asked of git each time.
- `Engine::workspace_dir` answers the copy, so tools, files, terminals, the program's folder and
  the permission checks follow it and reach nothing wider. `Engine::home_dir` is the person's
  folder.
- Bringing the work computes the merge first (`git merge-tree`) and moves the person's branch with
  `git merge --ff-only`: all of it or nothing. It takes the `seen` of what the person looked at,
  and is refused when a side changed since, on a conflict, over a file the person has not
  committed or git ignores, with no branch checked out, or while an agent works on either side.
- A copy goes by itself when nothing runs in it, no file in it is unsaved, and its commits are in
  the default branch or the person's branch. Else it stays. Its branch goes with it only when ARK
  made it (`branch.<name>.arkcopy` in the repository's settings).
- The copy's `.git` file must lead to the person's repository and be known there. Else git is not
  run in it.
- `agent_folder` answers `copy` when asked and takes `bring`. It is not a new operation, so an
  older computer answers without the field and the line does not show.

## Where there is no copy

| Folder | What happens |
|---|---|
| Not in git, no commit yet, not tracked | Shared, and the agent is told another one works there |
| Holds other repositories | Shared and told: a copy would not have them |
| Submodules | A copy. They are empty until the agent fetches them |
| No branch checked out | A copy. Bringing asks the person to check one out |

## Consequences

- Files git ignores (`.env`, `node_modules`) are not in a copy. The agent is told. Files the
  message names or attaches are copied in. Tracked changes the person has not committed are not:
  the agent is told.
- A branch merged by squash is not seen as merged: its copy stays.
- Two chats of one agent at once share its folder.
- An agent moved to another folder leaves its copy of the old one on the disk; it is found again
  when the agent goes back.
- The person's own turns with ARK, outside an agent's chat, are not counted as work in the folder.
