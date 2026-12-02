# 0148. A work root for hosted runtimes, and no runtime credentials in child processes

Status: Accepted. Date: 2026-12-02. Amends 0124 (an agent's folder stays inside the root).

## Context

On a Mac a person chooses each project's folder. On a hosted runtime reached from a browser
nobody can: a remote page has no folder picker. Projects there had no folder, so Files had
nothing to list and the Terminal refused ("choose a folder for this project first"). A folder
set by hand could point anywhere the runtime could read.

The Terminal and the programs an agent starts also inherit the runtime's environment. On a hosted runtime the
environment holds the model credit key (`ARK_API_KEY`) and the key that decrypts saved keys
(`ARK_SECRETS_KEY`). `env` in a Terminal listed them.

## Decision

| Part | Decision |
|---|---|
| Work root | `Engine::set_work_root(dir)` (once; `dir` made if absent, stored canonical, shared by every engine made from it). `ArkUi::work_root(dir)` sets it when the host opens. Without it nothing changes |
| Containment | The engine owns it. `set_workspace` refuses a path whose canonical form is not inside the root (`Path::starts_with` on components, after symlinks and `..`). `workspace_dir` checks the stored path again at use: a top-level project with one outside is given the default (logged); an agent with one outside gets the same plain refusal. The error text is `Choose a folder inside <root>.` |
| Default folder | A top-level project without a folder gets `<root>/<ark_os::fs::clean_name(name)>`, made and stored canonical. When another project already has that folder (compared by what the disk says, so `Test` and `test` are one on a case-insensitive disk) or the folder has files in it, `-` and the first 8 characters of the project id are appended. A new project never adopts the files a deleted project left. The root itself is never a project folder. `clean_name` turns `/`, `\` and control characters into `-` and an empty or `..` name into `untitled`, so a name cannot leave the root. The check runs on the canonical result as well |
| When | `ArkUi::open` gives every top-level project its folder at start. `Engine::create_project` gives one at once. A project made by `project.create` from a client or by an upload gets it there (an upload's files are moved into it). `Engine::ensure_workspace(project)` does it for one project and returns the folder. `project_terminal_open` calls it instead of refusing when a root is set |
| Locking | Giving a default folder and `set_workspace` take one lock, so a person's choice is never overwritten by a default. An upload keeps its reserved folder (and the lock) until its project is stored; if storing fails the files are moved back and a failed move back is reported with the first error |
| Orphans | A project that is neither top-level nor has a parent record, or is not stored, works in `<root>/.unowned/<id>`, never outside the root |
| Agents | A child project keeps inheriting its parent's folder. An agent's own folder (`agent_folder`) goes through `set_workspace`, so the same rule confines it |
| Runtime credentials | `ark_os::process` holds the rule. A child process never sees `ARK_SECRETS_KEY`, any `ARK_ACCOUNT_*`, or the key variable of a model endpoint: those named in `ARK_ENDPOINTS`, read from the environment at each call, and those an app registers, which `ark_model::endpoints::register` passes to `ark_os::process::hold_credential`. ark-os cannot depend on ark-model, so the name rule (`endpoint_key_var`, `<NAME>_API_KEY`) lives in ark-os and `Endpoint::key_var` uses it |
| Where it applies | `scrub_runtime_credentials(&mut Command)`, `runtime_credential_vars()` and `without_runtime_credentials(env)`. `ark_os::process::std_command` and `command` apply it, so every program ARK starts through them (model CLIs, MCP servers, ssh, the browser, `ark_tools::subprocess`) never inherits; a caller that wants a name in the child sets it with `.env` afterwards. Also applied at: the Terminal shell and `open_program` when it does not clear the environment; the login shell ark-proc asks for the person's environment and its fallback to ARK's own; `login_path`; the system opener; `git ls-files` in `ark-ui::copy`. Not applied, with the reason: `lsof`, `ps`, `id` (they run no user code and are asked nothing of the environment), `ark-proc` commands (their environment is the scrubbed login environment, or a `Shell::fixed` one an app gave explicitly), tests `ark-exec` builds an explicit environment (`sandbox::base_env`) and `ark-acp` clears it and copies back `BASE_ENV` and the entry's own names: neither inherits, and a test of each says so |
| Only runtime credentials | A person's own `OPENAI_API_KEY` or `PATH` stays, unless the person made that variable an endpoint's key. Nothing else in the environment is removed |

## Consequences

| Effect | Detail |
|---|---|
| Hygiene, not a sandbox | A shell can still read files under the root's parent and anything else the runtime user can read. The container is the boundary on a hosted runtime. A per-agent process sandbox is not part of this |
| Mac | No work root, so no folder change. Only the credential names above leave a child's environment |
| Existing projects | Projects without a folder get one at the next start. A project whose stored folder is outside the root silently moves to its default folder at its next use (logged, no message to the person). Its agents then see an empty folder; the old files stay where they were |
| A stray folder | `add_project` with a chosen folder makes the project first, so on a runtime with a root an empty default folder can appear beside the chosen one |
| Public API | `Engine::{set_work_root, work_root, ensure_workspace, reserve_folder}`, `ReservedFolder`, `ArkUi::work_root`, `Interaction::reload_project`, `ark_os::process::{endpoint_key_var, hold_credential, runtime_credential_vars, scrub_runtime_credentials, without_runtime_credentials}`. Additive, no breaking change |

## Check

`crates/ark-runtime/tests/work_root.rs`, `crates/ark-ui/tests/work_root.rs`, the `credentials`
tests of `ark-os` (`process`), `ark-proc` (`shell`), `ark-tools` (`subprocess`), `ark-ui`
(`terminal`), `ark-model` (`endpoints`), `ark-acp` (`a_worker_inherits_no_name…`) and
`ark-exec/tests/run.rs` (`a_run_does_not_see_the_runtimes_credentials`).
