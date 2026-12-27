# ARK docs

One file per subject. Start at `ARCHITECTURE.md`. Why a boundary was chosen: `adr/`.
Proposals and iteration notes that no longer describe the code live in `archive/`.

| Read | When you |
|---|---|
| [`ARCHITECTURE.md`](ARCHITECTURE.md) | need the layers, the crates (graph generated from `Cargo.toml`), one turn, context |
| [`EXTENSION.md`](EXTENSION.md) | build an app on ARK: tools, profiles, distillers, capabilities |
| [`FLOWS.md`](FLOWS.md) | follow a chat turn, an approval, a hand-off, a schedule run or the page-runtime link through the code |
| [`EXTENDING.md`](EXTENDING.md) | add a tool, a model provider, a protocol op, a page view or a state, with the checks |
| [`ORCHESTRATION.md`](ORCHESTRATION.md) | work on agents, tasks, delegation, scheduling, the graph |
| [`UI.md`](UI.md) | work on the window or browser page (`ark-ui`, `web/`) |
| [`CLI.md`](CLI.md) | work on the terminal shell (`ark-cli`) |
| [`REMOTE.md`](REMOTE.md) | run a runtime elsewhere and reach it |
| [`OPERATOR.md`](OPERATOR.md) | let another agent program set up and run a team |
| [`MOBILE.md`](MOBILE.md) | work on the phone protocol (`client/v1`) |
| [`MEMORY.md`](MEMORY.md) | work on project memory |
| [`PROVIDER_ACCOUNTS.md`](PROVIDER_ACCOUNTS.md) | add or change model accounts |
| [`GOOGLE.md`](GOOGLE.md) | work on Google sign-in, Mail, Calendar |
| [`PLUGINS.md`](PLUGINS.md), [`SKILL_PACKAGES.md`](SKILL_PACKAGES.md) | work on plugins or skills |
| [`ADVANCED_ARTIFACTS.md`](ADVANCED_ARTIFACTS.md), [`DATA.md`](DATA.md), [`CALENDAR.md`](CALENDAR.md) | work on files, data work, calendar files |
| [`AUTOMATIONS.md`](AUTOMATIONS.md), [`AUTOMATION_EXECUTION.md`](AUTOMATION_EXECUTION.md), [`AUTOMATION_WEBHOOKS.md`](AUTOMATION_WEBHOOKS.md) | touch the automation system (no page uses it since v0.36.0; planned for removal, board card `clean-s1`) |
| [`WORK_ADMISSION.md`](WORK_ADMISSION.md) | change how submitted work is stored before it runs |
| [`BENCH.md`](BENCH.md) | measure a change (`ark-bench`) |
| [`OPERATIONS.md`](OPERATIONS.md) | run ARK: store, logs, limits |
| [`RELEASING.md`](RELEASING.md) | release ARK or move a consumer's pin |

`scripts/ci.sh` checks that the crate graph and table in `ARCHITECTURE.md` match the code
(`scripts/docs-crates.mjs --check`).
