# Extending ARK

Steps to add one thing, with exact paths (under `crates/`). Each section ends with the checks.
To build a whole app on ARK (profile, builder, front-end), read [`EXTENSION.md`](EXTENSION.md).
Where a flow runs today: [`FLOWS.md`](FLOWS.md). Which crate owns what: `AGENTS.md`, "Where
things go". A change that crosses a boundary needs an ADR in `docs/adr/`.

Before any of these: `scripts/ci.sh` is the full gate, run it once when the change is stable.
Run the focused command while editing.

## Add a tool

A tool is an `Adapter`: a namespace, its actions, a risk tier.

1. Write `impl Adapter` (`ark-tools/src/lib.rs:Adapter`): `name`, `actions` (one `ActionDescriptor` per
   action, JSON Schema input, `RiskTier` from `ark-core/src/action.rs`), `run`. Examples:
   `ark-files/src/tool.rs`, `ark-proc/src/tool.rs`, `examples/minimal-agent/src/main.rs`.
2. Pick the risk: `Read` and `Observe` run unasked. Anything that writes, spends or touches a
   remote system is `Mutate` and goes through flow B in [`FLOWS.md`](FLOWS.md).
3. Keep output small. Return big data as an artifact and a short JSON summary.
4. Register it:
   - An app: `Ark::builder().tool(Arc::new(MyTool))` (`ark-sdk/src/lib.rs:tool`).
   - A tool that changes between turns: a `ToolSource` (`ark-tools/src/lib.rs:ToolSource`), `source(..)`.
   - A capability ARK ships: a crate like `ark-files`, wired in `ark-sdk/src/lib.rs:build`
     (`engine.register(..)` and `profile.distillers.push(..)`).
5. Optional: a `Distiller` (`ark-runtime/src/distill.rs`) so the model sees a short card, not the
   output.
6. Optional: words for the person, in `ark-interact`: implement `ToolLabeler`
   (`ark-interact/src/labels.rs`) for the activity line, the result line and the approval line.
   Register with `App::labeler`. Both front-ends then say the same thing.
7. Test with `MockProvider` (`ark-model/src/mock.rs`) scripting a call to your action. A domain
   name never goes in `ark-core`, `ark-runtime` or `ark-orchestrate`.

Checks: `cargo test -p ark-tools -p ark-runtime -p <your crate>`, `cargo test -p ark-ui --test neutral`.

## Add a model provider

First ask whether it speaks the OpenAI chat API. If it does, no code: `endpoints::register`
(`ark-model/src/endpoints.rs`), or `ARK_ENDPOINTS=name=url` with `<NAME>_API_KEY`.

Otherwise:

1. New file `ark-model/src/<name>.rs` with `impl Provider` (`ark-model/src/lib.rs:Provider`):
   `complete`, and `complete_streaming` if the API streams. Set `context_window` when known (the
   request budget is a quarter of it). Return `ProviderError`, not strings.
2. `mod <name>;` and `pub use` in `ark-model/src/lib.rs`.
3. Add the arm for its name in `ark-model/src/lib.rs:build_one` (this is what `name:model` reaches).
4. Add the name to `PROVIDERS` in `ark-model/src/catalog.rs`, and list its backend and models in
   `catalog::catalog` so the picker shows it (`Backend`, `BackendKind`).
5. A key: read it with `ark-model/src/keys.rs:api_key`; never from the runtime crates.
6. Tests against a local fake server, like `ark-model/tests/endpoints.rs`. No live call without
   the owner's OK.

Checks: `cargo test -p ark-model`, `cargo clippy -p ark-model --all-targets -- -D warnings`.
A change to how requests are laid out needs the bench: [`BENCH.md`](BENCH.md).

## Add a protocol op (external clients, `client/v1`)

The wire contract is additive. A new field, event or operation is a minor bump. A removal or a
meaning change is a new major and needs an ADR. Background: [`MOBILE.md`](MOBILE.md) section 6.

1. Types: add the input or snapshot struct with `wire!` in `ark-protocol/src/lib.rs` and add it as a
   field of `ProtocolSchema` in the same file. Bounds (lengths, sizes) go in the schema.
2. Regenerate the schema and the Swift module:
   `cargo run --quiet -p ark-protocol --example generate -- crates/ark-protocol`.
   It writes `ark-protocol/schema/v1/protocol.schema.json` and `ark-protocol/generated/ARKProtocol.swift`.
3. Golden fixture: a file in `ark-protocol/fixtures/v1/` and a test in `ark-protocol/src/lib.rs`
   that decodes it and round-trips (copy `agent_fixtures_decode_and_round_trip`).
4. Bump `CURRENT_MINOR` in `ark-protocol/src/lib.rs` and `latestMinor` in
   `ark-protocol/fixtures/v1/bootstrap.json` (`bootstrap_fixture_is_stable` fails otherwise).
5. A mutation (a change the client sends):
   - validate it in `ark-ui/src/host.rs:apply_client_mutation`; ops that manage existing things go in
     `ark-ui/src/host/client_ops.rs` (`is_client_op`, `valid_client_op`, `apply_client_op`);
   - it must call the function the page calls; the client holds no logic of its own.
   A read: a new arm in `ark-ui/src/serve.rs:handle`, under `/client/v1/`.
6. Words and states the client shows come from `ark-interact`, computed on the runtime and sent.
7. Docs: the list in `docs/MOBILE.md`, `CHANGELOG.md` `[Unreleased]`.
8. The phone repo pins a released tag and regenerates its Swift from it. Release first, then
   the consumer ([`RELEASING.md`](RELEASING.md)).

Checks: `scripts/protocol.sh` (this is the CI step "generated protocol contract": it fails when
the committed schema or Swift differs from the Rust types), `cargo test -p ark-protocol -p ark-ui --test serve`.

## Add a page view

The page is plain ES modules under `ark-ui/web/`, no build step. Every file is embedded by
`ark-ui/build.rs`. API and rules: [`UI.md`](UI.md), "The page extension API". Look and
behavior rules: `../AGENTS.md` section 5 (UI and UX).

1. New module `ark-ui/web/js/<name>.js` exporting `register<Name>(ark, deps)` that calls
   `ark.view({ id, title, icon, nav, when, render(el, params) })`. Example: `ark-ui/web/js/plan.js:registerPlan`.
2. Import it and call it in `ark-ui/web/js/app.js`, next to `registerPlan`. Pass what it needs in
   `deps` (`transport.call`, the store); the module imports no global.
3. Data: ask the runtime with `transport.call(method, params)`. A new method is an arm in
   `ark-ui/src/host.rs:own_call`, which calls `ark-interact`. No model of the work lives in the page.
4. Row meaning (working, ended, needs you) comes from `viewOf(row)` in `ark-ui/web/js/state.js`.
5. Style with tokens in `ark-ui/web/app.css`. Check light and dark and a narrow window.
6. Tests:
   - Pure logic: `ark-ui/tests/web/<name>.test.mjs`, then add it to a `node --test` line in
     `scripts/ci.sh` (page tests step).
   - Real page: a scenario in `ark-ui/tests/page.rs`.
7. Develop with `ARK_UI_WEB=crates/ark-ui/web` and reload the browser.

Checks: `node --experimental-vm-modules --test crates/ark-ui/tests/web/<name>.test.mjs`, then
`ARK_UI_PAGE_TESTS=1 cargo test -p ark-ui --test page` (needs Node and Playwright, see `UI.md`
"Developing the page"). A screenshot of the real window for any visible change.

## Add a state

Rule: words come from the runtime. The page keeps no state tables.
`ark-interact/src/state_view.rs` is the one place a state becomes a word, a tone and flags. A
front-end reads `view` on the row and never compares state names.

1. Add the variant to the state enum (`TaskState`, `AgentState`, `ScheduleState`,
   `GeneralWorkState` in `ark-orchestrate`, or `State` in `ark-interact/src/work.rs`).
2. Add its arm in the matching function of `ark-interact/src/state_view.rs`. The `match` is
   exhaustive, so the compiler lists every miss. Choose:
   - `word`: plain words the person reads, no runtime terms;
   - `tone` (`Tone` in `ark-interact/src/report.rs`);
   - flags: `.asks()` (needs the person), `.ends()` (final), `.works()` (running), `.held()` (not live).
3. If the calendar should place it differently: `calendar` and `task_calendar` in the same file.
4. A new kind of row: serialize `"view": state_view::<fn>(state)` where the row is built
   (`ark-ui/src/host.rs:board_json`, `ark-interact/src/orchestration.rs:schedule_view`,
   `ark-interact/src/work.rs`). Do not send `live`; it is skipped on purpose.
5. Page: read `viewOf(row)` (`ark-ui/web/js/state.js`). Never write `row.state === "..."`.
6. Tests: the row test `a_board_row_carries_the_view_the_page_reads_and_not_the_runtimes_own_flag`
   in `ark-ui/src/host.rs` (copy it for a new row), and `ark-ui/tests/web/state.test.mjs` for the page.

Checks: `cargo test -p ark-interact -p ark-orchestrate -p ark-ui`, and
`node --experimental-vm-modules --test crates/ark-ui/tests/web/state.test.mjs`.
