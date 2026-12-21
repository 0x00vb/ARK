# 0159. A job is a task with declared outputs

Status: Accepted. Date: 2026-12-21. Builds on 0154, 0158.

## Context

An external client started a headless run over synchronous SSH. SSH dropped at 540 s and the run died with its process. Another run ended "ok" having written 0 files, and was reported as success. Today:

| Fact | Where |
|---|---|
| `-p` keeps its process to the end and makes no `TaskRecord` | `ark-cli/src/headless.rs` |
| `submit_task`, `task` and `cancel_task` already run, read and stop a persisted task that outlives its client | `ark-ui/src/host.rs`, `ark-orchestrate/src/orchestrator.rs` |
| A task has no way to say which files it must leave | `TaskSpec` |
| A run that ends on its step limit is `Done` with `ran_out`; each client works out why a task ended from `state`, `error`, `ran_out` and `looped` | `record.rs` |
| The model that answered (0158) is only in events and in `-p` metrics | `HarnessEvent::ModelCall` |
| The files a run wrote are only in `--events` | `ToolResult.files` |

## Decision

A job is a `TaskRecord`. There is no new store, binary or read path.

| Topic | Rule |
|---|---|
| Start, read, stop | `submit_task`, `task`, `cancel_task`. `ark job start`, `get [--wait]` and `cancel` call them on a runtime served with `--connect` (an `https://` address or `unix:/path`). `-p` keeps its meaning and its exit codes; `-p --connect unix:/path` works too |
| `TaskSpec.expect` | Up to 32 relative paths or simple globs (`*`, `?`, `**` as a whole segment). Refused at admission: empty, absolute, with `..` or an empty segment (`out/`, `a//b`), or leaving the project folder (also through a link, with `ark_files::inside`) |
| The check | In `finish()`, on every run that closes `Done` (and on a run stopped by a limit), before `TaskFinished`. Each pattern is looked up on disk by a walk bounded to the project folder: no link is followed, at most 32 levels and 50 000 entries. When a limit cuts the walk, the `missing` error says so, since the file may be beyond it. The walk looks at a path (`lstat`) and then lists it, so a link swapped in between can show that a path exists and its mtime outside the project, never its content. A file counts when it is a regular file, not empty, and its mtime is at or after the start of the task, or of the first run of its chain (`previous_run`) |
| A file that is there before | Does not count. A file another writer (the person, another run) leaves in that time counts: the check cannot tell writers apart |
| Missing | The run is `Failed` with `expected output missing: <patterns>` and `missing: [...]`. A run that already failed on a limit keeps `budget exceeded: ...` and gains `missing`. Nothing ends "ok" with a declared file absent |
| Continuation (0154) | A schedule's run that is `Failed` with `missing` and progress continues, as one that exceeded a budget does, and is not counted as a failure while it continues. A continuation that does not start counts as one when it hits the limit of 3 or its admission is refused. A schedule the person paused or stopped does not count: that is their choice |
| `TaskRecord.used_model` | The model of the last `ModelCall` with role `reason`: with a chain (0158), the one that answered |
| `TaskRecord.written` | The paths of `ToolResult.files`, without repeats, at most 200 |
| `TaskRecord::end()` | Derived, `null` while the task is not final, returned by `task` as `end`. Precedence: `cancelled`, `incomplete` (has `missing`), `budget` (`budget exceeded:` error), `failed`, `looped`, `ran_out`, `completed`. Waiting for approval is not an end: `end` is `null` and `waiting_on` says why |
| `submit_task` | Accepts `expect` and `budget` outside the chat-turn path. With no `budget` the job has `Budget::unattended()`, as a scheduled run does (`Budget::resolve`: the task's, else the agent's, else that); any budget is cut to the 0154 ceilings. The chat-turn path (`request_id`) is unchanged and takes neither, and a hub or a joined computer is refused a task that sets either |
| `ark job get --wait` exit | 0 `completed`, 2 `incomplete`, `ran_out` or `looped`, 1 `failed` or `budget`, 130 `cancelled`, 3 the job waits for an approval or a question (the task is printed with `waiting`), 124 `--timeout` passed (the job keeps running) |
| `-p --json` | Adds `ran_out`, `written`, `used_model`. Its exit codes do not change |
| Persistence | New record fields are `#[serde(default)]`. An older binary ignores them and loses them if it rewrites the record |

## Alternatives

| Option | Why not |
|---|---|
| A jobs store and a `job` daemon | A second place to read state, to recover after a restart and to keep in step with tasks |
| Make `-p --connect` start a job | It already means one chat turn of the person; its callers would change |
| `-p --expect` | A local `-p` has no record to hold `missing`; the SSH case is solved by a job |
| `Done` with a warning when a file is missing | The exact case that was reported as success |
| Routes for jobs in `client/v1` | No consumer on the phone |
| Compare a snapshot of the folder before and after | Costs a walk at the start and does not tell a rewrite of the same bytes from a pre-existing file; mtime does |

## Consequences

- A job ends `Failed` when a declared file is missing. A schedule whose run does that and cannot continue counts a failure, and pauses after three.
- A file that a slow writer leaves during a job counts: the check proves a file appeared, not who wrote it.
- `TaskRecord` and `TaskSpec` gain public fields: a `Breaking` entry in the changelog for code that builds them with a struct literal.
- `ark job` needs a runtime served with `--serve`; without `--connect` it says so.
- The `task` call carries `end`; clients stop deriving it.
