# 0190. A chat has its own copy of the folder while another works there

Date: 2026-12-31. Status: accepted. Amends ADR 0036 (a copy per task was left for later) and
ADR 0052 (an agent's folder).

## Context

Every agent of a project works in the project's folder. Two agents asked at once in one git
repository used one checkout: the second one's branch was cut on top of the first one's commit.

## Decision

- When work starts in a git repository where other work is under way, of another agent or of
  another chat of the same one, its chat gets a git worktree of its own, on a new branch
  `ark/<agent>` cut from the default branch. Work alone happens in the person's folder.
- The copy belongs to the chat, not to the agent or the task: the next message of that chat finds
  the work there, and a new chat is new work. Work handed on, over any number of agents, runs in
  the copy of the chat the person asked in. A run that goes on after a restart stays where it was.
- A chat whose work in the person's folder is not in the default branch yet (a commit, or a file
  it wrote and did not commit) stays in that folder, also when others are at work there. When git
  cannot say, it stays.
- The copy is at `<store>/copies/<scope>.<hash of the chat and the person's folder>`, or in
  `.copies` of the work root. That it exists is the state. There is no record of it: branch, diff and "merged" are
  asked of git each time.
- The engine of a run is bound to its folder: there `Engine::workspace_dir` answers the copy, so
  tools, files, terminals, the program's folder and the permission checks follow it and reach
  nothing wider. Outside a run `Engine::chat_dir` answers the folder of a chat, and
  `Engine::home_dir` the person's.
- An agent's first chat is made before its first run, to name the copy. For the schedule tools it
  still counts as a chat with no record yet, as before.
- Bringing the work computes the merge first (`git merge-tree`) and moves the person's branch with
  `git merge --ff-only`. It takes the `seen` of what the person looked at (both commits, the
  person's branch, the agent's files) and is refused when any of it changed since. One Bring runs
  at a time in a repository, held by a file lock that git holds too.
- `--ff-only` is not all or nothing: git writes file by file, and a full disk or a filter stops it
  halfway. So before git starts, `refs/worktree/ark-bringing` names the target and
  `ark-bringing-from` the commit the person is on. If the person is still on that commit, ARK puts the files back: and git stops while ARK is running,
  ARK at once removes the new files git wrote and restores the others from that commit. Only files
  that were checked as clean are touched. After a crash or a restart ARK writes nothing: who changed
  a file since cannot be told. It names the files still as the Bring left them, and no new Bring
  starts there until they are put back or the person moves their branch.
- The copy's branch moves only after the person's did: a refused Bring moves no branch.
- Bringing is refused, in one sentence, whenever the state is not plain. The table below has the
  cases. ARK does not try to handle them.
- A copy goes by itself when nothing runs in it, nothing in it is unsaved or unfinished, and its
  commits are in the default branch, here or at the remote. The person's branch and HEAD do not
  count: they can be the agent's own commit for a moment. When in doubt it stays, also in a repository that keeps no reflog. A copy that stays
  costs disk, a lost commit costs trust.
- The branch ARK made for it (`branch.<name>.arkcopy` in the repository's settings) goes too, only
  through `git branch -d`, which refuses one that is checked out anywhere or not merged.
- A copy is made and removed under another name (`.making`, `.going`), so one that is there is
  whole. A folder that exists is never written into: a repository cloned again at the same path
  gets the next name.
- The copy's `.git` file must lead to the person's repository and be known there. Else git is not
  run in it.
- `agent_folder` answers `copy` when asked and takes `bring`. It is not a new operation, so an
  older computer answers without the field and the line does not show.

- A branch ARK made and the person renamed is still deleted once it is merged: no commit is lost.
- A tracked file the person deletes counts as possible work of an earlier chat there, which then
  shares the folder instead of getting a copy.
- Asked to run again, work that only a command wrote can get a copy without that file.

## When nothing is brought

| State | Who settles it |
|---|---|
| Both changed the same lines | The agent: "Ask <agent>" writes the request |
| The agent stopped in a merge, rebase, cherry-pick, revert, bisect or stash pop | The agent |
| A repository inside the copy: git would bring only its name | The agent |
| The person's file is not committed, is ignored, or was edited after git was told not to look at it | The person |
| The person's folder is in a merge or the like, or has no branch checked out | The person |
| An agent works on either side | Wait |
| Files of a Bring that was cut could not be put back | The person, then look again |

## Where there is no copy

| Folder | What happens |
|---|---|
| Not in git, no commit yet, not tracked | Shared, and the agent is told another one works there |
| Holds other repositories, at any depth, or more than 100,000 folders | Shared and told: a copy would not have them |
| The store is inside the repository | Shared and told: the copies would be files of it |
| Submodules | A copy. They are empty until the agent fetches them |
| No branch checked out | A copy. Bringing asks the person to check one out |

## Consequences

- Files git ignores (`.env`, `node_modules`) are not in a copy. The agent is told. Files the
  message names or attaches are copied in. Tracked changes the person has not committed are not:
  the agent is told.
- A branch merged by squash is not seen as merged: its copy stays. So does one brought into a branch
  that is not the default, until that one is merged, and every copy of a repository with no
  `origin/HEAD`, `main` or `master`.
- Commits the agent dropped itself (amend, reset, rebase) keep the copy on disk while its reflog
  holds them; once git expires it, they go with the copy. Ones it made on no branch
  and left keep it.
- When the person commits after a crash that cut a Bring, ARK leaves the files as they are.
- A git killed with the computer leaves its own lock files (`index.lock`). ARK names the files and
  does not delete the lock: the refusal names it.
- The copy of a deleted chat stays on the disk, with its work, and the next message gets a new
  chat. Nothing in ARK lists the old copy yet.
- A tracked file that only a command changed, and that the person edited afterwards, no longer
  shows as the chat's work: the chat can then get a copy without it. The file stays where it is.
- An agent moved to another folder leaves its copy of the old one on the disk; it is found again
  when the agent goes back.
- The person's own turns with ARK, outside an agent's chat, are not counted as work in the folder.
