# Core 0.92.0: a fixed or default model also goes on with another model at a usage limit (2027-01-02)

| Item | State |
|---|---|
| Latest tag | v0.92.0 (2027-01-02), over v0.91.0 |
| Asked | The owner: automatic switching must work when a provider reaches its limit, even without ARK chooses |
| Change | `CHANGELOG.md` 0.92.0, ADR 0187 amendment |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release commit |
| Limits | A named provider an app registered keeps its one model; a stored wait tries again after a restart; every model at its limit still waits for the earliest reset |
| Not verified | A live usage limit of a subscription, a live model |

# Core 0.91.0: agents go on when an AI plan reaches its limit, plan usage, a copy of the folder per chat (2027-01-01)

| Item | State |
|---|---|
| Latest tag | v0.91.0 (2027-01-01), over v0.90.0 |
| Asked | The owner: agents stop when Claude reaches its limit; ship the automatic switch now |
| Change | `CHANGELOG.md` 0.91.0, ADR 0187 amendment, ADR 0190, protocol 1.19 |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release commit |
| Limits | Only agents on "ARK chooses" switch by themselves; a fixed model waits and offers "Use another model"; no second account; nothing moves to a billed key; two chats in several git repositories stay shared |
| Not verified | A real usage limit of a subscription, a live model, an iPhone on protocol 1.19, a real server deploy |

# A chat has its own copy of the folder while another works there (branch `agent-worktrees`, for 0.91) (2026-12-31)

| Item | State |
|---|---|
| Asked | Two agents at once in one git repository must not step on each other |
| Change | ADR 0190, `CHANGELOG.md` `[Unreleased]`. A copy belongs to a chat (`own_copy::Whose`); plan `../board/evidence/nothing-loose-20261231/PLAN.md`, section 2 |
| Checks | `crates/ark-runtime/tests/own_copy.rs`, `crates/ark-orchestrate/tests/own_copy.rs`, `crates/ark-ui/tests/web/agent-copy.test.mjs`. Three reviews failed; the fourth passed (`../board/evidence/copy-per-chat-20261231/REVIEW-4.md`). The merge options fix came after it |
| Limits | Folders with several repositories stay shared; turns with ARK outside an agent's chat are not counted; a branch merged by squash keeps its copy; the copy of a deleted chat stays on disk; no tickets, Accept or Discard; no iPhone screen |
| Not verified | A live model, Desktop's own window, a linked computer, a very large repository |

# Core 0.90.0: one sign-in of an AI serves all your computers, an agent says what it does, work goes on after a restart (2026-12-31)

| Item | State |
|---|---|
| Latest tag | v0.90.0 (2026-12-31), over v0.89.1 |
| Asked | The owner: one login for every machine, see the agent talk while it works, messages that never go away, no run left hanging |
| Change | `CHANGELOG.md` 0.90.0, ADR 0131 amended, protocol 1.18 |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release commit; three independent security reviews of the shared sign-in; bench baseline made again (+3.8% tokens, +6.3% cost per task in the simulated runs, from the instruction to say what it does and its reminder) |
| Limits | The first command often has no purpose, so its row stays general; the phone does not list the plain chats of other computers yet; a reload of a very long chat settles in about 1.4 s |
| Not verified | A real iPhone on protocol 1.18, a real usage limit of a subscription, models other than Claude |

# Core 0.89.1: a row of Now opens its work with the ticket and what the agent says, a question closes alone, tasks of every computer on the phone (2026-12-30)

| Item | State |
|---|---|
| Latest tag | v0.89.1 (2026-12-30), over v0.89.0: it builds with Rust 1.90 again |
| Asked | The owner: see from Now what an agent does and says, every work on the board, a codebase that stays simple |
| Change | `CHANGELOG.md` 0.89.1 and 0.89.0, ADR 0188, protocol 1.17 |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release commit |
| Limits | Agents on Claude Code or Codex do not comment on their task yet; the Social plugin does not publish by itself; a process cut between starting ARK and recording it has no owner |
| Not verified | A live model that comments on its task, two real computers, a real iPhone on protocol 1.17 |

# Core 0.88.0: a phone reads and changes tasks, who needs you comes first, files with keys stay home (2026-12-30)

| Item | State |
|---|---|
| Latest tag | v0.88.0 (2026-12-30), over v0.87.0 |
| Asked | The owner: keep releasing what is ready, everything like localhost, the same on every client |
| Change | `CHANGELOG.md` 0.88.0 |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release commit |
| Limits | Tasks of linked computers are not on the phone yet; on a computer so slow that its AI programs take over 8 seconds to answer, moving an agent waits and tries again before it says why not; a crash between a hand-over and its receipt can start a second run |
| Not verified | A real iPhone on protocol 1.16, two real computers, a live model |

# Core 0.87.0: an agent splits its work, more work at once, and no agent refuses another's commands (2026-12-30)

| Item | State |
|---|---|
| Latest tag | v0.87.0 (2026-12-30), over v0.86.0 |
| Asked | The owner: several agents looked hung, because 8 commands were the limit for the whole app |
| Change | `CHANGELOG.md` 0.87.0 |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release commit |
| Limits | One slow account can hold every place, so the others queue; simulated runs cost 3.7% more, since every agent can split its task |
| Not verified | A live model that splits its task, 4 tasks with a browser on a computer with 1 GB |

# Core 0.86.0: agents take fewer steps, and a failed step says what to do next (2026-12-30)

| Item | State |
|---|---|
| Latest tag | v0.86.0 (2026-12-30), over v0.85.0 |
| Asked | The owner: agents that work well and do not run without end |
| Change | `CHANGELOG.md` 0.86.0 |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release commit |
| Limits | The benchmark has fixed replies, so it shows cost and not fewer steps |
| Not verified | Fewer steps on real tasks (measured from the store after a day), a live model |

# Core 0.85.0: agents kept on a chosen computer, steps in plain words (2026-12-30)

| Item | State |
|---|---|
| Latest tag | v0.85.0 (2026-12-30), over v0.84.0 |
| Asked | The owner: agents that go on when this computer is off, no runtime words, less reading of the same files |
| Change | ADR 0050 and 0114 amendments (2026-12-30), protocol 1.13, `CHANGELOG.md` 0.85.0 |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release commit |
| Limits | Settings does not say which agents stay and why (board da04ec47) |
| Not verified | Two real computers, a live model, steps and cost of the longer sessions on real tasks |

# Core 0.84.0: a simpler task panel, agents do several tasks at once, one project at a time in the sidebar (2026-12-30)

| Item | State |
|---|---|
| Latest tag | v0.84.0 (2026-12-30), over v0.83.0 |
| Asked | The owner: no limit errors, whole titles, a description, icons, a panel like Linear; agents that work instead of waiting |
| Change | ADR 0134 and 0172 amendments (2026-12-30), `CHANGELOG.md` 0.84.0 |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release commit |
| Limits | A schedule has no description of its own. The iPhone app shows titles and descriptions as before (board a609a118) |
| Not verified | Two real computers, a live model |

# Core 0.83.0: a message to a working agent on another computer is its next task (2026-12-30)

| Item | State |
|---|---|
| Latest tag | v0.83.0 (2026-12-30), over v0.82.0 |
| Asked | The owner: work on ARK Cloud and on another computer feels like this one |
| Change | ADR 0147 amendment (2026-12-29), `CHANGELOG.md` 0.83.0 |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release commit |
| Limits | The words do not join the work in progress on the other computer: they are its next task |
| Not verified | A real Desktop against ARK Cloud, two real computers, a live model |

# Core 0.82.0: Now says what each agent did, HTML designs, Plugins and Skills as one screen (2026-12-29)

| Item | State |
|---|---|
| Latest tag | v0.82.0 (2026-12-29), over v0.81.0 |
| Asked | The owner: Plugins, Skills, Studio and POS clean with clear main actions, Studio kept in the sidebar and drawing HTML; Now says what the agents did without losing it once read |
| Change | ADR 0182 (an HTML file is drawn in a frame that reaches nothing), ADR 0183 (what was done stays until it is cleared), `CHANGELOG.md` 0.82.0 |
| Plans | `../board/evidence/studio-screens-20261229/PLAN.md`, `../board/evidence/now-20261229/PLAN.md` |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release commit |
| Limits | A page that uses WebRTC is not cut off by the preview's policy. Failed work on another computer opens its chat; Try again is only for this one. The person's own turns are never marked new in Now |
| Not verified | The native window by hand, a real phone, two real computers, a live model |
| Next | iPhone: HTML designs (card 4aad0d93), what each agent did (card 1d908008) |

# Core 0.81.0: one permission per agent, commands in its chat, its steps while it works (2026-12-29)

| Item | State |
|---|---|
| Latest tag | v0.81.0 (2026-12-29), over v0.80.0 |
| Asked | The owner: one permission and not three, commands that work, real output while an agent runs, times in minutes and hours, one Details tab, a board item opens the chat that has it, notifications with the agent's name and picture |
| Change | ADR 0181 and `CHANGELOG.md` 0.81.0 (Breaking lines there) |
| Reviews | qa (haiku): fail (no picture in notifications), done; the second review of that part: fail (a lock file of Desktop, a picture deleted before it is read, missing tests), done. `ci.sh` runs every page test file now: nine were not in its list |
| Walk | Desktop debug build, empty store, a stand-in model: steps while it runs, Auto asks nothing, Ask first asks, `/new`, one tab, light, dark, 390 px. It found the command list over the message box and the news card over menus, both fixed with tests |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release commit |
| Not verified | A real notification with the picture, a real phone, two real computers, a live model |
| Next | Plugins and Studio screens (0.82.0, another session), then the home computer (card ce75efa1) |

# Interface fixes from the audit (branch `polish`) (2026-12-29)

| Item | State |
|---|---|
| Where | Branch `polish` here and in ark-desktop, on top of the one permission change. Not pushed or tagged |
| Change | Rows of `../board/evidence/one-permission-20261229/UI-AUDIT.md`; `CHANGELOG.md` `[Unreleased]`. New `pick.js` (the shared list), `ask.js` (the shared question), `ark.empty` |
| Not verified | `tests/page.rs` scenarios (not built), a real phone, Desktop's own window |
| Left | Rows 3, 10, 11, 14 (beyond `.dk-empty`), 18, spacing. Native selects stay in the 3D viewer. "The operation is insecure." not reproduced |

# Core 0.80.0: an agent set to Auto stops asking at once (2026-12-29)

| Item | State |
|---|---|
| Tag | v0.80.0 (2026-12-29), over v0.79.0 |
| Found | The owner: agents set to Auto went on asking. A run kept the mode it started with, and a submission kept a copy of the agent's setting |
| Change | ADR 0163: the setting is read when work starts and while it waits. `ApprovalRequest::person_only` (Breaking): what only the person allows still asks |
| Reviews | qa (haiku): fail (a Vault sign-in would have run without a question), fixed with a test |
| Limit | A run that started in Auto goes on after the agent is set to Ask first |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release commit |
| Next | One permission per agent (branch `perm`), page fixes (branch `flow`) |

# Core 0.79.0: moving an agent, photos and a calendar in plugins, bots in Auto (2026-12-29)

| Item | State |
|---|---|
| Latest tag | v0.79.0 (2026-12-29), over v0.78.0 |
| Moving | ADR 0114 amendment: an agent takes its schedules, memory and notes, and arrives asleep. Six reviews; `ark-ui` `places/moving.rs` cuts every write and call of a move |
| Plugins | ADR 0173 and 0174 amendments: a file field holds up to 10 files, a plugin shows a row's files and a month. Reviewed twice, no blocker; four small fixes after |
| Auto | ADR 0163, 0117, 0123 and 0175 amendments: the person's Auto holds whoever sent the work, a chat's Ask first holds for an agent in Auto, an agent passes on only what its turn has. Reviewed twice; the first failed it (2 blockers), the second passed, its two should-fix done with tests |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release commit |
| Not verified | Two real computers, a real phone, the iPhone app with a moved agent, a live model, Windows |
| Limits | After a restart, group work that waited asks. An agent made from ARK's own main chat asks. Work started in another project asks (ADR 0175) |
| Next | The home computer (card ce75efa1), slices 4 to 6 of plugins, then an ARK agent makes the Social plugin |

# Core 0.78.0: a program's work always asks (ADR 0163) (2026-12-29)

| Item | State |
|---|---|
| Tag | v0.78.0 (2026-12-29), over v0.77.0 |
| Found | Reading the design of plugins: a change by the person made a program's timed task again without its mark, so an agent that acts alone ran it unasked. Shown by a test that fails without the fix |
| Change | `WorkItem::outside`, one place that marks (`outside_as_its_item`), a program cannot be called `user`, `you`, `person` or `chat` |
| Checks | Two rounds of an independent review: the first failed it, the second passed; its two should-fix done after it. `scripts/ci.sh` with the page tests |
| Not verified | A real Claude Code or Codex setting the work |
| Next | Moving agents (branch `move`); files and calendar in plugins (branch `plugins2`) |

# Core 0.77.0: the Vault (ADR 0179) (2026-12-29)

| Item | State |
|---|---|
| Tag | v0.77.0 (2026-12-29), over v0.76.2 |
| Change | `ark_connect::vault`, `vault.ask` and its card, Settings, Vault; `browser.sign_in` types a kept login on its own site, asks the person first, and holds the login after any ending but `signed in` |
| Checks | Three independent security reviews (`../board/evidence/vault-social-20261228/`), the last one with no blocker left, and `scripts/ci.sh` with the page tests |
| Limits | ADR 0179, "What the Vault does not protect from". A signed-in page that still shows a password field is held. A site that shows no password field after a failed sign-in reads as signed in: a schedule more than 10 minutes apart goes on trying |
| Not verified | A real site, a live model, the real keychain, a real phone |
| Next | Tokens (plan condition 2) |

# Core 0.76.2: a project's heading acts on all its agents (2026-12-29)

| Item | State |
|---|---|
| Tag | v0.76.2 (2026-12-29), over v0.76.1. Page code only |
| Change | `where: "team"` actions in the sidebar heading and the project menu; Desktop sets Ask first or Auto there |
| Not verified | A real computer that is away; a physical phone |

# Core 0.76.1: a new person writes at once (2026-12-29)

| Item | State |
|---|---|
| Tag | v0.76.1 (2026-12-29), over v0.76.0. Page code only |
| Change | With no agent: a question and the message box (`first.js`); a pasted picture reaches the box in every chat |
| Not verified | The signed-in web app with every computer away; a real phone; a live model |

# Core 0.76.0: a rail beside the list, one line for changed files, plugins anyone's agent can change (2026-12-29)

| Item | State |
|---|---|
| Tag | v0.76.0 (2026-12-29), over v0.75.0 |
| Asked | The owner (2026-12-29): double sidebar, bots by project, a bot's chats only while they matter, Send always there, no file cards, POS that is easy and any agent can change |
| Change | ADR 0180 (rail), 0034 amended (`ark.diff`, Restore compares first), 0174 amended (tabs, changed versions), `names_a_file` in the harness |
| Found by ARK's own agents | A task was done with no call made (cto, codex, one step) |
| Not verified | Two real computers, a live model changing a plugin, Windows, a printer |
| Next, not in this tag | Vault (branch `vault`), moving agents with their schedules (branch `home`) |

# POS frame: tabs in a plugin, changed versions, one Plugins list (2026-12-29)

| Item | State |
|---|---|
| Where | Branch `pos`, worktree `ark-pos`, not merged, not tagged. Desktop's half is its branch `pos` |
| Change | ADR 0174 amendment: a plugin's lists are tabs of its page, `from` for a changed one, `as: tiles`, `step`, `new`; Plugins is one list, installed first |
| Tests | `ark-core`, `ark-store`, `ark-orchestrate` 700 pass; page scenarios 78 of 78; clippy, hygiene. Node: `browser-route`, `transport-*` and `icons-family` fail the same without this branch |
| Not verified | A live model changing a plugin, the Desktop window, a real phone, a real printer |
| Pictures | `../board/evidence/pos-20261229/` |

# Core 0.75.0: another computer reads like this one, Plan in the side pane (2026-12-28)

| Item | State |
|---|---|
| Tag | v0.75.0 (2026-12-28), over v0.74.0 |
| Asked | The owner (2026-12-28): any computer feels like localhost with no labels; Plan showed one schedule's runs as many tasks, opened a card in the list, and the check was off centre |
| Change | ADR 0178. `side.js` (one item in the side pane, for Plan and Notes), `PlanStore.once()`, `tailnet::read` and `turn_on`, `work_follows` ends a task a schedule made for one run |
| Cause of the repeats | Each run makes its own task; a failed or stopped run left it `doing` with `blocked` for good |
| Not verified | Two real computers; Turn on Tailscale on a computer where it is off |

# Core 0.74.0: sections, plugins, agents that manage agents, updates and a browser of its own (2026-12-28)

| Item | State |
|---|---|
| Tag | v0.74.0 (2026-12-28), over v0.73.0. The owner's mandate of 2026-12-28: finish every piece, then one release |
| Change | The sections below, down to "Core 0.73.0". `CHANGELOG.md` 0.74.0 has the breaking changes |
| Gate before the version | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on 734e107d: all checks passed in 417 s. Rust 2642 of 2642 (15 skipped), node 75 of 75, WebKit 462 of 463 (1 skipped), page walks 81 of 81, simulated bench. Three rounds before it were red: browser tests that found this Mac's Chrome, and tests that reported a call the browser cuts at a reload. Logs `../board/evidence/auto-update-20261228/combined-ci*.log` |
| Live, Haiku | Selling screens made on request 0 of 3 before the guide fix, 3 of 3 after; another request 3 of 3 (`../board/evidence/product-pass-20261228/live/`). An agent moves another to a new folder: Not now, Allow, Undo, three refused places |
| Known | The Processes panel can report "ResizeObserver loop" on a busy machine (card 76850499). `example.js` can write twice when a write takes over 5 s and the person presses again (fix ready, waits for live runs). After an Undo of a move an agent may still name the old folder (card 67198d36) |
| Not verified | Plugins and the window on a real Windows PC; an automatic restart into a newer version; two real computers on this version; a real printer |
| Needs | Every linked computer and ARK Cloud on this version |
| Next | Desktop 0.38.0 pins this tag |

# What the combined gate found before v0.74.0 (2026-12-28)

| Item | State |
|---|---|
| Where | Tree `ark-combined`: slice D, automatic updates, the browser, charts and the plugin choice fix, on main as 734e107d. Logs `../board/evidence/auto-update-20261228/combined-ci*.log` |
| Round 1, 2c5bc9d4 | 4 browser tests found this Mac's Chrome: `find_browser` looks in /Applications when the variable names no file. `BrowserService::installed_at(path)` (a9090815): tests say where the installed browser is, no test sets an environment variable. Passed here (Chrome) and on the other MacBook (none) |
| Rounds 2 and 3 | A page walk or a WebKit file fails when the test reloads or leaves the page while a call is in flight. WebKit reports the cut fetch as an error of the page, even when the promise is caught, and a test's server sees "aborted". The product is not at fault. A change to the page that held calls at `beforeunload` was dropped: a save on a timer could wait and never be sent. The tests now drop only that error, only while the test itself navigates (`page.mjs`, `upload-drafts.test.mjs`). Each filter has three checks: dropped during a reload; fails with no reload; fails with the filter off. Two walks, 96 runs twelve at once: 7 of 96 failed before, 0 of 96 after |
| Also | The image walk dropped before its chat had loaded ("This chat has no resource location", 1 of 96): it waits for the chat now. Playwright splits WebKit's text at the colon of "http:", so the filter reads the first line of the stack |
| Round 4, 734e107d | All checks passed, 417 s. No product code changed after a9090815 |
| Known, old | The Processes panel reports "ResizeObserver loop" under load: 4 of 60 runs, fifteen at once, on 734e107d. `processes.js` is unchanged since 0.73.0. Fix on branch `procpane` (c7c13dc7), the pattern of 9a956f37, not pushed: its run after waits for WebKit (card 76850499) |

# What an agent is told to make a screen that works (2026-12-28)

| Item | State |
|---|---|
| Found | Live, Haiku, an empty store each run, on 54cc21fc: 0 of 3 selling screens could sell. Two read an event's `value` as a bare string and stopped at the first letter of a search; one had a list without `press`. 1 of 3 answers said a saved list did not exist: it looked only in files |
| Change | `plugin_guide/guide.md` and `example.js` (a search and a row that is chosen), the line of `sections` in the index |
| Live after | The screens used in a trial and for real, rows read back: selling 3 of 3, a customer's payment 3 of 3, lending 1 of 1. A list already saved is found 3 of 3 (one also wrote a file nobody asked for); a request for a file makes a file 3 of 3. `../board/evidence/product-pass-20261228/live/` |
| Tests | ark-orchestrate all, clippy; page scenarios `plugin-offer` and `plugin-lists` in Chromium. No test holds what a model writes: only live runs show it |
| Bench | Simulated: success the same, +0.1% context, baseline regenerated |
| Not verified | Other models, a longer screen, the full gate |

# An agent lowers the person's agents on another computer, slice D (ADR 0175) (2026-12-28)

| Item | State |
|---|---|
| Plan | `../board/evidence/agent-manages-agents-20261228/PLAN-D.md`. Branch `handed-d`, worktree `ark-handed-d`, on top of slice C |
| Change | `agents.permissions` also puts the chats of an agent this runtime placed on a linked computer from Auto to Ask first: `Lowering` in the seam, `lower_agents` resource operation (single-use 128-bit id kept as `agent_change_seen`, 60 s clock window, Auto to Ask first only), `agent_change` flag in `hello`, `Links::rehello`, dimmed reasons, the line without Undo. Hub: `crosses` is false |
| Tests | MacBook, 2026-12-28: `places` 67 pass, 1 known fail (`resources_keep_the_opening_chat_location_after_the_window_moves`, that machine); `hub` 41, `ark-ui` lib 152, `ark-orchestrate` and `ark-interact` all pass; clippy `-D warnings` clean. 5 mutations each fail their test (seen id, clock, `to: Manual`, `mode() == Auto`, hub `crosses`) |
| Live fixes (2) | A bare name of an agent in another project answers with `"name in project"` (`elsewhere_hint`, `tools.rs`); Ask first and Auto are the only words for acting alone, with a second card row for scheduled work and work from other agents; the folder refusal lists its rules. Page test edited, not run |
| Review fixes (QA, 2026-12-28) | Replay id lowercase hex only (`lower.rs`). A failed call or an unreadable answer is `NotKnown` ("may not have changed"); the far side answers each chat by title, keeps `done.chats`, and a chat it cannot read no longer ends the operation; the line names the chats that changed and those that did not. Undo sits before the far sentence. The merged chats row names up to three chats, else "In its chats (n chats)". `Acts` is `auto` and `manual` (`alone` and `ask` still read; a protocol input, not stored). `agents.move` may make a new last folder at Allow (`team::folder_or_new`, rules read again at Allow, card note "New folder", Undo leaves it) |
| Review tests | MacBook: `ark-orchestrate` 497, `ark-core` and `ark-interact` with it 698 in all, `ark-ui` lib 158, `orchestration` 38, `hub` 41, `places` 69 of 70 (the known one); clippy `-D warnings` clean on the four crates. Each fix fails its test when reverted: id case, `NotKnown`, chats in the answer, unreadable chat, merged title, Undo of two rows, enum words, no folder made, no re-check at Allow, no rules for a new folder, no parent resolve |
| Not verified | A chat that fails to write on the far side (only an unreadable agent is tested). Not now at a real card for a new folder (the read makes nothing; tested at the host) |

# Automatic updates that restart only when quiet (ADR 0054 amendment) (2026-12-28)

| Item | State |
|---|---|
| Plan | `../board/evidence/auto-update-20261228/PLAN.md`. Branch `autoupdate`, worktree `ark-autoupdate`, on main 97ba2808. In v0.74.0 |
| Change | `ark-orchestrate/src/gate.rs` (`Admission`, a flag and a count), `enter()` in `Orchestrator::start`, the reflect spawn, `start_turn_with`, `apply_client_mutation` and `lend_begin`. `ark-ui/src/host/quiet.rs` (`Host::blocker`, `restart_when_quiet`, `person_input`, `hold`). `updates.rs`: the stored bool, the 6 h check, the 15 s watcher, a pure `decide`. Four Tauri commands (`ark_update_auto`, `ark_update_set_auto`, `ark_update_input`, `ark_update_hold`). Page: `ark.updates.auto/setAuto/input/hold`, the switch in Settings, General |
| Decisions | Only a Terminal with a program in front blocks (the PTY's foreground group is not the shell's, or a program terminal that has not ended); an idle shell does not, and its scrollback is lost on an automatic restart. A program an agent started or one in a Terminal, or something open in a window (also a hidden one), is named in the notice after 24 h (`Waiting`). `Status::Ready` carries `auto` and `waiting_on`. Tasks waiting in `Queued` do not count (a restart recovers them); a refused submit stores no task. A queued message refused by the gate stays queued. The phone gets `503 mutation_unavailable` with `retryAfterSeconds` 5, which ark-ios already retries. `hold()` is taken once, in `web/js/hold.js` |
| Not done | Linux restart not run. A real signed update through a release build (dogfood). A refused drain leaves a queued message waiting until the next turn end or relaunch (the window where the gate is closed and the restart is then called off lasts microseconds) |
| Open | Desktop's notice words (`ark-desktop` branch `autoupdate`) after the pin of the release that carries this |

# ARK fetches its own browser when a computer has none (ADR 0177) (2026-12-28)

| Item | State |
|---|---|
| Where | In v0.74.0. Plan `../board/evidence/browser-get-20261228/PLAN.md` (sections after 13 win) |
| Change | `ark_browser::get`: one `Getter` per process, one pure `GetState::apply`, pinned Chrome for Testing (159.0.8154.112, four platforms, `get/pins.rs` written by `scripts/browser-pins.mjs`). Every process holds a shared lock on `<copy>/in-use` for the copies it may run, and cleaning removes an old copy only when it takes that lock exclusive. Pinned sha256 before unpacking, https only, no redirects, resume by range, a lock whose file time is touched on progress, winner check on rename. The pane shows a bar, keeps the typed address, and after 10 minutes with no byte says "Install Chrome on {computer} to use the Browser." An agent's `browser.*` waits up to 10 minutes. `ARK_BROWSER_GET=off` (set by `scripts/ci.sh`) |
| Breaking | `BrowserService::browser()` returns `Option<PathBuf>` and fetches nothing; `Surface::snapshot` returns `Seen`; `open` and `reload` return `Option<Unready>` |
| Tests | Run on the other MacBook (no Chrome): `ark-browser` all, 98 pass (lib 56, `browser` 23, `get` 19; one lib test and the live one ignored); `hub` 40; `ark-ui` lib 152; `places` 63 of 64 (the known `resources_keep_the_opening_chat_location_after_the_window_moves`); clippy `-D warnings` on the workspace, fmt, hygiene, docs-crates. Here: `browser-route.test.mjs` 21, page scenario `browserget` (light, dark, 320 px, keyboard) and `framerefused`, `browserdown`, `visit`, `browserview`, `advanced_file_viewers`. Logs and screenshots `../board/evidence/browser-get-20261228/` |
| Live | `ARK_BROWSER_LIVE_GET=1 cargo test -p ark-browser --test get_live -- --ignored --nocapture` on the MacBook: fetched the real archive from Google, ran `--version` ("Google Chrome for Testing 159.0.8154.112"), opened a page and read its title, in 18 s; its temporary store was deleted |
| Mutations | Each fails the named test: hash check off (`a_wrong_hash_never_unpacks_or_runs_anything`), path and link checks off (`an_entry_or_link_outside_the_folder_is_refused`), a waiter that ignores freshness (`a_frozen_holder_does_not_stop_another_process_from_getting_its_own_copy`), freshness reversed (`two_processes_share_one_download`), the rename winner check off (`two_finished_copies_end_with_one_in_place`), the refused address after the wait (`an_address_that_is_refused_is_refused_before_the_wait_for_a_browser`), cleaning without the `in-use` lock (`a_copy_another_process_may_run_is_kept_and_a_free_one_is_removed`); page: no `waiting` branch, no queue, Back and Reload not held, the getting bar not cleared when the install line comes (the node and page tests) |
| Not verified | Windows (fixtures ran on macOS), `--version` on Linux (the fixture only), the page in Desktop's own window, a second real computer through a link |

# Charts, Excel and the product pass on main, plugins in Chromium (2026-12-28)

| Item | State |
|---|---|
| Where | On main, not tagged: the three sections below, and what their gate found |
| Gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on fdfb1df7, 598 s, every step passed: Rust 2564 of 2564, page scenarios 80 of 80, node 72 of 72, WebKit 458 (1 skipped), release build, simulated bench. Only this file changed after. Five rounds before it failed or were stopped. Log `../board/evidence/sections-20261228/charts/ci.log` |
| Plugins in Chromium | None started there, so none would on Windows: `TEMPORARY`, a constant of its worker, cannot be deleted. The cleaning leaves a constant that is a plain value. The three plugin test files and both plugin scenarios pass in Chromium (`ARK_UI_BROWSER=chromium`) |
| A chat behind its store | A chat opened while an agent works in it stayed empty when the agent ended, and the next answer there could not be stored. `Interaction::catch_up`, when a task ends and before each turn |
| Also found | A menu in the list of notes closed at any news; the head of a list whose first read failed was out of sight; the ResizeObserver error of the Terminal test (card e717e507): 3 of 48 under load before, 0 of 48 after |
| Cost | Simulated bench: success the same, +0.2%, about 40 tokens more a request, from the longer lines that say when a screen is right. Baseline regenerated |
| Reviews | qa (haiku) twice, by reading: the wall change has no blocker; the first version of `catch_up` had one (an answer lost), fixed with a test. Its other two fixes (grants stay, a chat held elsewhere) have no test. The session that builds Desktop read the result: no blocker |
| Not verified | Windows or WebView2 itself, a phone, right to left, the native window, two real computers |
| Known | In Chromium, Escape in the board's owner menu does not give the focus back (card 645ecbb1). `processes` and `computer-picture` fail there on the other MacBook, the cause not looked for |

# What a person met walking every screen (2026-12-28)

| Item | State |
|---|---|
| Where | On main, not tagged. The list of 20: `../board/evidence/product-pass-20261228/README.md`, pictures after in `fixed/` |
| Change | Defects 3, 4, 5, 9, 11, 15, 16, 19 here (page only); 13, 14, 17, 18 in ark-desktop, branch `polish` |
| Tests | One each in `agent-sidebar.test.mjs`; every one fails on the page before. `sections` undoes by key after an import that was discarded. In Chromium on the other MacBook `section-excel`, `section-chart` and `sections` pass; `plugin-lists`, `plugin-offer` and `documents` fail there, the same without this branch |
| Review | qa (haiku), by reading: fail, for pictures it was not given and edge cases. Fixed: a slow list held up the others, the choice moved while rows arrived (both with a test), 60 matches hid the rows, a menu that grows, an empty page in a short window. Not reviewed again |
| Not verified | The native window, a phone, right to left |

# Import from Excel into a section (2026-12-28)

| Item | State |
|---|---|
| Where | On main, not tagged. Plan `../board/evidence/sections-20261228/PLAN-XLSX.md`, ADR 0173 |
| Change | `Cell` keeps the type a file gives; `ark_files::book_tables` reads every row of every sheet; the line with the names is looked for; a Sheet picker; `NoTable`; codes with zeros before them (`Fmt::Padded`); 512 MB at most once unpacked |
| Tests | `section_import` 11, `table` 2, `a_small_file_that_unpacks_to_too_much_is_refused`, `number_formats`, `sections` `a_workbook_comes_in_by_the_type_of_its_cells_and_one_undo_takes_it_back`, page scenario `section-excel` on a workbook written by openpyxl. The page scenarios `section-excel` and `sections` ran in Chromium on the other MacBook (macOS 27, where WebKit hangs). Pictures `../board/evidence/sections-20261228/xlsx/` |
| Not verified | A workbook saved by Excel itself, two real computers, a phone |

# A section as a chart (ADR 0173, amendment) (2026-12-28)

| Item | State |
|---|---|
| Where | On main, not tagged. Plan `../board/evidence/sections-20261228/PLAN-CHARTS.md` |
| Change | `ark_core::section_groups`, `Store::group_rows`, `Search::part`, the op `groups`; `chart.js` (moved out of `sheet.js`, drawn at its real width), `section-chart.js`; `chart` in a plugin's screen |
| Tests | `ark-store` `section_groups` (10,000 rows in 0.18 s, debug build), page scenario `a_section_is_seen_as_a_chart_and_each_mark_opens_its_rows`, `plugin-screen.test.mjs`, `palette.test.mjs` |
| Not built | Candles, heat, 3D, export of the picture, the iPhone, weeks |
| Not verified | A phone, right to left, a computer that answers slowly |

# An agent moves, makes and reaches across projects, slice C (ADR 0175) (2026-12-28)

| Item | State |
|---|---|
| Plan | `../board/evidence/agent-manages-agents-20261228/PLAN.md`. Branch `handed`, worktree `ark-handed` |
| Change | `agents.move` (folder of an agent, Mutate, `person_only`, one card, once a turn, Undo through `agent_change`), `agents.create` with `project` and `folder` (Ask first, never acts alone, no parent), `agents.start` and `agents.message` with `name in project` (work handed on in Ask first, also for an agent that acts alone; a note refused for one that acts alone). Offered and re-checked only on `own_chat_turn()`. Cross-project work keeps a stand-in task in the asking project (`open_stand_in`, as work on another computer), ended by the host with the answer so it comes back to the asking chat once; `project_handoff` records resume it after a restart. Seam: `create_in`, `start_in`, `message_in`. The Ask first rule for handed turns also covers hand-offs from another computer (ADR 0140 amendment) |
| Tests | Run on the other MacBook: `ark-orchestrate` all (lib 152, `agents_reach` 13, `chat_mode` 23), `ark-interact` all, `ark-ui` lib persons tests 6 and `orchestration` 37; clippy `-D warnings` on the workspace. `ark-ui` `places` `resources_keep_the_opening_chat_location_after_the_window_moves` fails there (known, that machine's shell). Mutation: the own-turn check in the cross-project `agents.start` run path replaced by true fails `tools::tests::the_widened_paths_reach_the_app_only_on_the_persons_own_turn_and_are_checked_again_when_run` (the integration direct-call tests do not reach it: the paths are not offered on those turns). Logs in the session scratchpad |
| Live fixes | From the session that builds Desktop (Haiku): Undo line after a reload ("Put back n agents.", `agent_change_state`), Undo reads as a link, `acts_alone` only when true, and a question keeps the keys when its turn is drawn again (`chat-view.js` `settleKeys`: carried in the same draw, a new one in the next frame, never from the reader, a menu or typed text) |
| Gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on 02bd5e6a, 672 s: Rust 2541 of 2541, node 70 of 70, release build, simulated bench +0.0%; WebKit 440 of 441, page scenarios 77 of 78. The two: the Terminal ResizeObserver test (card e717e507) and `a_plugin_works_on_the_persons_lists` (5 of 5 alone; known 2 in 25). After: the focus rule (carry in the same draw, the reader case); `an_agent_chat_shows_one_card_and_the_undo_line_of_a_change` 15 of 15, `chat-reader` 12, `approval-card` 18 (one run 17, then 3 of 3), `chat-view-images` 12. Mutations: no settle fails 5 of 5; taking the keys from the page fails 3 of 3 |
| Reviews | qa (haiku) on the live fixes: fail (the page took the keys from a click on empty space; deleted agents; one unreadable agent hid the others), fixed with tests; recheck fail (the reader, a stale first), fixed; final pass. Not taken: an empty composer gives the keys to the card, as before (the person just sent) |
| Live | The session that builds Desktop, Haiku, two stores, on 59415434: the Auto card, Allow, Undo and Redo, Put back after a reload, Not now, the list pass in both |
| Not verified | A second computer, a restart with `project_handoff` open, `agents.move` live |
| Open | Moving an agent between top projects (no machinery), remote agents (`agent_change` op), the phone's Undo |

# An agent makes a plugin, the person tries it (ADR 0174) (2026-12-28)

| Item | State |
|---|---|
| Where | On main, not tagged. Plan `../board/evidence/sections-20261228/PLAN-AGENT-PLUGINS.md` |
| Change | `plugins.guide` and `plugins.offer` for an agent on the person's own turn; the offer opens from its link; Try on a copy (`Store::try_plugin`), Add, Ask to fix it |
| Tests | `ark-store` `plugins`, `ark-orchestrate` `board` and `agents_list`, `ark-ui` `plugins`. Page scenario `a_plugin_the_chat_offers_is_tried_and_added_by_the_person`: the example of the guide on a real host, light, dark, 390 px, one that fails and its request in the chat |
| Found | The list buttons of a plugin's page were made again at every row that changed, so a press or the focus on one was lost. They stay now, with a check that fails on the version before. `a_plugin_works_on_the_persons_lists` had failed 2 of about 25 runs at such a press; 26 of 26 pass after |
| Cost | Simulated bench: success the same, about 35 tokens more a request where the orchestrator is, +0.1% in all. Baseline regenerated |
| Gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on 6f2b6025, 717 s: Rust 2512 of 2512, page scenarios 78 of 78, node 70 of 70, release build, simulated bench; WebKit 439 of 440. The one expected a white ground under the headings on paper, where this branch leaves none: the test is corrected and passes alone. Only that test and this file changed after |
| Not verified | A live model writing a plugin, Desktop's window, a phone, an agent of another computer |
| Next | The till, then Charts |

# What the live check of slice B found (ADR 0175) (2026-12-28)

| Item | State |
|---|---|
| Found | The session that builds Desktop drove slice B live (Haiku, one run, `../board/evidence/agent-manages-agents-20261228/live-b/`): the rules held; no Undo line in Desktop's agent chat, the card twice (in the turn and the tray), raw names, "manual" for Ask first, a refusal that named a control that does not exist, the third row cut |
| Change | `chatView` gives a stored turn its key before its steps are drawn (the call that feeds the Undo line failed unseen); a result that cannot be drawn says "Could not show this." with Retry, the cause to the console. The tray holds only agent questions no view on screen shows, settled when a view is hidden, shown, closed or opened. Titles on the card and to the model, `PersonAgent.id` for the name when it is not the title; a word two agents go by is `SameName`, never guessed. `agents.list` says Plan, Ask first, Auto. Four rows before the list scrolls |
| Tests | Page scenario `an_agent_chat_shows_one_card_and_the_undo_line_of_a_change` through a real agent chat (one card at 1180 and 390 px, a closed chat sends its question to the tray, Allow, Undo line live and after a redraw, Put back). Mutations: tray filter off, key after the steps, no observer: each fails it. `approval-card.test.mjs` 17, `persons` lib `a_word_two_agents_go_by_is_refused_and_each_is_named_by_what_the_list_gives` (fails when a name wins over a title) |
| Gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on 8c9eb5aa, 626 s: Rust, node 70 of 70, release build, simulated bench +0.0% pass; WebKit 438 of 441, page scenarios 76 of 77. The three: `each agent ... opens its own Terminal` (ResizeObserver, card e717e507), `a note links others` and the page scenario `dictation` ("checking" for "unavailable"); each passes alone (5 of 5, 5 of 5, 3 of 3), the whole `agent-sidebar` file 129 of 129 twice. After the gate only the `SameName` words changed: ark-orchestrate lib, `agents_list`, `agents_permissions`, persons lib, clippy, fmt, hygiene pass |
| Reviews | qa (haiku) four times: a question lost when its chat was hidden, two agents with one title unreachable, a title equal to another's name resolved without a word, the Breaking lines; each fixed, the last with a test. Pass on the fourth |
| Not verified | Three live runs by the session that builds Desktop (next), dark mode live, the phone |

# A list imported again changes the rows it has; what the till's first walk found (2026-12-28)

| Item | State |
|---|---|
| Where | Branch `plugins`, not tagged |
| Found | The session that builds Desktop walked the till: a second price list doubled the products, Spanish columns were not matched, first use had nothing to press, the change was not said while typing, "null" on a plugin's page |
| Change | Import by a text field, both values seen, one Undo (ADR 0173); `Field::also`, names of a column that come with the app; a `live` field and a button that opens a list (ADR 0174) |
| Review | qa (haiku), by reading: fail. Fixed with a test: a code twice in the file changed the row with its first line; a line with no code was added again each time; words of one trade were in `ark-core`. Fixed without: a button opens only a list of the version in use. Not taken: two sends of one import both writing (the batch key is checked in the transaction, `a_full_table_comes_in_and_goes_at_once`). Accents count on purpose. The fixes were not reviewed again |
| Walk | ARK Desktop debug build, `--serve`, empty store, WebKit: add, import, sell, missing amount, a second list in Spanish by code, Undo of the sale. 9 of 9 steps |
| Not verified | A real print window, Desktop's window, Windows, a phone |

# Plugins with their own code: the wall (2026-12-28)

| Item | State |
|---|---|
| Where | On main, not tagged |
| Decided | ADR 0174, third version, proposed: a plugin has no page. Its code runs in a worker and describes its screen, ARK draws it. Two independent reviews failed the first two versions; the third answers them and was not reviewed again |
| Store | `ark_core::plugin`, `ark_store::plugins`: install, links to sections, versions, rows and writes in the plugin's words, its own 30 days of undo. An undo now looks at who wrote the row last (`Row::wrote`), not at the batches after it. An install makes the sections, fields and options it lacks, all or nothing; a field marked `fixed` is never written. `tests/plugins.rs`, 12 tests, as hostile code |
| Window calls | `folder_plugins` (list, suggest, install, restore, remove, changes, undo since, open) and `plugin_call` (rows, write) with a handle that ends with an hour unused, an update or a removal. `ark-ui` `tests/plugins.rs`, 4 tests. A teammate's computer and the runtime this one joined are refused both. A plugin of a project on another computer is not reached yet |
| Review | qa (haiku) on the wall, the store and the calls: fail. Fixed with a test: bytes a second are limited, not only messages. Fixed without one: a second start in a frame is ignored, a malformed call is paced, old undo records read as stale. ADR 0174 now says what a later change does to an undo, and that links are checked at every call. Not taken: a write sent again after a new install says rows that are not there (it does not, tested); the count of a list includes rows with an option the plugin did not name (every row of a linked section is its to read); a clock set back starts the day's count again (a plugin cannot set it, and the 64 MB hold). Undo of rows written before this branch answers that they changed: sections are in no release. The fixes were not reviewed again |
| Review of the screens | qa (haiku): fail. Fixed with a test: a removed plugin went on running; two tables on one section said the wrong reason; a handle that ended while its computer was away; too many rows in all. Remove has Undo, the sheet marks what another version does more. Fixed without a test: Try again where a plugin did not open, options added to a choice are said, Space presses a row, a total has a name. Not taken: a pressed button is free again after 5 s or a redraw (the key of a write makes it one, a button that stays off stops the desk); a label that changes makes its field again; a name already used gets the plugin's in brackets and the sheet does not say so before. A plugin out of sight goes on, so half done work waits. The fixes were not reviewed again |
| Not built | Trial on a copy of the rows, printing seen in a real print window, a way to get a plugin without an app that brings it |
| Lists | An agent sent records with amounts to a spreadsheet (2 of 6 live runs, by the session that builds Desktop): the texts of `sections` and `files.write` say when each is right, and `sections.write` to a section that is not there says how to start one. Measured live after, by that session, on Haiku: a section offered 12 of 12, `sections.write` first 0 of 12, and 9 of 9 requests for a file made no section |
| Built | `plugin-run.js` and `plugin-frame.js`: start, talk, stop. `plugin-live.js` uses them |
| Screen | `plugin-screen.js` reads a description into a closed set and draws it with the controls of a section (`section-inputs.js`, now shared). `plugin-screen.test.mjs`, 9 tests in WebKit: 200 scans, focus, quantities, what is refused, text as text, light, dark, 390 px. `plugin-live.js` joins it to the running code and the rows: what is kept, a handle that ended, code that hangs or draws what is not a component (`plugin-live.test.mjs`, 5 tests with the real worker and a stand-in runtime). `plugin-view.js` is the window: a row of the sidebar, the page, the sheet that installs or links again, changes with Undo, back a version, remove. Page scenario `a_plugin_works_on_the_persons_lists`: the whole walk on a real host, 390 px, dark. Design: `../board/evidence/sections-20261228/DESIGN-PLUGINS.md`, second version after qa (haiku) failed the first; the second was not reviewed again |
| Tests | `plugin-wall.test.mjs`: a hostile plugin with every way out we know, in WebKit, with a control that leaks. Each layer alone too. In Chromium by hand (`../board/evidence/sections-20261228/wall/final.log`) |
| Not verified | Desktop's real window, Windows, the iPhone, memory without end |
| First gate | On the rebased branch, 669 s: Rust 2495 of 2496, page scenarios 75 of 76, one WebKit test failed, the rest passed. `a_chats_turns_read_back_as_lines_and_a_talk` started a second message before the first answer: the test waits now. `a_plugin_works_on_the_persons_lists` still looked for menus that became plain text: corrected. The Terminal test is the known ResizeObserver error, card e717e507 |
| Found by the till | A whole sale on a real host. (1) The code's own functions exist before the cleaning runs: one named `Set` took the place of the real one there and left `fetch`, `XMLHttpRequest` and `WebSocket` in the worker. The policy of the frame still stood, so nothing got out. The cleaning now takes nothing by name, and the code runs in its own function. The test fails on the version before. (2) Why a plugin stopped was lost: it is in the console now. (3) A list wider than its place ran under what is beside it: it folds, tested from 320 to 1300 px with 4, 5 and 8 columns. (4) Lists made by an install filled the sidebar: they are on the plugin's page, and come back when it is removed |
| Review of those fixes | qa (haiku), by reading: no blocker. Fixed: a list of plugins that could not be read after an install or a removal read as a failure; a removal showed a list the person had hidden (`kept.test.mjs`); an error text was not cut; more hostile shapes in the wall test. Not reviewed again |
| Gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on 7fefb5d5, 422 s, every step passed: Rust 2496 of 2496, page scenarios 76 of 76, node, WebKit, clippy, release build, simulated bench. Only this file changed after |
| Next | The till (ark-desktop, branch `till`), then Charts |

# Small fixes from live runs with a cheap model (2026-12-28)

| Item | State |
|---|---|
| Change | The session line names today and tomorrow with their weekdays; a new CSV holds the results of its formulas; a chat keeps its end while an answer is drawn, and a sent message comes into view |
| Live | Haiku through ARK Desktop `--serve`, an empty store each run. "Mañana" named with the wrong weekday: today only 2 of 6, today and tomorrow 0 of 6; the date saved was right in all. Clients, sales and repairs, with 0b943338: section offered, linked and totalled 12 of 12 (offered 4 of 6 before, over five requests). Requests for a file: no section 9 of 9 |
| Tests | `session_line.rs`, `a_new_csv_holds_results_and_an_edited_one_keeps_its_formulas`, `thread-scroll.test.mjs`, `chat-view-images.test.mjs` |
| Not verified | The CSV and the scroll with a live model after the change |
| Known | `icons-family.test.mjs` expects 56 icons and finds 68; it is not in `ci.sh` |

# An agent changes the person's other agents, slice B (ADR 0175) (2026-12-28)

| Item | State |
|---|---|
| Plan | `../board/evidence/agent-manages-agents-20261228/PLAN.md` and `DESIGN.md`. Branch `handed`, worktree `ark-handed` |
| Change | `agents.permissions` (Mutate, `person_only`) with `Adapter::prepare` (refuse before the card, complete the call with current values), the shared card's `items`, `safe_default` and card-level Escape, the `agent_change` record (30 days, expired on the schedule tick), `agent_change_undo` (Undo and Redo), and the page line with Undo (`js/agent-change.js`). This computer only: an agent on another computer is a dimmed row that cannot be sent. A row for the asking agent refuses the call before the first write. A record that cannot be kept leaves the change made, logs a warning and the page says it cannot be put back from here |
| Tests | `ark-orchestrate`: `tests/agents_permissions.rs` 10, unit `agents_permissions_is_prepared_and_run_only_on_the_persons_own_turn`. `ark-ui` `orchestration`: card, Allow, Undo and Redo, newer change, expiry, changed while open, Not now, Itself, and `acting_alone_changes_keep_the_agents_chats_and_its_running_turn`; lib `a_call_with_a_row_for_the_asking_agent_writes_nothing`. `ark-core` caps and lines. WebKit `approval-card.test.mjs` 13 of 13 |
| Mutations | Own-turn check removed in `prepare` or `run`: the unit test fails. Unchanged-since check always passing: two `orchestration` tests fail. Escape listener on the document: two card tests fail. The Itself check moved into the write loop: the lib test fails |
| Checks | Final tree, `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` (678 s): Rust 2478 of 2478, node 68 of 68, WebKit fixtures 411 of 412 (1 skipped, approval-card 13 of 13), release build, simulated bench -0.0%; page scenarios 72 of 75 while another session ran WebKit. Those three (`processes`, `cancel`, `board`) then passed 3 of 3 each alone; the whole scenario list alone 71 of 72, the one `a_reply_the_model_redoes_shows_once_and_one_it_cannot_fix_says_so_plainly` (a fetch cut at page close), which fails 1 in 4 with this slice and 1 in 6 with the page files of before it. Logs in the session scratchpad |
| Not verified | A store that fails to keep the record (the call is refused before any write; a failing store cannot be made in a test); a call that changes some rows and leaves others (the record is cut to what changed; no test of its own); a live model; a real second computer |
| Open | Remote agents (needs the `agent_change` op), the phone's Undo, `agents.move` and the widened create, start and message |

# Documents, and what the person keeps in the sidebar (2026-12-28)

| Item | State |
|---|---|
| Where | On main, not tagged |
| Change | ADR 0176. A Documents page over every project, agent and computer; documents, notes and sections shown in or hidden from the sidebar, in the person's order; a file in a section's field opens (it was asked for without a chat); search without accents |
| Tests | `ark-files` documents, `ark-ui` `agent_files` and `hub` (from another computer), page scenario `documents_are_found_and_kept_in_the_sidebar`: light, dark, 390 px, keyboard, drag |
| Not verified | Two real computers, a real phone (long press, order by touch), an older computer |
| Review | qa (haiku): fail. Fixed with a test each: a silent runtime read as "No documents yet"; moving a row sent the hidden ones last; a project where only agents had chats showed none of its files. Fixed without one: a long press opened while the finger moved. Not taken: a computer of the team gets no new reach (it could list and open the same files before), nested folders are walked once. The fixes were not reviewed again |
| Time | A look over 19,000 PDFs in 400 folders: 0.19 s, debug build, this Mac |
| Gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh`, 654 s: Rust 2456 of 2456, page scenarios 75 of 75, node 68 of 68, clippy, release build and simulated bench pass; WebKit 395 of 398. Two were a defect of this change (a field name used twice: tiles moved when the window opened), fixed after. The third was an old test: sections of other computers are found through the agents, so every app asks for them. Corrected on main after this. After the fix, one line of page code: WebKit 398 of 398, scenarios 75 of 75, the Rust steps not run again. `a task is made for, given to and taken back...` fails alone and passes in the full list: it read before the save, corrected too. Logs `../board/evidence/sections-20261228/documents/` |
| Next | Plugins with isolated code (`../board/evidence/sections-20261228/wall/README.md`) |

# Sections after their first walk (2026-12-28)

| Item | State |
|---|---|
| Found | A first walk by the session that builds Desktop: no agent offered a section by itself, the rows given were lost, nothing to press in the chat, a total of prices, bare numbers on a phone |
| Change | An offer of a new section carries its rows and one Save keeps both; totals only where asked; the answer, or the turn when the answer forgot, has a link to the section; `sections.*` results reach the model whole up to 12,000 characters (the generic summary cut the link at 40 and showed a long list by its count); a sort that ends late no longer takes the focus from the search |
| Live | Haiku, one run each, on c42938f3 (before the last two): offered a section 5 of 5, every row kept 5 of 5, a file where a file is right 3 of 3, no total on a price, the link in the answer 3 of 5 |
| Review | qa (haiku): fail (an offer that links to a removed section stopped the whole list), fixed with a test, with the cents of a column on a phone and a title of two lines. The fixes were not reviewed again |
| Gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on ddf1e1d7, 615 s, every step passed: Rust 2447 of 2447, page scenarios 74 of 74, node 68 of 68, WebKit 396 (1 skipped), simulated bench. Log `../board/evidence/sections-20261228/first-walk/ci.log` |
| Not verified | The link under the answer and whole results with a live model; two real computers; a real phone |
| Next | Documents in the sidebar (branch `documents`) |

# An agent lists the person's agents, slice A (ADR 0175) (2026-12-28)

| Item | State |
|---|---|
| Plan | `../board/evidence/agent-manages-agents-20261228/PLAN.md`. Step 1 (handed turns) is below. Branch `handed`, worktree `ark-handed` |
| Change | ADR 0175. `grants_power` refuses `POWER_WORDS` as whole words (split on spaces, punctuation and quotes trimmed, so "auto-saved" is kept). `ark_orchestrate::persons_agents` (`PersonsAgents::list`, `AgentsError { NotPersonTurn, Unavailable }`) and `agents.list`, offered only on `own_chat_turn()` (`may_list_agents`) and loaded on demand. The `ark-ui` host fills the seam for every project: local agents with each chat's mode, placed agents with their computer, `away` when it does not answer. At most 50 agents, `more` counts the rest, and only those 50 are given chats |
| Tests | `ark-store power` 3 pass. `ark-orchestrate`: `tests/agents_list.rs` 9 pass (own turn loads and lists across projects, not offered on a handed, scheduled or delegated turn, a handed or group turn calling it directly gets nothing, cap and `more`, mode and `away`); unit tests `tools::tests` (the run-time check refuses a handed and a group turn; `may_list_agents` for a program agent, tools that do not name it). `ark-ui` `orchestration` (agents of two projects with a manual chat) and `places` (an agent on a linked computer, listed with its computer's name). Mutation: `is_own_turn_of` always true fails the run-time test; `POWER_WORDS` empty fails the power test; the own-turn check replaced by `true` at registration fails `it_is_offered_only_on_the_persons_own_turn` |
| Checks | `cargo build --workspace --all-targets`, `cargo clippy --workspace --all-targets -- -D warnings`, `scripts/hygiene.sh` pass. Simulated bench against `bench/baseline.json`: every metric +0.0%, the bench has no host so no seam is filled. `ark-ui` `orchestration` 32 and `places` 63 pass. Mutation: with `may_list_agents` and `is_own_turn_of` ignoring whose turn it is, the offer test and both direct-call tests fail. `scripts/ci.sh` (no page change, so no page tests): all checks passed in 565 s, Rust 2441 of 2441, release build, simulated bench. qa (haiku): fail (the run-time check unproven, raw errors to the model, unused API), fixed; recheck pass, its should-fix done |
| Cost | A filled seam adds `, agents.list` to the `agents` line of the index on the person's turns, about 4 tokens (counted from the line, not benched) |
| Not verified | a live model using `agents.list`; two real computers |
| Open | The mode of a chat on another computer is not kept here, so it shows none. Next slices: `agents.move`, `create`, `start_in`, `message_in`, the remote op, dogfood |

# Handed turns are not the person's (step 1 of ADR 0175 work) (2026-12-28)

| Item | State |
|---|---|
| Change | Work an agent hands to an agent on another computer is no longer the person's own turn there: `TaskSpec::handed` and `TaskRecord::handed` hold the sending turn's mode, the turn runs in the strictest of that and its chat's (Plan, then Manual, then Auto), has no person-only actions, and is not learned as the person's words. `Handoff::mode` carries the mode from the link and the hub. A task stored with only the old `handed_turn` record is marked Manual at load, ended or not (ADR 0140 amendment). Branch `handed`, worktree `ark-handed` |
| Tests | `places` three hand-off tests, `hub` `a_handoff_across_computers_ends_with_one_notice`, `chat_mode` five (stricter mode, marked before restart, ended hand-off marked, `work.later` keeps the mode, mark kept at every start), `threads` steering, `ark-interact` `submit_control`, unit tests in `record.rs` and `orchestrator/threads.rs`. Mutation: with the host setting `person` true for a hand-off again, the three `places` tests and the `hub` test fail; with `mode_of_turn` giving the chat's mode, the stricter-mode and marked-before-restart `chat_mode` tests fail |
| Not verified | The store error branch in load (a failing store read cannot be made in a test; the task counts as handed for that run only, not saved); a sender in Plan (it sends Manual by `handed_mode`, untested); two real computers; a live model; the page. Full gate not run on this tree |

# An edit names the files that use the changed one (2026-12-28)

| Item | State |
|---|---|
| Where | On main, not tagged |
| Found | Harness comparison, `must-verify`: an agent changed a function, tried the example it was given and closed; another file broke. ARK Desktop 0.37.0 passed 1 of 6, Claude Code 4 of 6 (Haiku) |
| Change | `files.edit` says which text files name the changed one (`named_in`, `crates/ark-files/src/tool.rs`), within limits; at most 83 ms on this workspace, first read |
| Measured | Same source with and without it, Haiku: 6 of 6 against 0 of 6 on that task; three other tasks 6 of 6 both ways. Measured before the limits were tightened; the text is the same. `../board/evidence/harness-compare-20261228/named-in/README.md` |
| Also | On a phone, a note's way back sits with its folder, so the title starts where the page does (`.note-where`) |
| Gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh`, 658 s: every step passed but one WebKit test (Rust 2414 of 2414, node 56, page scenarios 73 of 73, WebKit 394 of 395). That test read the far computer before the save had arrived; it waits for it now, and its file passes whole. Log `../board/evidence/harness-compare-20261228/named-in/ark-ci.log` |
| Not verified | Other models, a network folder, a second hard task |

# On main, not tagged: the screens of sections (2026-12-28)

| Item | State |
|---|---|
| Asked | The owner: sections on every client, the design first. ADR 0173, `../board/evidence/sections-20261228/DESIGN-SCREENS.md` |
| Change | A section is a row of the sidebar: list or board, search, sort, totals, form, linked rows, offers, import, Undo; the same from any of the person's computers. `section-values.js`, `section-store.js`, `section-form.js`, `sections.js`, `host/sections.rs` |
| Reviews | qa (haiku), implementation: fail (a file went to the wrong computer, a retried Save made a second row, a computer that is away looked current, Arabic digits), fixed. Recheck: fail (the same on other paths: a form closed after a lost answer, keys and menus on a computer that is away, a file with no known place; a mark that two currencies share), fixed, the first three with a page check; a card moved by key to a removed option has no test. The fixes after the recheck were not reviewed again |
| Checks | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh`, 601 s: Rust 2427 of 2427, page scenarios 74 of 74, node 67 of 67, clippy, release build, simulated bench pass; WebKit 66 failed, all on a fixture that did not know the new `folder_sections` and `agents` calls. The fixtures answer them now and that list passes alone: 395 of 396, 1 skipped. Only test files changed after the gate. Logs and screenshots `../board/evidence/sections-20261228/` (`screens-ci.log`, `screens-webkit-rerun.log`, `screens/`) |
| Not verified | Two real computers, a real phone, a live model, the Desktop window |
| Next | Keep in sidebar and Documents |

# On main, not tagged: sections, the runtime half (2026-12-28)

| Item | State |
|---|---|
| Asked | The owner: lists a person keeps in ARK (their own fields), made by asking, on every client. Plan `../board/evidence/sections-20261228/PLAN.md`, slices 1, 2 and 4a. ADR 0173 |
| Change | `ark_core::section`, `section_import`; `ark_store::sections`; `sections.*` for agents, loaded on demand; the window call `folder_sections` (rows with totals, counts, sort, links to a row; offers; import; remove; undo) |
| Gates | qa (haiku) four times on the runtime: each blocker fixed with a test (a repeated batch, undo over a newer row, a row back in a section that is gone, amounts and dates read for sure when they were not). Design gate of the screens: fail, corrected in `DESIGN-SCREENS.md` |
| Checks | `scripts/ci.sh` without page tests (no page change): 2411 of 2412, the one a race in the test's own wait (`account_scopes_survive_restart_...`), fixed after and 5 of 5 alone; clippy, release build. Simulated bench: success the same, about 23 tokens more a request (one index line), cost +0.1%, baseline regenerated and compared again. After the gate only that test and the baseline changed |
| Not verified | A live model using `sections.*`; any screen; import from Excel files |
| Next | The screens (above), then plugins with code (ADR 0174) |

# On main, not tagged: the UI round, every computer alike, runs end for silence (2026-12-28)

| Item | State |
|---|---|
| Asked | The owner (2026-12-28): Notes with folders, an agent's last chats in the sidebar, one consistent look, Tasks like Linear, links in the chat, a clearer Settings, one text for every agent, no difference between computers, and no more "budget exceeded: time: 3600s": let the agent work, end early when it repeats, never as an error |
| Change | Notes folders, search and `[[links]]`; agents open to three chats; one project list; one grid for tasks; one scale checked by `hygiene.sh`; links to web addresses, files and places of the app; Settings in six pages; ADR 0170 (the person's work crosses between their computers), 0171 (text for every agent), 0172 (a run ends for silence, an early end reads "Stopped early" with Continue) |
| Breaking | `state_view::task_calendar` takes whether the run stopped early; `TaskNode.stopped` is a new public field |
| Gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh`, 655 s: fmt, protocol, docs, hygiene, version, macOS 11, clippy, release build pass; Rust 2372 of 2372; node 56 of 56; WebKit 394 of 394; simulated bench no regression; page scenarios 72 of 73. The one, `an_unreadable_image_keeps_its_named_file_card`, was fixed after (8 of 8 file and picture scenarios). Log `../board/evidence/ui-round-20261228/ark-ci.log` |
| Reviews | qa (haiku) on ADR 0172: fail (3 blockers: early ends counted as done, a red dependent, Continue on Desktop), the first two fixed, the third shown to work with a test on the drawn page |
| Dogfood | Desktop debug build on this code, `--serve --tokens`, empty store: an agent on Haiku wrote a file; its record set to the old "budget exceeded: time: 3600s" reads "It stopped here before it was done." with Continue, light, dark and 390 px; Continue, live, knew the file was done and did not write it again. `../board/evidence/ui-round-20261228/early-end/` |
| Not verified | Two real computers; a run that a limit really ends with a live model; a phone; the native window |
| Next | Sections slices 1 and 2, then row 8 (an agent manages agents), then one release (`../board/evidence/unattended-20261228/PLAN.md`) |

# Core 0.73.0: an agent learns from what the person does (2026-12-28)

| Item | State |
|---|---|
| Latest tag | v0.73.0 (2026-12-28), over v0.72.0. Branch `learn` (worktree `ark-learn`), owner OK ("finish all and release", release on this Mac) |
| Asked | The owner (2026-12-27): learn from the person's actions the AI engineering way, without growing tokens per run. Plan `../board/evidence/clean-core-20261227/PLAN.md` S3, ADR 0166 |
| Change | Signals at the person's own window and phone ops (stop, refused approval, model change, Undo, a kept sentence); lessons in project memory, picked once a run without a model call, at most 400 tokens in the first message; reflect in batches on the orchestrator's tick, the agent's own model, 100,000 tokens a day; `/memory` lists lessons and the day's spend |
| Commits | c5be8b1 signals, 260a4da lessons, 17d4bc2 review fixes, 50c2719 reflect, 5fca1cd bench, a467298 and fa4e523 reflect review fixes. Rebased on v0.72.0 |
| Bench | Simulated: `learn-repeat-said`, `-stopped`, `-model`, `-denied`, `-undone` 5 of 5, repeat-correction rate 0; the 27 other workloads 0 token change against the v0.72.0 baseline; baseline regenerated with the new workloads |
| Tests | fmt, hygiene, clippy pass. Workspace 2358 passed, 5 failed on the pre-fix code: the reflect ordering flake (fixed), `lend` `a_computer_that_does_not_lend_refuses` and `places` `a_move_drops_a_model_the_computer_does_not_offer` (this Mac, known), `serve` `route_models_create_and_change_are_typed_idempotent_and_durable` (fails the same on the v0.72.0 build here), `a_program_signs_in_on_the_server_from_here` (passes alone). After the fixes: ark-runtime, ark-orchestrate, ark-interact, ark-store, ark-bench pass; learning tests 5 of 5 runs. Logs `../board/evidence/clean-core-20261227/s3-learn-tests*.log` |
| Gates | qa (haiku) on the reflect: fail (2 blockers: a failing agent starved the others; lessons left no room for signals; 5 majors), fixed in a467298, each new test fails without its fix. Recheck: fail (an unreadable pace or signal record stopped that agent for good), fixed with tests; last recheck pass after 2 should-fix (unreadable signals are left out, not deleted by an id read from them). Open by choice: no test for the panic guard |
| Release commit | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh`, run past failures: fmt, protocol, docs, hygiene, version, macOS 11, clippy, release build pass; node 57 of 57; WebKit 382 of 382; simulated bench +0.0% on every metric. Workspace tests stopped at `places` `a_move_drops_a_model_the_computer_does_not_offer`; run again with `--no-fail-fast` and `ARK_CLAUDE_BIN`, `ARK_CODEX_BIN`, `ARK_OPENCODE_BIN` pointed at nothing (the tests otherwise start this Mac's real programs): 2368 passed, 0 failed, 19 ignored. Page suite 68 of 70: `repair` hung 50 min and was stopped, `browserview` "This chat has no resource location"; both pass 2 of 2 alone. Logs `../board/evidence/clean-core-20261227/ark-0.73.0-ci.log`, `ark-0.73.0-rest.log` |
| Not verified | A live model reflecting (needs the owner's OK); the window and phone sites in a real app |

# Core 0.72.0: a smaller core with explicit state (2026-12-27)

| Item | State |
|---|---|
| Latest tag | v0.72.0 (2026-12-27), over v0.71.0. Worktree `ark-clean` (branch `clean`), owner OK ("continue y hace el release", release on this Mac) |
| Change | Automations and webhooks removed (ADR 0169, 16,779 lines); state changes through one transition for tasks, schedules, work items, stored turns, a chat turn's live state and links (ADR 0167); typed link errors (ADR 0168); state words from the runtime (`state_view`, page `state.js`); status strings as enums; dead code and copied helpers removed; `scripts/hygiene.sh` in `ci.sh`; `docs/FLOWS.md`, `docs/EXTENDING.md`; ADR 0166 (learning from the person's actions) accepted, built on branch `learn`, not in this tag |
| Old stores | Nothing migrated. `EventKind::Retired` and `WorkRunRef::Retired` read old events and Work references; a schedule with `target` and a task with `run` are skipped, also in the calendar, Work failures and manual runs. The owner's store has 9 stored automation events and 2 automation definitions |
| Gates | qa (haiku) on each step; commit 10 failed once (a stored Work parent of an automation would stop a store from opening), fixed with `a_store_with_automation_records_opens_and_runs_only_plain_schedules` |
| Release commit | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` here, run past failures (1374 s): fmt, protocol, docs, hygiene, version, macOS 11, clippy pass; Rust tests 2310 passed, 0 failed, 19 ignored (722 s); real-host page suite 70 of 70 (the two scenarios failing since v0.35.0 pass now); node 57 of 57; WebKit 381 of 383, 1 skipped, the one failure `agent-sidebar` "⌘N, the tile menu and /new" (5 s timeout under load, known since v0.48.0) passes 3 of 3 alone; release build; simulated bench no regression. Logs `../board/evidence/clean-core-20261227/ark-0.72.0-ci.log`, `ark-0.72.0-cmdN-rerun.log` |
| Consumers | Desktop drops `ClientListener::webhook_origin` in the pin bump. The client protocol schema is unchanged |
| Next | S3 learning (branch `learn`: signals, lessons, review fixes, reflect in progress, bench) |

# Core 0.71.0: one plan, one place for every computer, a team run from outside (2026-12-27)

| Item | State |
|---|---|
| Latest tag | v0.71.0 (2026-12-27), over v0.70.2. Branch `calendar`, owner OK ("mandale a full nomas ... una vez listo y reviewed hace el release", "mandalo a main") |
| Holds | The sections below down to "Core 0.70.2" |
| Dogfood | Desktop debug build on this code, two servers on one Mac, three runs of three: three chats in columns send to their own computer; a computer that stops keeps its columns ("Ops is away", no toast); one that comes back is seen after 0.4, 2.4 and 0.4 s |
| Desktop on this code | UI 470 of 470, Rust 508 of 508, clippy both feature sets. `release-macos.test.mjs` 18 of 26 not runnable in the session that built this (its stand-in `rm` loops with that shell's own guard); script unchanged |
| Release commit | Every `ci.sh` step, page tests included, run past failures: only the two page scenarios known since v0.35.0 fail (`an_apps_conversation_draws_exactly_as_the_chat`, `primary_buttons_read_in_light_and_dark_with_any_accent`, card 787801b6; both pass from v0.72.0) |
| Not verified | Two real computers, a real SSH link from Windows, a phone on mobile data, a slow link, a real Claude Code or Codex driving a team, a live model in Auto |
| Needs | Every joined computer and ARK Cloud on this version before their folders, tasks and notes appear |
| Next | Desktop pins this tag. Cleanup and proof work: cards `clean-s1`, `clean-s2`, `clean-s3` |

# Link a computer from Windows; copy and drop in a far Terminal (2026-12-27)

| Item | State |
|---|---|
| Where | In v0.71.0 |
| Change | A port of 127.0.0.1 as the tunnel's end where there are no Unix sockets; OSC 52 copy; a file dropped on a Terminal (ADR 0052, amendment) |
| Not verified | Any Windows machine, two real computers, Desktop's window (WKWebView may ask for the Copy button on every copy; Tauri's own drag handling), the Docker `sshd` and `computers` tests |
| Next | ark-desktop: build ARK's computers on Windows (it must pin this ARK) |

# A server on another computer opens here as localhost (2026-12-27)

| Item | State |
|---|---|
| Where | In v0.71.0 |
| Change | `GET /ports/v1/<port>` carries a loopback port over the link; `port_open` listens here for this computer's window; Add a computer lists tailnet computers (ADR 0164) |
| Not verified | Two real computers, a real SSH tunnel, a Windows or Linux computer, the button and the tailnet row seen in a real window, a real `tailscale status` |
| Next | Dogfood between two computers |

# Now, Plan, Notes, one search; projects of other computers (2026-12-27)

| Item | State |
|---|---|
| Where | In v0.71.0 |
| Change | ADR 0165 (tasks, schedules and calendars in one plan; a page per board; an agent's task starts at its time), ADR 0161 (projects of other computers with their folder), quiet failures of other computers |
| Side by side | Merged from `beside`: up to three agent chats in columns, context attached to a message (ADR 0162). Desktop's half (diff comments) is on its branch `beside`. |
| Outside agents | Merged from `operator`: another agent sets up and runs a team; its work always asks (ADR 0163) |
| Screens | Merged from `fit`: every screen at every size (board evidence `fit-20261227`) |
| Any computer | Merged from `anyos`: SSH from Windows, a program's copy (OSC 52), files dropped on a Terminal. Never run on a real Windows PC |
| Auto | The request is the permission, and what a turn hands on follows it (ADR 0107 amendment) |
| Gates | qa (haiku) implementation: fail (a timed task could start twice; refused changes undoing later ones; note words lost), fixed with tests. Two findings not taken: a joined computer could already read schedules, and folders travel only between the person's own computers. Two later rounds on the merged code: fail, each valid finding fixed (who made an agent is never taken from a caller; a program adds nobody to a group of the person's; what the person changes meanwhile stands). A last short round: no blocker, four should-fix on the same call, fixed with one check and `what_the_person_did_meanwhile_stands` |
| Checks | Every `ci.sh` step on the merged code, run past failures: fmt, protocol, version, macOS 11, clippy, release build pass; Rust 2335 pass, 2 fail, the two page scenarios known since v0.35.0 (`an_apps_conversation_draws_exactly_as_the_chat`, `primary_buttons_read_in_light_and_dark_with_any_accent`); simulated bench success 1 in every workload. The node and WebKit failures were test fixtures, fixed after that run; those files pass alone (19, 26 three times, 121). The release commit's run: CURRENT_STATE, Core 0.71.0 |
| Needs | Every joined computer and ARK Cloud on this version before their folders, tasks and notes appear |
| Next | Two real computers |

# A linked computer feels like this one (2026-12-27)

| Item | State |
|---|---|
| Where | In v0.71.0 |
| Change | Listings answer from memory; a held chat shows a copy kept here; wake and network change retry at once; terminal keys do not wait (ADR 0052, amendments of 2026-12-27) |
| Checks | `ark-ui`, `ark-interact`, `ark-reach` tests 630 pass; clippy clean. `places` `a_move_drops_a_model_the_computer_does_not_offer` is flaky here and on the base (two tests set `OLLAMA_HOST`). Web tests: 4 fail here and on the base. No full `ci.sh`, no dogfood between two real computers, WebKit page tests not run |
| Next | Outbox for messages to a computer that is away, resume the event stream by sequence instead of a reload (research: board evidence `design-proposals-20261226`) |

# Client protocol 1.12: what a paired phone can change (2026-12-23)

| Item | State |
|---|---|
| Where | In v0.71.0 |
| Change | Rename chats and agents, stop a reply, delete and restore an agent, schedule pause, resume, run and delete, files with a message. `docs/MOBILE.md` |
| Consumer | ark-ios branch `parity` shows these only when the capability is offered. A Mac needs this in a release and a Desktop pin |
| Checks | Workspace tests 2203 pass, 3 fail; release build and simulated bench pass. Alone: `lend` `a_computer_that_does_not_lend_refuses` and `places` `a_move_drops_a_model_the_computer_does_not_offer` also fail without this change (this Mac). WebKit page tests not run (no page change). No clean full `ci.sh` run |

# In v0.71.0: short orders keep working, ark-bench doctor (2026-12-27)

| Item | State |
|---|---|
| Found | The owner's redagro-ceo chat on the MacBook (2026-12-25): "mergea y manda a prod" ended after one call on "Reviso el estado de git ...", no tool call; the owner typed "y?" |
| 6a07bb8 | ADR 0160: a short order whose first reply is a note-length sentence with no call is sent back; short questions, short answers and JSON are kept. `narrated_stop` 25 of 25; ark-runtime, ark-orchestrate, ark-sdk 816 of 816; ark-ui lib 131 of 131; qa (haiku) pass |
| 9e5d81b | `ark-bench doctor --store`: read-only scan of real turns, eight signatures, scrubbed evidence. 10 tests; two reviews (haiku, sonnet), majors fixed. This Mac's store: 8 repeated calls, 5 dead turns, 2 uncalled claims, 28 waits over 2 min |
| Not run | Page suite, full `ci.sh`, live model runs |
| Next | The Doctor agent's schedule (owner card), `../board/evidence/self-check-20261227/PLAN.md` steps 4 and 5 |

# Core 0.70.2 patch: the title chip at once, the Board item panel (2026-12-23)

| Item | State |
|---|---|
| Latest tag | v0.70.2 (2026-12-23), over v0.70.1 (82ddb8d). Worktree `ark-localfeel` (branch `localfeel`), owner OK 2026-12-23 ("once done commit and release") |
| Found | The owner: an agent chat on the MacBook (redagro-ceo) showed "Working 90247s"; the title chip took about a second to appear on an agent switch; the Board item's detail looked unfinished (status and owner at the bottom of the pane, letter avatars, a faint menu). Evidence `../board/evidence/stuck-working-20261223/` |
| Change | `app.js` `arrivingIdentity`: the chip draws from the sidebar row until the chat has an identity; the `attention` message with `linked` also reaches extensions as `ark:linked`. Board: `ticket.js` puts the properties row under the title, `board.js` draws the owner with `agentFace` and its title (`board` call carries `title` and `look`, `host.rs`), the History row has a chevron |
| Tests | `agent-sidebar.test.mjs`: "the title bar names the agent at once..." (fails without the change), "a board item shows its status and owner under the title..." light and dark |
| Consumers | Desktop 0.36.2 pins this tag; its half is the "Working" re-read in `ui/lib.js` (`Live.quiet`) |

# Core 0.70.1 patch: a file opens from a chat of an agent on a linked computer (2026-12-22)

| Item | State |
|---|---|
| Latest tag | v0.70.1 (2026-12-22), over v0.70.0 (cbdba31). Worktree `ark-file-open` (branch `file-open`), owner report 2026-12-22 ("no linked chat owns that resource" opening a file from a MacBook agent's chat) |
| Cause | Desktop names the agent's chat there as the file's session; `held.rs` looked only for a held chat with that session |
| Change | `held_resource_chat`: a file goes through the held chat of the same computer and project, with the agent chat as the session; the computer checks it as a local one (ADR 0124 amendment) |
| Tests | `places.rs` `a_file_in_a_chat_of_an_agent_on_the_linked_computer_opens_from_its_folder_there` (fails without the change with the owner's error; a Terminal and another project stay refused). places 52 of 53 (the known `a_move_drops_a_model_the_computer_does_not_offer`), hub 37 of 37, clippy clean |
| Gates | qa (haiku): fail (widening), answered: same rule as a local agent chat; recheck pass. Full `ci.sh` on the other MacBook |
| Consumers | Desktop 0.36.1 pins this tag |

# Core 0.70.0: jobs, schedule limits, remote agents like local, empty states, palettes (2026-12-21)

| Item | State |
|---|---|
| Latest tag | v0.70.0 (2026-12-21), over v0.69.0 (d51f563). Worktree `ark-release` (branch `release-0.70.0`), owner OK 2026-12-21 ("pushea y release") |
| Asked | The owner: unattended jobs M1 and M2 (brief, `../board/evidence/unattended-jobs-20261221/PHASE0.md`); an agent's chat history from another computer said "Could not load", and a linked computer must feel local; empty states with the pets; more palettes (Grok, Solarized and others); OpenCode setup for an agent on the MacBook stuck on "Installing" |
| Branches | `unattended-jobs` (ADR 0159, ADR 0154 and 0151 amendments), `remote-native` (`../board/evidence/remote-native-20261221/PARITY.md`), `empty-states` (`../board/evidence/empty-states-20261221/`), `more-themes` (`../board/evidence/themes-20261221/`), `remote-setup` (ADR 0052 amendment) |
| Gates | qa (haiku) on each branch: plan and design gates for jobs and empty states; implementation gates failed then passed after fixes: jobs (daily cap blocker; "Missing" line blocker), remote parity (stale Undo, schedule ids of other agents), remote setup (far events limited to declared job events), empty states (real-app dogfood, stale Schedules stage), palettes (should-fix only) |
| Release gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` here: fmt, protocol, version, macOS 11, clippy pass; tests stopped at `ark-model` `invalid_url_hits_the_start_deadline_and_reaps_descendants` and `failed_cancel_delivery_cannot_release_an_unverified_process` (crate unchanged since v0.69.0; card 6cc8e9b5). The rest with `--no-fail-fast`: workspace tests pass but `places` `a_move_drops_a_model_the_computer_does_not_offer` (2 of 2 alone, known timing); node 45 of 45; WebKit 333 of 333; page suite 68 of 70 (the 2 known); notification 3 of 3; release build; simulated bench no delta. Logs `../board/evidence/unattended-jobs-20261221/ark-0.70.0-ci*.log` |
| Needs | Desktop must call `ArkUi::job_event("desktop:job")` so a far install reports its end; the far computer needs this version too (an older one still drops the events). M3 to M5 of the jobs brief are next |

# Remote setup fix: an install on another computer reports to the window (2026-12-21)

| Item | State |
|---|---|
| Tree | Worktree `ark-remote-setup`, branch `remote-setup` (not pushed, not released) |
| Change | App job events cross the link only by declared name and job shape, tagged with the chat's `location` (`ArkUi::job_event`, `held.rs` `job_event_of`, ADR 0052 amendment); the setup sheet checks the computer's state (`programSheet`); OpenCode found in its own folder; children get the usual `PATH`; installs without Node.js or `curl` say so |
| Waits | Desktop declares `job_event("desktop:job")` after it bumps this version; the far computer needs this version too |
| Tests | `places.rs` `an_app_job_on_the_chats_computer_reports_to_this_window`, `held.rs` `a_far_job_event_needs_its_chat_runtime_project_and_declared_name`, page `setup-sheet-checks` (times out without the fix), `locate.rs`, `setup_tests`, `terminal.rs` PATH tests |

# Core 0.69.0: an agent hands work to an agent on a linked computer (2026-12-21)

| Item | State |
|---|---|
| Latest tag | v0.69.0 (2026-12-21), over v0.68.2 (c0f79d2). Worktree `ark-search-placed` (branch `search-placed`), owner OK 2026-12-21 ("proba de todo ... con varios pcs", plan: this hand-off as the next version) |
| Found | Live round 6: an agent here said "there are no other agents you can reach" for an agent on the MacBook linked by address. Only a team's runtime gave `OtherAgents` |
| Change | `host/reach.rs` `Others` on every host: linked computers' agents plus the hub's; hand-off through the held chat, record first, request id from the hand-off key, watched every 3 s, resumed after a restart; a handed turn reaches no further (`handed_turn`, also for the hub's hand-offs). ADR 0140 amendment |
| Tests | `places.rs` `an_agent_here_hands_work_to_an_agent_on_the_linked_computer` (fails without `Others` with the live error), `work_handed_on_from_another_computer_reaches_no_further` (fails without the rule: B's agent started work on C). hub 37 of 37, serve 33 of 33, places 37 of 38 (the known one), clippy clean |
| Gates | qa (haiku) on 2d2ce63: fail (handed turns reach further, request id per stand-in, watch never gives up); fixed with the second test, the record first and a refusal cap. Recheck on 03b5884: fail (a failed send deleted its record, so a retry could run the work twice; the mark came after the turn); fixed: the record stays and the watch resends the same request, the mark is by request before the turn. A sender older than this does not mark its hand-offs |
| Live | Round 8 (`../board/evidence/multi-pc-20261221/runs/r8.log`): 14 of 14 steps on Desktop built against this branch, this Mac and the MacBook over an SSH tunnel. lead here (Haiku) handed the sum to scout on the MacBook (DeepSeek V4.1 Flash): `lead asks: ...` ran there, answered 4277, the answer came back to lead's chat; `handed_turn` kept there. Round 7 failed only in the harness (it typed into the chat before, fixed) |
| Release gate | Other MacBook (ulimit 10240) on aabab71: fmt, protocol, version 0.69.0, macOS 11, clippy pass; workspace tests pass but `ark-interact` `exchanges` `a_chats_turns_read_back_as_lines_and_a_talk` (order tie, 3 of 3 alone, as in v0.63.8) and `places` `resources_keep_the_opening_chat_location_after_the_window_moves` (that machine since v0.65.0); release build; simulated bench no delta. Page code unchanged since v0.68.2 (node 45 of 45, WebKit 286 of 287 there). Log `../board/evidence/multi-pc-20261221/ark-0.69.0-remote.log` |
| Fresh clone | `verify-release.sh v0.69.0` from GitHub on the other MacBook: fmt, protocol, version, macOS 11, clippy pass; tests stop at `places` `a_move_keeps_a_model_the_computer_offers` and `resources_keep_the_opening_chat_location_after_the_window_moves` (that machine, as since v0.65.0); the two new tests pass there. Log `../board/evidence/multi-pc-20261221/ark-0.69.0-verify.log` |
| Consumers | Desktop 0.35.0 pins this tag |

# Core 0.68.2 patch: fixes from a live check across two computers (2026-12-21)

| Item | State |
|---|---|
| Latest tag | v0.68.2 (2026-12-21), over v0.68.1 (05ee294). Worktree `ark-search-placed` (branch `search-placed`), owner OK 2026-12-21 ("saca el fix con el nuevo release", then "proba de todo ... con varios pcs") |
| Found | The owner: changing the model of a MacBook agent said "`chat_model_accounts` does not cross to another computer"; Search said "Some results are not available". A live bench (`../board/evidence/multi-pc-20261221/`: this Mac's Desktop plus a scratch Desktop on the MacBook over an SSH tunnel, Haiku and DeepSeek V4.1 Flash) found the rest |
| Change | cbe0f07 account calls cross for a held chat (ADR 0052 amendment); 5d89c73 and 6fb816d the window's own calls (groups, exchanges, contacts, Schedules, attention, lending) answer here while a held chat is shown, the Computer banner stays refused; ed9d9da, 5b9158c Search and the Chats menu (`agent_chats` window call); fdd80ba no exchanges read for a chat on another computer; edbf99a DeepSeek's `<｜DSML｜ calls>` markup |
| Tests | Each fails without its change: `places.rs` `the_model_picker_of_a_held_chat_reads_the_accounts_of_its_computer`, `the_sidebars_own_calls_answer_here_while_a_held_chat_is_shown`; `cli.rs` `opencode_calls_in_deepseeks_markup_come_back_as_ark_calls`; `agent-sidebar.test.mjs` 3 Search and Chats tests; `exchange.test.mjs` |
| Gates | qa (haiku): 1 blocker (Computer banner Stop ran on this computer), 1 major (a placed agent's chats asked here), should-fixes; all fixed with tests (6fb816d) |
| Live | Round 6: link, listing, Haiku chat on B, model picker, model change to DeepSeek, Search, a file and a schedule written on B by DeepSeek, Stop in 1 s, move to B and back, link cut and back: all pass. Not offered yet: an agent here handing work to an agent on a computer linked over SSH or address (only through a team's runtime, ADR 0140) |
| Release gate | Other MacBook (ulimit 10240): fmt, protocol, version 0.68.2, macOS 11, clippy pass; workspace tests pass but `ark-bench` `record_replay_and_faults_are_reproducible` (alone pass, card 54902b5d) and `places` `a_move_keeps_a_model_the_computer_offers` (alone pass), `resources_keep_the_opening_chat_location_after_the_window_moves` (that machine since v0.65.0); page suite 66 of 69 (the 3 known); notification 3 of 3; release build; simulated bench no delta. Here: node 45 of 45, WebKit 286 of 287 (1 skipped) |
| Fresh clone | `verify-release.sh v0.68.2` from GitHub on the other MacBook: fmt, protocol, version, macOS 11, clippy pass; tests stop at `places` `resources_keep_the_opening_chat_location_after_the_window_moves` (as since v0.65.0). Log `../board/evidence/multi-pc-20261221/ark-0.68.2-verify.log` |

# Core 0.68.1 patch: a computer's agents listed without a reload (2026-12-18)

| Item | State |
|---|---|
| Latest tag | v0.68.1 (2026-12-18), over v0.68.0 (50d27fc). Worktree `ark-alfred` (branch `relist-on-link`), owner OK 2026-12-18 ("hce lo q falte") |
| Found | The owner's ARK.app updated to 0.34.0 and the MacBook to 0.34.0: the sidebar stayed empty; after a reload it listed censu-ceo, engineer, engineer-2, de. The page lists agents at start, before the SSH tunnel answers, and never again on a link change |
| Change | `app.js`: an `attention` event with `linked` (a link came, went or changed state) also asks for the agents again (debounced 250 ms; the host asks computers at most every 2 s). Listing agents emits no `linked` event, so no loop |
| qa (haiku) | Pass after 1 major: a computer that answers within the 2 s pause after another was read was skipped (fixed: the pause holds only for computers already read); should-fix: a pure debounce starved under a stream of events (fixed: at most 250 ms after the first). Carded: rows of a link that goes down or is removed are not tested here |
| Tests | Page: "a computer that answers after the window opened brings its agents in without a reload" (timeout without the change), "link events every 100 ms still refresh the agents" (0 refreshes without), "an attention event that is not about a link leaves the agents alone". Rust: `places.rs` `a_computer_that_comes_up_right_after_a_listing_is_read_at_once` |
| Release gate | Other MacBook: fmt, version, clippy; `hub` 37 of 37; `places` 32 of 34 (the 2 known there: `a_move_keeps_a_model_the_computer_offers`, `resources_keep_the_opening_chat_location_after_the_window_moves`); page suite 66 of 69 (the 3 known); release build. Here: node 45 of 45, WebKit 281 of 283 (1 skipped; "primary controls have distinct targets" fails 3 of 3 on v0.68.0's page too, same run). Mutation: the new places test fails without the pause check. Logs `../board/evidence/ssh-agents-20261218/ark-0.68.1-*.log` |
| Fresh clone | `verify-release.sh v0.68.1` from GitHub on the other MacBook: fmt, protocol, version, macOS 11, clippy pass; tests stop at `places` `resources_keep_the_opening_chat_location_after_the_window_moves` (that machine, as since v0.65.0); the new test passes there |
| Live | The owner's ARK.app on Desktop 0.34.1: relaunched, it read the MacBook 10 s after start with no reload (mirror records rewritten), the sidebar lists the 4 agents |
| Consumers | Desktop 0.34.1 pins this tag (staged and notarized; promote to `latest` waits, card e01c5b65) |
| Also | Desktop does not update a computer on start, only on Add: the MacBook got 0.34.0 by hand (the app's program, signed ad hoc as `dev.aiark.desktop.computer`, launchd restart) |

# Core 0.68.0: agents made on a computer this window reaches, in its sidebar (2026-12-18)

| Item | State |
|---|---|
| Latest tag | v0.68.0 (2026-12-18), over v0.67.0 (9cace79). Worktree `ark-alfred` (branch `ssh-agents`), owner OK 2026-12-18 ("dale release y recpera") |
| Asked | The owner added the MacBook over SSH and saw none of its agents (de, engineer, engineer-2 live in its copy of a project of this Mac). Card 08547d95 |
| Change | Branch `ssh-agents` in worktree `ark-alfred`: `adopt_computers` asks every link that answers, once per runtime, never itself; `hub_agents {copies: true}` lists copies with `copy_of`; the asker skips the agents it placed. ADR 0139 amendment |
| Tests | `places.rs` `an_agent_made_on_the_server_is_listed_here_and_answers_from_there`, `a_computer_under_two_names_or_this_runtime_itself_lists_its_agents_once`; each part fails without its change (4 mutations). places 32 of 33 (the known machine-specific failure), hub 37 of 37, clippy clean |
| Real daemon | `hub_agents` on the MacBook (0.33.0) lists de, engineer, engineer-2; it leaves copies out until it runs this version |
| Gates | qa (haiku): 3 majors (local chat overwritten by a remote id, a link to itself, one computer under two names) fixed with tests; should-fix: field validation done |
| Release gate | On the other MacBook (ulimit 10240): fmt, protocol, version, macOS 11, clippy pass; workspace tests `--no-fail-fast` pass but `places` `resources_keep_the_opening_chat_location_after_the_window_moves` (that machine, as since v0.65.0); node 45 of 45; WebKit 278 of 280 (1 skipped; `agent-sidebar` "each agent ... opens its own Terminal": a ResizeObserver page error, 2 of 3 alone, as in v0.66.0; no page change here); page suite 66 of 69 (the 2 known plus `processes`, no Chrome there); notification 3 of 3; release build; simulated bench no delta. Logs `../board/evidence/ssh-agents-20261218/ark-0.68.0-ci-*.log` |
| Live | `agent_restore` brought back censu-ceo on the MacBook (claude:opus), owner OK |
| Next | Desktop 0.34.0 pins this tag; the MacBook updates when the app does |

# Core 0.67.0: fixes from the lead-agent tests (2026-12-18)

| Item | State |
|---|---|
| Latest tag | v0.67.0 (2026-12-18), over v0.66.0 (84b9a48). Worktree `ark-alfred` (branch `alfred`), owner OK 2026-12-17 ("arregla testea y release") |
| Asked | The owner's 9 points from testing a lead agent's bots through ARK. Specs `../board/evidence/alfred-migration-20261217/` (`spec-cambios-ark.md`, `ARK-MANUAL-TEST-REPORT.md`, `PLAN.md`) |
| Change | Model chain `a>b` and `ARK_MODEL_FALLBACK` (ADR 0158); DuckDuckGo HTML search by POST, `ARK_WEB_SEARCH`; OpenCode 1.x (no `--standalone`, 1.x config) and `deepseek-v4-pro`; `ArkCli::pick_default_model`; unattended budget, loop detector, daily cap, continuations (ADR 0154); browser accounts, lock, pacing, challenge stop (ADR 0155); `browser.upload` (ADR 0156); Computer unattended grant (ADR 0157); no typing into password fields |
| Gates | qa (haiku): L0 pass after 2 majors and should-fix, fixed; lanes A, B, C fail (5 blockers, 2 majors), fixed; recheck pass after 4 items, fixed with tests (lock files written whole and gated, day count saved under the state lock, grant check only in runs that carry one) |
| Live | Other MacBook, fresh stores: `ark-desktop -p` with `claude:sonnet`, OpenCode 1.19.5 `deepseek-v4.1-flash` and `deepseek-v4-pro`, a chain `no-such-model>claude:sonnet` answered by Sonnet; `-p` with no model on the default. DuckDuckGo POST 10 results. Not live: Instagram, WhatsApp, the real macOS screen with a grant |
| Release gate | On the other MacBook (ulimit 10240): fmt, protocol, version, macOS 11, clippy pass; workspace tests `--no-fail-fast` pass but `places` `resources_keep_the_opening_chat_location_after_the_window_moves` (that shell, as on v0.65.0 and v0.66.0); node 45 of 45; WebKit 279 of 280 (1 skipped; here `agent-sidebar` "⌘N" fails in a full run and passes alone, known); page suite 66 of 69 (the 2 known plus `processes`, no Chrome there); notification pass; release build; simulated bench same success, about 56 more tokens in agent workloads (new tool text), baseline regenerated. `the_window_adds_a_computer` fails with page tests on (ci.sh runs it skipped; no change here touches it; card). Log `../board/evidence/alfred-migration-20261217/logs/ark-0.67.0-ci-remote.log` |
| Fresh clone | `verify-release.sh v0.67.0` on the other MacBook from GitHub: fmt, protocol, version, macOS 11, clippy pass; tests stopped at `places` (`resources_keep_the_opening_chat_location_after_the_window_moves`, `a_move_keeps_a_model_the_computer_offers`: that machine, as on v0.66.0). A first run stopped at `ark-connect` `account_scopes_survive_restart_...` (reads its pid file before it is written; 3 of 3 alone), then the disk filled. Log `../board/evidence/alfred-migration-20261217/logs/ark-0.67.0-verify.log` |
| Consumers | Desktop 0.33.0 pins this tag (published 2026-12-18) |
| Known limits | `computer.keys` does not see the focused field; Windows upload has no inode check; browser challenges fail the run with "needs the person" (the attention list shows it), no screenshot push yet |

# Core 0.66.0: a document the chat names opens in a reader, with the open_chat live fixes (2026-12-17)

| Item | State |
|---|---|
| Latest tag | v0.66.0 (2026-12-17), over v0.65.0 (aca89c7). Carries the 0.65.1 fixes below (v0.65.1 was never tagged). Worktree `ark-agent-terminal` (branch `agent-terminal`), owner OK 2026-12-17 ("hazlo, pushea, y haz el release con los anteriores cambios juntos") |
| Asked | The owner (2026-12-17), with two Grok Bot screenshots: the clean reader Grok opens for a document its bot wrote |
| Change | 6e3cdbc, 516dc3e: `reader.js`; a link or file card of a Markdown, document or PDF file opens over the thread, title pill, close, the composer below; `ark.mountFile`; `ark:sent` from the composer. Other kinds keep the pane. ADR 0153, 0124 amendment |
| Tests | `chat-reader.test.mjs` 10 of 10 (5 of 5 failed before; the Esc, inert, view, title-click and dispose tests each fail without their part); WebKit suite 270 of 273 then the 2 failures alone: `primary controls have distinct targets` (known), `each agent ... opens its own Terminal` (ResizeObserver page error once, 3 of 3 alone) |
| Gates | qa (haiku) plan and design: pass after 2 blockers (Esc reaching the window, the asks tray), fixed. Implementation: pass after 1 blocker (Esc after a click on the title) and dispose, fixed with tests |
| Dogfood | Installed Desktop 0.31.1 `--serve` with `ARK_UI_WEB` at this tree on the live run 4 store: the Engineer's PLAN.md card opens the reader, no pane tab, no page error; light, dark, 700 px. `../board/evidence/chat-reader-20261217/shots/` |
| Release gate | `ci.sh` on the other MacBook with `ulimit -n 10240` (without it `hub.rs` failed 23 tests on "Too many open files"): fmt, protocol, version, macOS 11, clippy pass; workspace tests `--no-fail-fast` pass but `places` `resources_keep_the_opening_chat_location_after_the_window_moves` (that machine's shell, fails there on v0.65.0 too; one run also `a_move_keeps_a_model_the_computer_offers`); node 45 of 45; WebKit here 270 of 273 (above); page suite there 64 of 69: the 2 known, `analysis` and `restore` expected the pane for a Markdown card (updated, both pass), `processes` needs a Chrome the MacBook lacks; notification 3 of 3; release build; simulated bench same numbers as v0.65.1 (handoff 0.015303). Logs `../board/evidence/chat-reader-20261217/ark-0.66.0-*.log` |
| Fresh clone | `verify-release.sh v0.66.0` on the other MacBook from GitHub: fmt, protocol, version, macOS 11, clippy pass; tests stopped at `places` `resources_keep_the_opening_chat_location_after_the_window_moves`, the same zsh prompt output at the same line as on v0.65.0 there. Log `../board/evidence/chat-reader-20261217/ark-0.66.0-verify.log` |
| Consumers | Desktop 0.32.0 pins this tag (published 2026-12-17 20:30 UTC) |
| Next | Cards 4e9b7753 (reader tests for PDF and Word), 72f57bd6 (a tie answer on a continuation turn), c4484db6 (progress note language) |

# Core 0.65.1 patch, never tagged: the live check of agents.open_chat (2026-12-17)

| Item | State |
|---|---|
| Latest tag | None: these fixes ship in v0.66.0. Over v0.65.0 (aca89c7), owner OK 2026-12-17 ("release", then "dale proba" for the live check) |
| Found live | Engineer on `claude:opus`, "usá OpenCode DeepSeek V4 Pro": OpenCode serves `explabs/` and `opencode-go/deepseek-v4-pro`, the agent asked which. (1) The answer "Usá la de OpenCode Go." was refused 3 times. (2) DeepSeek wrote its calls as `<tool_calls><invoke ...>` text: refused, then nothing done; a bare `<invoke>` reached the chat as the answer. (3) An unreadable OpenCode reply failed the chat at once |
| Change | bc2fd38: the message an answer answers counts after a tie refusal (same chat, agent, own turn; ADR 0152 amendment); OpenCode reads DeepSeek's markup as calls, unmangles names and types values by schema for those calls only, and an unreadable reply is `Malformed` so the harness asks again (ADR 0050 amendment, echo risk accepted) |
| Tests | `open_chat.rs` 17 of 17 (2 new), `cli.rs` `opencode_calls_in_deepseeks_markup_come_back_as_ark_calls`; each part fails without its change (5 mutations) |
| Gates | qa (haiku) on each fix: pass after rechecks (last refusal, not any; no widening across chats or group turns; markup flag on the Rust side; malformed markup asked again). `scripts/ci.sh` on the other MacBook (this Mac had 14 GB free): fmt, protocol, version, macOS 11, clippy pass; workspace tests `--no-fail-fast` pass but `ark-ui` `places` `resources_keep_the_opening_chat_location_after_the_window_moves` (fails there on v0.65.0 too, 2 of 2: the MacBook's shell; passed on this Mac in v0.65.0's gate); release build; simulated bench no delta. Page tests not run (no page change). Logs `../board/evidence/multi-ai-handoff-20261215/ark-0.65.1-ci-remote*.log` |
| Live | 4 handoff runs and 2 quick questions through Desktop `--serve` on fresh stores: run 4 (all fixes) opened DeepSeek V4 Pro on OpenCode Go on the answer, DeepSeek wrote slug.js and ran `node --test` (7 of 7), the Engineer reviewed and ran them again; quick questions opened nothing. `../board/evidence/multi-ai-handoff-20261215/README.md` |
| Seen, not changed | The one-line progress note came in English in a Spanish chat |

# Core 0.65.0: an agent opens another chat of itself on another model (2026-12-17)

| Item | State |
|---|---|
| Latest tag | v0.65.0 (2026-12-17), over v0.64.1 (500fd71). Worktree `ark-agent-terminal` (branch `agent-terminal`), owner OK 2026-12-17 ("release") |
| Asked | The owner (2026-12-15): a bot plans on one model and hands the build to another (OpenCode DeepSeek V4) in another chat of the same bot, no questions in Auto, only when asked |
| Change | `agents.open_chat {model, title, brief}`, `ark_model::match_ready`, `TaskSpec.opened` (Breaking: new public field), a non-default chat's own model, the `handoff` bench workload, ADR 0152 (amends 0109, 0118, 0123, 0126, 0144) |
| Gates | qa plan/design and implementation: pass after fixes, each with a test that fails without it. ci on the change: fmt, protocol, version, macOS 11, clippy, workspace tests but `ark-bench` `record_replay_and_faults_are_reproducible` (twice under load, 0 of 21 reproduced, card 54902b5d), node 45 of 45, WebKit 261 of 262 (the known "primary controls have distinct targets"), page suite 67 of 69 (the 2 known), notification 3 of 3, release build, simulated bench success 1 to 1, cost per success +0.0% against the regenerated baseline |
| Release commit | Version files only over the gated change: `check-version.sh`, fmt. The full check runs in the fresh clone (`verify-release.sh v0.65.0`) |
| Not proven | A live model calling `agents.open_chat` (card 33faabf5). `../board/evidence/multi-ai-handoff-20261215/README.md` |

# Core 0.64.1: a project is the folder its agents work in (2026-12-15)

| Item | State |
|---|---|
| Latest tag | v0.64.1 (2026-12-15), over v0.64.0 (3ed2d90). Worktree `ark-agent-terminal` (branch `agent-terminal`), owner OK 2026-12-15 ("dale arreglalo") |
| Asked | The owner on Desktop 0.31.0: agents in their own folders, no project line. Their 5 agents sit in one top project ("Personal"), each with its own folder (qendaweb x2, redagro, FeastQR x2); the line grouped by top project |
| Change | 12fb4ec: `sidebar.js` `projectOf` (the row's `folder` names the project), the line always shows, a pick keeps `{id, name, project, folder, fresh}`, + passes `location.folder`, Schedules of a pick list only its agents'. ADR 0112 amendment. Desktop gives the new agent that folder (`agent_folder`) |
| Tests | `agent-sidebar.test.mjs` 70 of 70 (6 new; each new rule's test fails without it); Desktop `new-agent-sheet` 9 of 9 (2 new) |
| Gates | qa (haiku): pass after 4 majors (stale pick, shared folder, Desktop failure path, dogfood), fixed with tests |
| Dogfood | Desktop debug build, `ARK_UI_WEB` at this tree, `--serve` on a copy of the owner's store: menu All, FeastQR, qendaweb, redagro; + in qendaweb made an agent in `~/projects/qendaweb`. `../board/evidence/project-folders-20261215/` |
| Release gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on 6eb5b19: fmt, protocol, version, macOS 11, clippy pass; tests stopped at `ark-model` `bounded_output_and_missing_url_fail_without_waiting_for_attempt_expiry` (timing, 3 of 3 alone; `ark-model` unchanged since v0.64.0). The rest with ci.sh's commands: workspace tests `--no-fail-fast` pass but `ark-store` `output_publication_recovers_before_and_after_process_exit` (3 of 3 alone, crate unchanged); node 45 of 45; WebKit 260 of 262 (the known "⌘N, the tile menu and /new" and "primary controls have distinct targets", both pass alone); page suite 67 of 69 (the 2 known); notification 3 of 3; release build; simulated bench no delta. Logs `../board/evidence/project-folders-20261215/ark-0.64.1-*` |
| Fresh clone | `verify-release.sh v0.64.1`: fmt, protocol, version, macOS 11, clippy pass; tests stopped at `ark-model` `invalid_url_hits_the_start_deadline_and_reaps_descendants` (card 6cc8e9b5; 3 of 3 alone in the clone; `ark-model` unchanged since v0.64.0). The release tree passed every other workspace test, the release build and the bench on the same code. Log `../board/evidence/project-folders-20261215/ark-0.64.1-verify.log` |
| Consumers | Desktop 0.31.1 pins this tag (published 2026-12-16 01:45 UTC) |

# Core 0.64.0: an agent's chats at work in sight, Worked for, the Terminal where the agent runs (2026-12-15)

| Item | State |
|---|---|
| Latest tag | v0.64.0 (2026-12-15), over v0.63.9 (cd06480). Worktree `ark-agent-terminal` (branch `agent-terminal`), owner OK 2026-12-15 ("mandemos el release con todo junto") |
| Asked | The owner (2026-12-15): the Terminal of a local agent in an ARK Cloud project said "ARK Cloud is not set up here"; then, after another product's release with bots running several threads at once: the same job, cleaner, "hace todos estos cambios en la misma rama. y mandemos el release con todo junto" |
| Change | 375755d: `project_terminal_open` takes `agent`; a live local agent opens here in its own folder; the page sends the agent on screen and gives each its own Terminal tab. Then: `agents {all}` rows carry `live` (`agent_threads_with`, tasks read once per project); the sidebar lists two or more live chats under their agent (a tile's after the tiles, with its face), waiting first; the row's line says Needs you, Working, n working; a finished turn with steps says "Worked for 1m 12s" and opens them. ADR 0112, 0131, 0150 amendments |
| Cut | A computer mark in an agent chat's composer (BRAND 13 puts it on the agent's page); a recommended answer (ARK has no tool that asks with choices: card); helpers under their starter; a model mark per chat |
| Tests | Terminal: `agent_files.rs` and 2 page tests. Threads: `orchestration.rs` `an_agent_row_lists_its_chats_at_work_and_drops_them_when_they_end` (failed: no `live`); `agent-sidebar.test.mjs` 4 tests and 3 shots, `work-lines.test.mjs` Worked for (all 4 fail on the v0.63.9 page); Desktop `agent-conversation.test.mjs` elapsed |
| Gates | Terminal: qa twice, majors fixed. Threads: plan and design gate fail (3 blockers, 4 majors), implementation gate pass after 3 majors (a Working line with no listed chat, ⌘1 to ⌘9 on sub-rows, a Worked for line on a review-only turn), each fixed with a test that fails without it. Triage in `../board/evidence/orca-threads-20261215/PLAN.md` |
| Release gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` at load average about 5: fmt, protocol, version, macOS 11, clippy pass; tests stopped at `ark-model` `invalid_url_hits_the_start_deadline_and_reaps_descendants` (3 of 3 alone, card 6cc8e9b5). The rest with ci.sh's commands: workspace tests with `--no-fail-fast` found the phone route returning `live` (protocol fixture test), fixed in 7911ea0; node 45 of 45; WebKit 255 of 257 (the known "⌘N, the tile menu and /new" and "primary controls have distinct targets", both pass alone); page suite 65 of 69: the 2 known plus `stream` and `rejoin`, which now see the Worked for line (4661484, both pass); notification 3 of 3; release build; simulated bench no delta. Desktop UI tests against this page: 428 of 430 (a stale lock and a missing `gen/schemas` file, not the page). Logs `../board/evidence/orca-threads-20261215/ark-0.64.0-*.log` |
| Dogfood | Desktop debug build patched to this tree, `--serve` on a copy of the owner's store: the Terminal of engineer---aquenda opens in `~/projects/qendaweb`; its chat shows "Worked for 1m 36s", "1m 12s", "29s", "11s", a click opens its steps, no page error. `../board/evidence/agent-terminal-20261215/`, `../board/evidence/orca-threads-20261215/shots/` |
| Fresh clone | `verify-release.sh v0.64.0`: fmt, protocol, version, macOS 11, clippy pass; tests stopped at `ark-orchestrate` `automation_schedule_cutover_skips_unadmitted_old_slot_with_same_when` (a 5-minute clock boundary, 3 of 3 alone, card e1a488b8). The release tree passed every workspace test, the release build and the bench on the same code. Log `../board/evidence/orca-threads-20261215/ark-0.64.0-verify.log` |
| Consumers | Desktop 0.31.0 pins this tag (published 2026-12-15) |
| Not proven | Live chats under an agent with real running chats in the app (no live model run; the host test drives two real chats waiting on approvals) |

# Core 0.63.9: Schedules, Projects, waiting chats first (2026-12-15)

| Item | State |
|---|---|
| Latest tag | v0.63.9 (2026-12-15), over v0.63.8 (5ccd977). Worktree `ark-threads` (branch `agent-threads`), owner OK 2026-12-15 ("once done and reviewed send update and release") |
| Asked | The owner (2026-12-14, 2026-12-15): one view of all schedules (view, edit, pause, run, delete, create); projects as folders with several agents, optional in the sidebar; better ways to find an agent's chats. Minimal, Grok-like |
| Change | 3fbbe43. `schedules.js` view on the window call `folder_schedule` (ADR 0151; `Orchestrator::schedule_within`, `default_thread`); the sidebar project line (`sidebar.js`, New project, Schedules follows the pick); chats waiting then working first (`app.js` `waitingFirst`) |
| Found in the real app | The first run in the Desktop debug build: the view's chat-scoped resource calls had no chat and the host refused every one (now `folder_schedule`); a words-only edit rewrote the schedule's time zone (now kept); the project button stretched across the sidebar |
| Tests | Rust: `the_folder_schedule_call_lists_pauses_runs_deletes_and_refuses_what_is_not_there`, `a_window_makes_and_changes_schedules_within_its_limits` (the 50 cap race failed before `schedule_within`); orchestration 22 of 22, scope 13 of 13, clippy clean. Page: node 45 of 45, WebKit 247 of 247 |
| Gates | qa design: pass after fixes. qa implementation (haiku): fail, fixed; recheck fail (3 blockers: host path untested for list to delete, a folder's load error swallowed, a stale delete retried forever), fixed with tests that fail without them; recheck pass |
| Dogfood | Desktop debug build patched to this tree on a fresh store: list, edit, New, Delete, Undo, Delete running out, the project menu and pick. `../board/evidence/agent-suite-20261215/shots/dogfood-*.png` |
| Release gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` at load average 20 to 40: fmt, protocol, version, macOS 11, clippy, workspace tests pass; node 45 of 45; WebKit 245 of 247: "⌘N, the tile menu and /new" (4 of 4 alone) and "primary controls have distinct targets" (2 of 3 alone, fails on v0.63.8 too). The rest by hand with ci.sh's commands: page suite 67 of 69 (the 2 known), notification 3 of 3, release build, simulated bench no delta. Logs `../board/evidence/agent-suite-20261215/ark-0.63.9-*` |
| Fresh clone | `verify-release.sh v0.63.9`: fmt, protocol, version, macOS 11, clippy pass; tests stopped at `ark-model` `invalid_url_hits_the_start_deadline_and_reaps_descendants` (card 6cc8e9b5; 3 of 3 alone in the clone; `ark-model` unchanged since v0.63.8). The release tree passed every workspace test, the release build and the bench on the same code |
| Consumers | Desktop 0.30.8 pins this tag (published 2026-12-15) |

# Core 0.63.8 patch: opening an agent on another computer (2026-12-15)

| Item | State |
|---|---|
| Latest tag | v0.63.8 (2026-12-15), over v0.63.7 (8e7a4dd). Worktree `ark-threads` (branch `agent-threads`), owner OK 2026-12-15 |
| Found from | The owner on Desktop 0.30.6: censu-ceo (moved to the MacBook, which often does not answer) said "No such agent"; back to the agent before, "Could not open". Reproduced with the installed 0.30.6 `--serve` on a copy of their store |
| Cause | `openEntry` asked the far computer for a local agent's chats; `arriveAt` refused a runtime change; `openAgentChat` waited the whole 5 s `open_session`; a late `held_open` summary took the window back |
| Change | `app.js`: `homeFor` and `arriveAt` go back to this computer's folder; one `opens` counter, the latest click wins; the agent shows once the window is on the chat. `held.rs` `held_open`: emits at once when the computer is away, and only while the chat is still held |
| Tests | `places.rs` `a_late_open_of_an_away_chat_does_not_take_the_window_back` (fails without each half); `agent-sidebar.test.mjs` two tests (fail without app.js). `a_move_drops_a_model_the_computer_does_not_offer` uses `fake_ollama` |
| Gates | qa (haiku): fail (3 blockers), fixed; recheck pass after the Desktop half showed "can't be reached" from the summary |
| Release gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` at load average 40 to 60 (another project): fmt, protocol, version, macOS 11, clippy pass; tests stopped at `ark-interact` `exchanges` (order tie, 3 of 3 alone). The rest with `--no-fail-fast`: node 45 of 45, WebKit 231 of 231, page suite the 2 known, release build, simulated bench no delta; `places` `a_move_drops_a_model_the_computer_does_not_offer` (B's model list reads this Mac's Claude and Codex sign-ins in 2 s against a 3 s limit; fails alone at load 60, as in v0.63.7's gate) and `serve` `route_models_create_and_change_are_typed_idempotent_and_durable` (2 of 3 alone). Logs `../board/evidence/agent-open-20261215/ark-*.log` |
| Fresh clone | `verify-release.sh v0.63.8`: all checks passed (`../board/evidence/agent-open-20261215/ark-0.63.8-verify.log`) |
| Consumers | Desktop 0.30.7 pins this tag (published 2026-12-15) |

# Core 0.63.7 patch: a running new chat is listed, Search without deleted folders (2026-12-14)

| Item | State |
|---|---|
| Latest tag | v0.63.7 (2026-12-14), over v0.63.5 (5ef9d84). v0.63.6 is skipped: branch `prodready` holds an unpushed local tag of that name (1164e34), never to be pushed; that branch takes the next version. Worktree `ark-threads` (branch `agent-threads`) |
| Found from | The owner on Desktop 0.30.5: started a new chat with an agent while another chat worked, went back, could not reach the new one; Search showed chats of deleted agents. Reproduced with the installed 0.30.5 `--serve` on a copy of their store |
| Cause | `threads.rs` `agent_threads` dropped a non-default chat with no turn before looking at running tasks. `app.js` unscoped Search listed every folder's ARK chats (hidden folders too, and with no ARK tile) and no agent chats |
| Change | Worktree `ark-threads`. A chat with a running turn is listed; Search lists shown agents' chats (face, name, Working), skips hidden folders, lists ARK chats only with an ARK tile |
| Tests | `tests/threads.rs` `one_conversation_queues_its_own_tasks` (failed before: 0 rows), `an_empty_chat_is_unlisted_and_a_stopped_first_turn_keeps_its_chat`; `agent-sidebar.test.mjs` two Search tests (failed before). Dogfood: Desktop debug build patched to this tree on the store copy, `../board/evidence/agent-chats-20261214/search-after.png` |
| Gates | qa (haiku): pass, should-fixes done |
| Release gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` at load average 50 to 100 (another project's renders): fmt, protocol, version, macOS 11, clippy pass; tests stopped at `places` `a_move_drops_a_model_the_computer_does_not_offer` (30 of 30 alone). The rest with `--no-fail-fast`: workspace tests pass; node 45 of 45; WebKit 228 of 230 (`agent-sidebar` "⌘N, the tile menu and /new" fails 2 of 4 runs on v0.63.5 too, 38 of 38 alone); page suite: the 2 known plus `closing_a_setup_sheet_while_it_opens_closes_the_late_terminal` (passes alone); notification pass; release build; simulated bench no delta |
| Fresh clone | `verify-release.sh v0.63.7`: fmt, protocol, version, macOS 11, clippy pass; tests stopped at `ark-model` `cancellation_and_idle_timeout_release_a_silent_go_stream` (timing under load 100, 3 of 3 alone in the clone). Logs `../board/evidence/agent-chats-20261214/ark-0.63.7-*.log` |
| Consumers | Desktop 0.30.6 pins this tag (published 2026-12-15) |
| Next | Features planned in `../board/evidence/agent-chats-20261214/FEATURES.md` (Schedules view, chat finding, Projects: owner picks A or B) |

# Core 0.63.5 patch: readiness review, ARK items (2026-12-10)

| Item | State |
|---|---|
| Latest tag | v0.63.5 (2026-12-10), over v0.63.4 (f339666). Worktree `ark-ready` (branch `ready-1209`). Page JS and CSS only |
| R6 | `failure.js` `plainFailure` maps sign-in, limit, outage, unreadable reply and any other raw shape (`provider:`, `serde:`, JSON braces) to one plain line; the notice shows Choose model only where picking another model helps. `cli.rs` unchanged |
| R22 | `devices.js`: a runtime with an `entry` in `/session` hides "Notifications on this device" and keeps the pairing code |
| L7 | `.asks` sits above the composer by its measured height (`--dock-h` from `chat-surface.js`), not a fixed 108px |
| Words | "Your work is saved." (app.js). No other page string says "session" outside Advanced. `computers.rs:743` says "the session travel over it" (Rust, not changed) |
| A12 | Not ARK's page: the default comes from `ArkUi::theme` (Rust) and Desktop sets `Theme::Light` (`ark-desktop/src/main.rs:536`). A fronted runtime starting dark is a Desktop change |
| Tests | New `tests/web/failure.test.mjs` (17), `dogfood-fixes` and `live-audit` extended. Node suite 262 tests: 259 pass with the 2 files that need `--experimental-vm-modules` (pass with it); `icons-family` fails the same on v0.63.4. No Rust built or run |

# Core 0.63.4 patch: notifications seen with the sidebar hidden (2026-12-08)

| Item | State |
|---|---|
| Previous tag | v0.63.4 (2026-12-08), over v0.63.3 (ef67ae2). Worktree `ark-topbar` |
| Why | Second review (sonnet): with the sidebar closed or compact (phone) the Notifications button was out of sight and nothing else said work waited |
| Change | `#reveal-sidebar[data-waiting]` shows the same dot as `data-attention` while a row waits; the list is clamped inside the window. Page JS and CSS only |
| Tests | Page scenario `waiting` checks the dot with the sidebar closed (fails without the change) and none once cleared. Page suite 67 of 69 (the 2 known), node 45 of 45, WebKit 204 of 206 (1 skipped; `primary controls have distinct targets` fails on v0.63.1 too). Logs `../board/evidence/notify-offline-20261208/ark-0.63.4-*.log` |

# Core 0.63.3 patch: a held Send reads as off (2026-12-08)

| Item | State |
|---|---|
| Latest tag | v0.63.3 (2026-12-08), over v0.63.2 (c086661). Worktree `ark-topbar` |
| Why | Desktop's offline chat holds Send (`submitDisabled`), but Send looked ready: core had no disabled style. Desktop may not restyle the chat (its `agent-chat-parity` test) |
| Change | `.send:disabled` at 0.35 opacity, no press scale. CSS only |
| Tests | Desktop `agent-threads` offline test reads Send's settled opacity: fails on v0.63.2's page, passes on this one. ARK node and WebKit fixtures 205 pass; page suite 67 of 69 (the 2 known). Rust code unchanged since v0.63.2. Log `../board/evidence/notify-offline-20261208/ark-0.63.3-page.log` |

# Core 0.63.2: notifications behind a button (2026-12-08)

| Item | State |
|---|---|
| Latest tag | v0.63.2 (2026-12-08), over v0.63.1 (ede00ce). Released from worktree `ark-topbar` (branch `topbar`, off origin/main) |
| Why | The owner's screenshot of Desktop: two failed "Hi" rows stacked bottom right over the chat, "cluttering and noisy" |
| Change | ADR 0043 amendment: failure and result rows sit in a list opened from a Notifications button left of Search; the button shows only while something waits, with the count. Questions stay as cards over the composer. `popover()` keeps a menu open on a click inside its anchor's children |
| Tests | Page scenario `waiting` (renamed `work_that_waits_for_the_person_sits_behind_the_notifications_button`): no rows over the chat, count 4, the button left of Search, list closes when a row opens a chat, button hidden when nothing waits. Screenshots `../board/evidence/notify-offline-20261208/` |
| Release gate | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh`: fmt, protocol, version, macOS 11, clippy pass; it stops at `ark-model` `invalid_url_hits_the_start_deadline_and_reaps_descendants` (fails in every full crate run on this Mac, passes alone 3 of 3, `ark-model` identical to v0.63.1; card 6cc8e9b5). The rest with `--no-fail-fast`: node pass, WebKit 204 of 206 (1 skipped; `primary controls have distinct targets` fails on v0.63.1 too and passes alone), page suite: the 2 known plus `a_schedule_made_in_the_chat_survives_a_kill_and_runs_at_its_time` (ran 209 s late under load, passes alone), notification pass, release build pass, simulated bench no delta. Logs `../board/evidence/notify-offline-20261208/ark-ci*.log` |
| Review | qa (haiku): pass; its Desktop blocker (Stop from a stale graph) fixed in Desktop 1fb34b1; the 99+ nit in 20a71e0 |
| Consumers | Desktop 0.30.0 pins this tag |

# Core 0.63.1: one chat per window (2026-12-08)

| Item | State |
|---|---|
| Latest tag | v0.63.1 (2026-12-08), over v0.63.0 (de2f88b; its storage cleanup swallowed an error, found by the vstack slop gate), over v0.62.1 (1f58f86). Released from worktree `ark-topbar` (branch `topbar`, off origin/main) |
| Why | The owner: chat tabs did not fit beside the sidebar's Search and + (keep those), and clicking the title to rename broke the bar. Reproduced on Desktop 0.29.0 with a copy of their store |
| Change | ADR 0150 (supersedes 0068, amends 0063): no strip of open chats, no split, no drag out to a window (`ark_detach_chat` removed); the capsule always shows face and name; no rename on a title bar double-click (details pane Name row renames); saved tab and split keys cleared once |
| Tests | New `project-work` test (fails on v0.62.1: "no tabs of open chats"); `chat-workspace-polish` page scenario rewritten; split-only tests removed (spatial layouts, split drafts, split pictures, split dictation). Node 45 of 45, WebKit fixtures pass (`primary controls have distinct targets` flaky, fails the same on v0.62.1) |
| Review | qa implementation gate: pass after one blocker check (detached boot) and should-fixes; fixed in ec2d093 |
| Evidence | `../board/evidence/topbar-20261208/` (before and after screenshots) |
| Consumers | Desktop 0.30.0 pins this tag |

# Core 0.62.1: one place for the person's agents and models (2026-12-04)

| Item | State |
|---|---|
| Latest tag | v0.62.1 (2026-12-04), over v0.62.0 (ffebbdb, a debug build overflowed the stack in `places a_move_keeps_a_model_the_computer_offers` on this Mac; 955241a splits `Host::call` and `resource_call`), over v0.61.0 (bf685ef). Released from worktree `ark-oneplace` (branch `one-place`, off origin/main) |
| Pieces | No new chat on the team or a joined computer, approvals from a joined computer offer once or no (8b9c0cc). A phone opens a result of a mirrored agent (de1c6db). `Host::busy` and a `busy` event so an app keeps the computer awake (62d8764). Files, Terminal and Browser of an agent open from any device of the team (5813b61, ADR 0138, 0147). A runtime uses a model a joined computer lends (1124d01, 6399598, ADR 0149). OpenCode CLI provider (31e8494). Review fixes (c82f391, 14944a0, 635a2e9): Leave drops the hub's subscriptions, a lent call counts when it starts, only offered models are lent, an unreadable switch reads as off, pictures and agent chat files follow the far computer's ARK version |
| Decision kept | One Terminal everywhere: a hub opening the Terminal of an anchored project gets the person's own project Terminal, scrollback included. Terminals of other projects never reach the hub |
| Review | qa implementation gate: pass after should-fixes, `../board/evidence/one-place-20261203/REVIEW-IMPL.md`. All seven fixed |
| Waits | Desktop 0.29.0 pins it. The Cloud slot image follows. The owner's vendor-terms OK (board card cdd45813) for lending Claude Code, Codex and OpenCode sign-ins. Live checks with a real Claude Code, Codex and OpenCode on two Macs |
| Checks | `scripts/ci.sh` on the other MacBook (ulimit -n 10240; `the_native_screen_lists_apps_and_reads_the_front_window` needs a screen and passes here); page tests here: 68 pass, `an_apps_conversation_draws_exactly_as_the_chat` and `primary_buttons_read_in_light_and_dark_with_any_accent` fail as at v0.61.0 (card 787801b6). Evidence `../board/evidence/one-place-20261203/` |
| Not proven | A live lent call on a real plan; two real Macs and a hub restart |

# Core 0.61.0: a work root for hosted runtimes, no runtime credentials in children (2026-12-02)

| Item | State |
|---|---|
| Latest tag | v0.61.0 (2026-12-02), over v0.60.1. Released from worktree `ark-cloud-folders` (branch `cloud-folders`, off origin/main) |
| Why | The owner on ARK Cloud: agents had no folder, so the Terminal and Files did not work, and a shell could read the runtime's model key and secrets key. Plan and evidence: `../board/evidence/cloud-folders-provider-20261202/` |
| Change | ADR 0148. `ArkUi::work_root(dir)`, `Engine::set_work_root`: top-level projects get `<dir>/<clean name>` (id suffix on a collision or a non-empty folder), `workspace` and `agent_folder` refuse outside it, the Terminal opens in the default folder, orphans work in `<dir>/.unowned/<id>`, uploads keep a reserved folder. `ark_os::process::std_command` and `command` remove `ARK_SECRETS_KEY`, `ARK_ACCOUNT_*` and endpoint key variables; the Terminal, ark-proc, ark-tools subprocess and MCP, model CLIs, ssh use them |
| Tests | `crates/ark-runtime/tests/work_root.rs`, `crates/ark-ui/tests/work_root.rs`, a child-env test per spawn site; each failed without its change (mutation checked), see the plan's evidence |
| Gates | qa (haiku): plan fail (7 findings) then revised; implementation fail (4 majors, 7 should-fix), all fixed; recheck pass. Dogfood on a real `--serve --tokens` server with a slot's variables: `../board/evidence/cloud-folders-provider-20261202/dogfood/README.md` |
| Consumers | Desktop 0.27.0 sets `work_root(<store>/projects)` with `--tokens` and pins this tag; the Cloud slot image follows |

# Core 0.60.1 patch: computer menu names line up (2026-12-02)

| Item | State |
|---|---|
| Previous tag | v0.60.1 (2026-12-02), over v0.60.0. Released from worktree `ark-places-menu` (branch `places-menu`, off origin/main) |
| Why | The owner's screenshot of Desktop's Details pane: in the Computer menu, "This Mac" sat in the middle, "macbook" at the right edge. `.menu-item` uses `justify-content: space-between`, which `.places-pop .place-item` never overrode |
| Change | `.places-pop .place-item` starts at the left; the name (not the icon, not "Not answering") takes the free space |
| Tests | page `places` scenario: each name starts within 12 px of its icon (63 and 170 px on v0.60.0) |
| Consumers | Desktop adds `places-pop` to its Details pane Computer menu and pins this tag |

# Core 0.60.0: agents share the board, Tasks in the side pane menu (2026-12-02)

| Item | State |
|---|---|
| Previous tag | v0.60.0 (2026-12-02), over v0.59.0. Released from worktree `ark-tasks-menu` (branch `tasks-menu`, off origin/main) |
| Change | An agent's turns (chat, delegated, started, scheduled; not automation steps) are offered `board.list`, `board.add`, `board.update` as far as its `tools` allow. It changes only items it owns or nobody owns (taking them, checked in the work transaction), gives items only to itself or the person, cannot change the state of an item a task works on, and an agent named user, you, person or chat gets no board. Short fixed descriptions for agents (no live summary). ADR 0023 amendment. The side pane menu lists Tasks (the board) and no longer Processes |
| Tests | `tests/board.rs` `agents_share_the_board_and_change_only_their_own_items`, `an_agent_on_the_board_keeps_to_its_place`; `conversation_tests.rs` automation step has no board; page suite `board` and `processes` scenarios check the menu. Each fails without its change (mutation checked) |
| Bench | Simulated: success unchanged, cost per success +0.1% (the board line in agents' capability index; `board` workload +6.6% from simulated cache writes, tokens unchanged, request not isolated). Baseline regenerated |
| Gates | qa (haiku): fail (1 blocker: an agent named `user` acted as the person; 2 majors: a refused add left a board, an agent changed the state of an item its task works on), all fixed with tests; recheck pass after should-fixes (partial add, automation test, case), done |
| Not verified | A live model using the board actions; Desktop pins v0.59.0, so the menu and the board for agents reach the app with its next pin |

# Core 0.59.0: one team when signed in, plan steps H1 and H2 (2026-11-30)

| Item | State |
|---|---|
| Latest tag | v0.59.0 (2026-11-30), over v0.58.1 (9e2611c). Branches `hub-h1` and `hub-h2`, released from a scratch clone of origin/main. Plan: `../board/evidence/one-team-sync-20261129/H2-H5-PLAN.md`, sections 2 and 6 |
| Change | ADR 0147: dial version 2 (the hub answers `ark-dial: 2`, the computer then opens odd streams, 32 at most), member scope, the hub as a place on the computer with `adopt` and `mirror_op`, sends keep their request id, answers once or no and never for work the same computer started, the dial credential in `Secrets`, redial 15 s, a window dials when a membership appears, `computers.account_hub`, hub text capped in the sidebar |
| Protocol | The hub reports dial version 2 (`dial::PROTOCOL`). The slot's `ARK_HUB_PROTOCOL` follows it |
| Tests | `dial.rs` units, `member_scope.rs` units, `tests/hub.rs` (team, sends, scope through a real stream, answers, leave and remove, credential, `account_hub`), page: `text.test.mjs`, `computers-account-hub.test.mjs`, a team row in `agent-sidebar.test.mjs` |
| Not proven here | The WebSocket and `ark-dial: 2` through hub.aiark.dev (Cloudflare and ark-hub), two real Macs, a hub restart (dim then back within 15 s), the desktop window's lazy dial (`dial::once_joined` is unit tested; the Tauri wiring needs a real window) |
| Next | Desktop 0.25.0 (H3, H5) pins v0.59.0; slot image from it with `ARK_HUB_PROTOCOL=2`; ark-cloud H4 host steps; H7 on real devices |

# Core 0.58.1 patch: live audit fixes (2026-11-29)

| Item | State |
|---|---|
| Previous tag | v0.58.1 (2026-11-29), over v0.58.0 (a965baf). Branch `live-fixes`, released from a scratch clone of origin/main |
| Change | LIVE.md L1 to L8 (`../board/evidence/product-audit-20261129/LIVE.md`): approval choices Allow, Not now, small "Always allow this"; the tray keeps room at each thread's end; stored turns hold the request, never the brief; a tool call written as text is an unusable reply (ADR 0050 amendment); paragraph break between calls' text; lists keep numbers; one greeting, no email as a name; `from` on chatView turns; helper display titles; Permissions, `/grants`, `/processes` words |
| Tests | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` on the release tree: fmt, protocol, version, macOS 11, clippy, workspace tests 1904 passed (17 ignored; the 2 failures are the page suite's), node 41 of 41, WebKit 211 of 212 (1 skipped), page suite 67 of 69 (the 2 known: `an_apps_conversation_draws_exactly_as_the_chat`, `primary_buttons_read_in_light_and_dark_with_any_accent`); then with ci.sh's commands `desktop_notification` 3 of 3, release build, simulated bench (no regression, cost/success -0.0%). The first gate stopped at 5 GB free disk. Each fix has a test that fails without it. qa (haiku): blocked on a JSON false positive in the tool-call-as-text rule, fixed (offered tools only) with most should-fix items |
| Consumers | Desktop 0.24.1 pins v0.58.1 with the Desktop half (Choose an AI, New agent sheet, `from`, pets, chat seen) |

# Core 0.58.0: phone notifications on the relay's generic path, set by the app (2026-11-29)

| Item | State |
|---|---|
| Latest tag | v0.58.0 (2026-11-29), over v0.57.2 (caa3d38). Branch `push-p2` rebased onto v0.57.2, released from a clone of origin/main. Plan: `../board/evidence/one-team-sync-20261129/PLAN.md`, P2; relay: P1 (ark-cloud `push-p1`) |
| Change | `native_push.rs` posts to `/v1/self-hosted-push/deliveries/{id}`; `Host::set_native_push_relay(origin, route_id) -> anyhow::Result<()>` and `clear_native_push_relay()` replace the `ARK_NATIVE_PUSH_*` variables; the 31-day limit is gone (cap 90 days, the relay's). A registration is bound to its relay origin; clearing stops waiting sends. ADR 0059 amended |
| Tests | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh` steps on the release tree: fmt, protocol, version, macOS 11, clippy, workspace tests 1831 passed 0 failed (17 ignored), node 36 of 36, WebKit 208 of 209 (1 skipped; one earlier run timed out once in agent-sidebar `⌘N, the tile menu and /new`, it passed 3 of 3 alone and on the next full run), page suite 67 of 69 (the same 2 known as v0.57.2), `desktop_notification` 3 of 3, release build, simulated bench (no regression). The disk filled during the full run's page build, so the page, notification, release and bench steps ran separately with ci.sh's commands. native_push 20 of 20; 3 new tests (origin switch, pre-amendment registration, clear during a pass) fail without the fix. qa: pass with should-fix (origin binding, clear during a pass, a consumer named in a comment, changelog); all fixed |
| Consumers | Desktop pins v0.58.0 and calls `set_native_push_relay` on its signed-in listener at every start, `clear_native_push_relay` on sign-out (P3). The stale branches `origin/codex/native-push` and `origin/wip/ark-native-push` are deleted on the remote by the owner |

# Core 0.57.2 patch: the window follows Grok's patterns (2026-11-29)

| Item | State |
|---|---|
| Latest tag | v0.57.2 (2026-11-29), over v0.57.1 (b0336e0). Released from worktree `ark-ui-audit` (branch `ui-audit`) |
| Why | The owner's UI audit (`../board/evidence/ui-audit-20261129/README.md`, findings 1 to 12) against ark-site BRAND.md section 13 (ark-site ADR 0011) |
| Change | Title bar: one name capsule (face and name, opens the details) and a round chats button; options only with entries; layers glyph for the side pane menu. Details one grouped card, no lone tab. File cards by kind, images as themselves. Send appears with text in `--send-tint`. Plugins capsules. Search faces. `ark.action` `danger`, `ark.searchSource` `face` |
| Tests | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh`: fmt, protocol, version, macOS 11, clippy, workspace tests, node 36 of 36, WebKit 208 of 209 (1 skipped), page suite 67 of 69 (the 2 known: `an_apps_conversation_draws_exactly_as_the_chat`, `primary_buttons_read_in_light_and_dark_with_any_accent`), `desktop_notification`, release build, simulated bench. New: danger ordering and file names in `context-menu.test.mjs`. qa (haiku): pass after 8 should-fix, all fixed. Screenshots in `../board/evidence/ui-audit-20261129/compare/` |
| Consumers | Desktop moves its pin to this tag |

# Core 0.57.1 patch: a page through a proxy loads on the first try (2026-11-28)

| Item | State |
|---|---|
| Latest tag | v0.57.1 (2026-11-28), over v0.57.0 (93e66a3). Released from worktree `ark-release` (branch `patch-0.57.1`) |
| Why | Card e4d8ca24: about 1 fresh browser link in 2 to the owner runtime (Cloudflare tunnel, kamal-proxy) never showed the sidebar. The page loads about 55 modules at once, one connection each through the proxy; the listener took one of 16 places at accept and answered 503 at once; `/events` kept one for the page's life |
| Change | ADR 0146: 128 open connections (one more: 503 with Retry-After at once, at most 64 such answers at a time), 16 working places (32 on the client listener) waited for up to 5 s after the head, event streams in 32 places of their own, a head within 10 s, a reach waiting on another computer gives its working place back, every refusal half-closes and drains so the client reads it. `Host::call("resource")` boxed: `places.rs` overflowed a 2 MiB test thread on this Mac, also on v0.57.0's code |
| Tests | `serve.rs`: `a_burst_of_page_requests_waits_for_a_turn_while_the_events_stream_is_open` (40 of 55 refused on v0.57.0), `a_flood_beyond_the_wait_gets_503_with_retry_after` (no Retry-After on v0.57.0), `event_streams_have_their_own_places_and_a_silent_connection_is_let_go`; unit `places_go_back_when_a_request_stops_being_short_work` |
| Consumers | Desktop 0.23.1 pins this tag (published 2026-11-29, notarized, Windows installer, `latest.json` 0.23.1); the owner runtime runs its Linux server build: 10 of 10 fresh browser links showed the sidebar. `verify-release.sh v0.57.1`: every step passed in a fresh clone |
| Gates | qa (haiku): 6ad6daf FAIL (2 majors: a reach held a working place, a 503 closed on unread bytes), dbfaf55 FAIL (2 majors: uncapped refusal tasks, no reach test), 76f2997 PASS. Not tested at handler level: the reach route giving its place back. Release gate and the live check: `../board/evidence/release-20261128/RESULT.md`, "Patch 0.57.1" |

# Core 0.57.0 release: teamwork, the hub, one default model, one send, pets' eyes (2026-11-28)

| Item | State |
|---|---|
| Latest tag | v0.57.0 (2026-11-28), over v0.56.1 (2011260). Released from worktree `ark-release` (branch `release-next`) |
| Change | UI pass (ADR 0133) and dogfood fixes; teamwork and agent memory (ADR 0134 to 0137); the hub: computers dial out, their agents everywhere, hand-offs across computers (ADR 0138 to 0140); the runtime owns the model it starts on (ADR 0142); one send that never drops a message (ADR 0143); one model picker rule and a chat mark (ADR 0144); pets' eyes (ADR 0145); schedule agents marked on the agent (ADR 0120 amendment); hub fixes: the page opens a held chat on its computer, a phone hears a joined computer's chats (ADR 0139) |
| Gates | qa (haiku) per refactor step: steps 1 and 5 FAIL (1 blocker, 4 majors) then PASS; steps 2, 3 and hub fixes FAIL (3 blockers) then FAIL (1 blocker) then PASS. Release commit: `ARK_UI_PAGE_TESTS=1 scripts/ci.sh`, log `../board/evidence/release-20261128/ark-ci.log` |
| Protocol | Client protocol 1.11 plus `AgentRow.online` (optional); generated Swift compiles (`default` escaped). The iPhone regenerates its models from this tag |
| Known | Only `send` is one session operation; `steer`, `cancel`, `approve`, `model`, `execution_mode`, `rename` keep their `chat_*` twins. A queued message may run twice if the process dies in the instant between its start and leaving the queue. The page's wait for a held chat gives up after 5 s with a toast. iPhone still shows a queued phone message as pending until its turn starts |
| Consumers | Desktop 0.23.0 pins this tag (published 2026-11-29, signed, notarized, Windows installer, `latest.json` 0.23.0); the owner runtime (owner.aiark.dev) runs its Linux server build as the hub. `verify-release.sh v0.57.0`: every step passed in a fresh clone, the workspace tests after one load flake rerun (`../board/evidence/release-20261128/verify-v0.57.0*.log`) |
| Next | The iPhone regenerates its models from this tag's `ARKProtocol.swift` (the lead's iOS session) |
| Open (cards) | The Desktop window switching to the hub in one step; moving SSH-placed agents to the hub (one placement, audit step 11); a model signed in on the MacBook (owner); `agents.create` can make a duplicate agent with only its creator's tools (1 of 21 live teamwork runs); audit steps 4 and 6 to 16 |
| Evidence | `../board/evidence/release-20261128/` (PLAN, RESULT), `../board/evidence/teamwork-20261128/`, `../board/evidence/hub-20261128/`, `../board/evidence/pet-eyes-20261128/`, `../board/evidence/ui-pass-20261128/` |

# Core 0.56.1 patch: a step an app shows for review stays in sight (2026-11-28)

| Item | State |
|---|---|
| Latest tag | v0.56.1 (2026-11-28), over v0.56.0 (9be717a) |
| Why | Desktop 0.22.0's release check: `editor_client_commands_save_through_http_host` could not open a design proposal's review; 0.56.0 hid every successful step after the turn |
| Change | A tool row an app renders (`toolRenderer.render`) is marked for review: its block keeps a line naming it and stays open. ADR 0131 amended |
| Tests | `work-lines.test.mjs` new case; Desktop's design review test passes against this page. fmt; WebKit 197 of 198 and node 22 of 22; page suite 64 of 69 under load, of which the 3 new failures and the 1 WebKit failure passed alone (`a_narrow_window_keeps_the_sidebar_reachable`, `a_window_that_reloads_mid_turn_rebuilds_it_once`, `files_dropped_on_the_chat_go_into_the_project`, `a property menu stays within the window at the bottom edge`), leaving the 2 known |

# Core 0.56.0 release: chat without step lines, Grok-like sidebar, the Computer behind the person's window, a Mac over SSH in its login session (2026-11-28)

| Item | State |
|---|---|
| Latest tag | v0.56.0 (2026-11-28), over v0.55.0 (982faac). ADR 0131, ADR 0132, ADR 0112 and ADR 0052 amendments. Released from worktree `ark-grok-ux` (branch `grok-ux`) |
| Change | ADR 0131 (a finished turn shows its answer, a line only for a step that went wrong); ADR 0112 amendment (two columns, 64/40 px faces, `preview` = last answer); ADR 0132 (Computer headless first, borrow with give-back); ADR 0052 amendment (launchd agent in `gui/<uid>`) |
| Release commit | `ARK_UI_PAGE_TESTS=1 scripts/ci.sh`: fmt, protocol, version, macOS 11 check, clippy, workspace tests pass; WebKit 197 of 198 (exchange failed on the clock past midnight, fixed in ed54d86, 19 of 19 after); then by hand: page suite 64 of 69, the 3 new failures expected the old step lines and picture place and were updated (3 of 3), leaving the 2 known (`an_apps_conversation_draws_exactly_as_the_chat`, `primary_buttons_read_in_light_and_dark_with_any_accent`); notification 3 of 3; release build; simulated benchmark no delta |
| Live | Computer on the owner's Mac (`ARK_COMPUTER_LIVE=1`): Safari stayed in front while TextEdit was typed into and Calculator pressed. launchd scripts on this Mac (`ARK_REACH_LAUNCHD=1`). Desktop built against this tree, `--serve` on a store copy: no step lines, files once, last messages in the sidebar |
| Reviews | qa (haiku): UI lane 1 blocker + 3 majors fixed, recheck pass; Computer lane 3 blockers + 3 majors fixed, recheck pass after the 12 s budget fix. SSH lane not reviewed yet |
| Not done | The MacBook over SSH live (offline); a background send to a messaging app; simulated benchmark (the Computer `open` description changed); release |
| Prompt size | Owner asked to cut the ~50k tokens per call on long turns. Measured: Claude Code and Codex routes, 85 to 99% cached; the growth is the turn's own tool results, which Claude Code keeps too; ARK's native path already compresses old rounds (about 15k at step 16). No change: cutting vendor history risks quality, and agent turns keep no per-step trace to prove a cut safe (card `agent-turn-step-traces`) |
| Fresh clone | `verify-release.sh v0.56.0`: every step passed, release verified from a fresh clone of the canonical remote |
| Next | Desktop 0.22.0 on v0.56.1 |

# Core 0.55.0 release: an agent reaches the person's agents by the name they write (2026-11-20)

| Item | State |
|---|---|
| Latest tag | v0.55.0 (2026-11-20), over v0.54.0 (32ae9f2). ADR 0130 |
| Why | The owner's censu-ceo chat (2026-11-20, Desktop 0.19.0): "delegale el trabajo del magic link al agent Engineer censu". Three `agents.message` calls (`Engineer censu`, `Censu-Engineer`, `Censu -Enginner`) failed "you may not message"; the agent had no contacts (`delegates_to: []`) and the stored name was `censu---engineer` |
| Change | On the person's own chat turn an agent may start or message any of their live agents; other work (and `agents.delegate`) keeps ADR 0117's contacts. Names match ignoring case, spaces, punctuation and word order, title included, one typo per six letters (none under six), never guessed between two agents, never redirected to another agent. Errors list the agents it may reach. `to` lists them with titles; `agents.message` points to `agents.start` for work |
| Tests | `names` unit tests (the three names, exact wins, ties, short names); `on_the_persons_turn_an_agent_reaches_any_of_their_agents_by_the_name_they_wrote` (a scheduled task still cannot); `groups.rs` `removing_a_member_ends_its_contact_and_its_rules` caught a first version that read `coo` as a typo of `ceo` |
| Not verified | A live model on the fixed build: the Codex account hit its usage limit until 2026-12-08 (baseline runs failed on that, not on the bug), and live Claude runs need the owner's OK. Harness ready: `../board/evidence/agent-reach-20261120/delegate.py` |
| Gates | qa (haiku) implementation review: 1 blocker (a tied name fell back to the agent the sender reached), 6 majors (digits read as typos, a Work item counted as the person's turn, docs said `delegate` was widened and claimed a measurement, no `allow_mutate` decision, test gaps), fixed with tests (`a_tied_name_is_not_resolved_to_the_one_agent_reached_and_only_a_chat_turn_reaches_all`, `a_number_is_not_read_as_a_typo`) or written into ADR 0130. Recheck (haiku): 1 blocker (`agents.delegate` still settled a tie by its delegates), fixed: `delegate_named` reads the name among every live agent, tested in the same test. Then ark-orchestrate 338 pass 0 fail, workspace clippy, release build and benchmark again: no delta. Release commit: see below |
| Release commit | `ci.sh` with page tests: fmt, protocol, version, macOS 11 check, clippy, workspace tests 1766 pass 0 fail, then (WebKit failed first: `playwright-core` missing in the new worktree, `npm ci` in `crates/ark-ui/tests/web`) node 22 of 22, WebKit 195 pass 0 fail, page suite 67 of 69 (the 2 known: `an_apps_conversation_draws_exactly_as_the_chat`, `primary_buttons_read_in_light_and_dark_with_any_accent`), notification 3 of 3, release build, simulated benchmark no delta. Logs `../board/evidence/agent-reach-20261120/ark-0.55.0-ci.log`, `ark-0.55.0-ci-rest.log` |
| Evidence | `../board/evidence/agent-reach-20261120/` |

# Core 0.54.0 release: an agent does what it is asked (2026-11-20)

| Item | State |
|---|---|
| Latest tag | v0.54.0 (2026-11-20), over v0.53.1 (5cb052e). ADR 0129 |
| Why | The owner's named agent on `codex:gpt-6-luna@medium` (Auto) said "the project is read-only", never wrote, and a "check your change" reply replaced its answer. ADR 0129 |
| Change | Codex's own tools off (`CODEX_FEATURES_OFF`, both paths) and told its read-only sandbox does not limit the host tools; system rule: call the actions, the host asks, never claim read-only; `code.run` says to load `process.start`; `browser.click`, `browser.type`, `process.start` count as a look for the check nudge (still `Mutate`, approvals unchanged); the nudge asks for the whole answer; `find_capability` names `process.start` |
| Measured | Live, same model, five requests x 3 through ARK Desktop `--serve` (named agent, Auto chat), one checker: Desktop 0.19.0 12 of 15 (onboarding 0 of 3, "solo lectura"); this code with Desktop 0.20.0's persona 15 of 15, fake reviews still declined 3 of 3. `../board/evidence/agent-does-it-20261120/README.md` |
| Gates | qa (haiku) implementation review: 1 blocker overruled (the owner asked for the release), majors fixed (an exception for unlawful or harmful requests, the grader paired runs with their own folders, consumer names removed) or recorded in ADR 0129 (a command counts as its own check) |
| Release commit | `ci.sh` with page tests: fmt, protocol, version, macOS 11 check, clippy, workspace tests 1822 pass, node 22 of 22, WebKit 195 pass 0 fail, page suite 67 of 69 (the 2 known: `an_apps_conversation_draws_exactly_as_the_chat`, `primary_buttons_read_in_light_and_dark_with_any_accent`), then by hand: notification 3 of 3, release build, simulated benchmark same success, about 9 fewer tokens a request (shorter rule), baseline regenerated. Logs `../board/evidence/agent-does-it-20261120/ark-0.54.0-ci.log`, `ark-0.54.0-ci-rest.log` |
| Not verified | The owner's own chat after the update; Claude and other models (only Codex was run live) |
| Evidence | `../board/evidence/agent-does-it-20261120/` |

# Core 0.53.1 release: ARK Desktop builds for Windows (2026-11-19)

| Item | State |
|---|---|
| Latest tag | v0.53.1 (2026-11-19), over v0.53.0 (500cb79) |
| Why | The owner asked for ARK Desktop on Windows 10 and 11. Desktop cross-built from the Mac stopped at `ark-reach` (`tokio::net::UnixStream` exists only on Unix) |
| Change | `ark-reach` tunnel: the probe connection is Unix-only; `Tunnel::open` refuses on Windows in plain words. No change on macOS or Linux |
| Not done | A Windows lint in `scripts/ci.sh` (Desktop `docs/WINDOWS.md` A5): nothing caught this before Desktop's build. Windows-only dead-code warnings remain in `ark-store`, `ark-browser`, `ark-ui` (features off on Windows) |
| Release commit | `ci.sh` with page tests: fmt, protocol, version, macOS 11 check, clippy, workspace tests 1750 pass 0 fail, node fixtures pass, WebKit fixtures 22 of 22 (after `npm ci` in `crates/ark-ui/tests/web`; the first run lacked `playwright-core`), page suite 67 of 69 (the 2 known: `an_apps_conversation_draws_exactly_as_the_chat`, `primary_buttons_read_in_light_and_dark_with_any_accent`), notification 3 of 3, release build, simulated benchmark no delta. Logs `../board/evidence/windows-beta-20261119/ark-0.53.1-ci.log`, `ark-0.53.1-ci-rest.log` |
| Consumer | Desktop 0.19.0 pins this tag (Mac and the first Windows beta, Desktop ADR 0027) |
| Evidence | `../board/evidence/windows-beta-20261119/` |

# Core 0.53.0 release: the Computer asks once a turn, Auto asks nothing (2026-11-19)

| Item | State |
|---|---|
| Latest tag | v0.53.0 (2026-11-19), over v0.52.0 (13615b7). ADR 0128 |
| Why | The owner on 2026-11-19: ARK "asks permissions for every single action" while using the computer, and should not ask when their message already said what to do. v0.52.0 asked 3 times for look, type, click in an Auto chat (`crates/ark-computer/tests/asks.rs`) |
| Change | Every Computer action but `apps` shares the approval class `computer` and is no longer `ask_each_time`. New `ActionDescriptor::once_a_turn`: outside Auto the first call of the class in a turn asks ("ARK wants to use your computer:", Allow or Deny), the yes covers the rest of the turn and is never remembered; an agent with `allow_mutate` still asks when someone can answer. Auto runs them. The turn-on question lost "It still asks before each step." |
| Gates | qa (haiku) implementation review: 2 blockers in the first design (the orchestrator's shared gate let a chat grant cover later scheduled runs; `allow_mutate` agents drove the screen unattended), fixed by `once_a_turn` with tests that fail without it; recheck (haiku): no blocker, 3 majors (no orchestrator-level test, the automation guard lost its backstop, the Auto-chat continuation unstated) fixed or written into ADR 0128. Release commit: see below |
| Release commit | `ci.sh` with page tests: fmt, protocol, version, macOS 11 check, clippy, workspace tests (all pass but the page suite's 2 known: `an_apps_conversation_draws_exactly_as_the_chat`, `primary_buttons_read_in_light_and_dark_with_any_accent`; page suite 67 of 69), node 22 of 22, WebKit fixtures 195 passed 0 failed, notification 3 of 3, release build, simulated benchmark no delta. Logs `../board/evidence/computer-ask-20261119/ci-release.log`, `ci-tail.log` |
| Owner decision taken from the request | `computer.send` is covered by the turn's yes, and runs unasked in Auto |
| Not verified | The real macOS screen with a live model (no live call made) |
| Evidence | `../board/evidence/computer-ask-20261119/` |
| Next | Desktop: pin v0.53.0 (with the unpublished 0.18.1 on v0.52.0) |

# Core 0.52.0 release: an agent works until the task is done (2026-11-17)

| Item | State |
|---|---|
| Latest tag | v0.52.0 (2026-11-17), over v0.51.0 (dee7a47). ADR 0127 |
| Why | The owner's CEO chat on 0.51.0 (2026-11-17): "Make sure product does not have any AI slop, like em dashes" got only "Finding every em dash and listing the product files first." (1 step, 0 calls); other turns stopped on a second note after one nudge, ended on optional offers, or answered with an unchecked change; 21 of 32 Claude Code session rotations wrote the system prompt again |
| Change | A one-line first reply on the person's own turn is sent back (`Harness::first_note`, off for delegated, scheduled and automation work); a note is sent back again after each step that ran a call (at most 8 a turn); the check nudge is once per change; a cited one-line result is not a note; a reply sent back for an unwritten file is withdrawn; the prompt asks for all the work, no optional offers, one more try of a failed call, no em dash; a rotated vendor session opens from the lane's first system prompt (`SessionBackend::open_from`). `ark-bench` `recall-answer` checks the model's own table |
| Measured | Live `claude:sonnet` 15 workloads x 3: 40 of 45 to 44 of 45, cost per success $0.0245 to $0.0201 (v0.51.0 rescored with the corrected check). Rotation every 2 turns: cache writes -14%, cost -12%. Long Opus job on Desktop's runtime: finished in one turn before and after. `bench/RESULTS.md` |
| Rejected | A `finish` tool that alone ends a turn: 64% and 71% live (ADR 0127) |
| Gates | qa (haiku) implementation review: 5 majors (automation runs not exempt, modal words hid true claims, recall check could pass on the code cell, headline numbers mixed two checks, rotation unmeasured), all fixed or measured, with tests that fail without them. Release commit: see below |
| Release commit | fmt, protocol, version, macOS 11 check, clippy, workspace tests 1744 of 1745 then the one (`serve` native work follow-up: the person's assigned work now sends a one-line first reply back) updated and passing, node 22 of 22, WebKit 195 of 195, page suite 67 of 69 (the 2 known; `interrupted` and `board` scripts given the reply after the nudge), notification 3 of 3, release build, simulated benchmark against the regenerated baseline |
| Next | Desktop: pin v0.52.0 |

# Core 0.51.0 release: an agent keeps going until the work is done (2026-11-16)

| Item | State |
|---|---|
| Latest tag | v0.51.0 (2026-11-16), over v0.50.0 (5ab2070). ADR 0125 (a chat turn is nudged on a note and has 40 steps), ADR 0126 (started colleagues continue the chat that started them) |
| Why | The owner's CEO chat (2026-11-15 to 16): 3 turns ended on a one-line note, 3 hit the 16-step cap and asked "Shall I...?", the CEO never resumed after its helpers finished, and a helper could not see the CEO's folder |
| Gates | qa: keep-going plan (1 blocker: tools that close with a short reply), merged implementation (3 should-fix in the continuation: nudge after a narrated start, a stopped turn still woke, a double wake), all fixed with tests. Full CI found three behavior changes in old tests (exchanges, lost_task, 4 page scripts) and one real defect: a nudged note that was the answer showed twice in one bubble; the note is now withdrawn |
| Release commit | fmt, protocol, version, macOS 11 check, clippy, workspace tests (all, no-fail-fast), node 22 of 22, WebKit 195 of 195 (`agent-sidebar` 28 of 28 alone after one ⌘N flake under load), page suite 67 of 69 (the 2 known), notification 3 of 3, release build, simulated benchmark: `runaway` +23 uncached tokens from the new step-limit text, baseline regenerated |
| Next | Desktop: pin v0.51.0 and draw a continuation without a person line (`ui/agent-conversation.js`). Live Opus check that the agent stops typing "Shall I" is not done |

# Core 0.50.0 release: an agent chat in Auto stops asking, its files are in the agent's folder (2026-11-16)

| Release state | Value |
| --- | --- |
| Latest tag | v0.50.0 (2026-11-16), over v0.49.0 (6d77090). ADR 0123 (a named agent's chat turn follows the chat's mode), ADR 0124 (an agent chat's files are in the agent's folder) |
| Change | The person's own turn in a named agent's chat (and its `work.later` continuation, checked against the same agent and chat) runs in that chat's mode; Auto asks only `ask_each_time` and `person_only`. Group, delegated, started, scheduled and automation work stays Manual. An agent with `allow_mutate` and a gate asks for `ask_each_time` and `person_only` (it skipped them); unattended runs wait for that answer with no timeout. File calls from an agent chat (`fileLocation`, hello `agent_chat_files`) resolve the agent's own folder for open, list, upload, restore, thumbnails and pictures; other kinds resolve as before; a missing file says "<name> is not in <folder>" |
| Found from | The owner on 2026-11-15 and 16: an Auto agent chat asked before every change (18 `process.start`, 6 `files.write`, 3 `files.edit` in one evening); "No such file or directory (os error 2)" opening csv and docs after changing the agent's folder |
| Gates | qa (haiku): Auto plan (3 blockers), implementation (1 blocker overruled with reasons: every protocol client is the person's, tokens are hashed), recheck pass; folder plan (3 blockers), implementation (2 majors), fixed with tests that fail without them. Release commit: see below |
| Release commit | `ci.sh` with page tests: fmt, protocol, version, macOS 11 check, clippy, workspace tests, node 22 of 22, WebKit 194 of 194, page suite 65 of 69 then 67 of 69: the two agent scenarios that expected a question on the person's own turn now use a chat set to ask (both pass), the 2 known still fail; notification 3 of 3, release build, simulated benchmark no delta |
| Consumer | Desktop 0.17.1 pins this tag |
| Not verified | The real window with a live model in an Auto agent chat; a folder change on another computer |
| Evidence | `../board/evidence/agent-auto-20261115/`, `../board/evidence/agent-folder-files-20261116/` |

# Core 0.49.0 release: pictures in agent chats, fixes from the owner's traces (2026-11-15)

| Release state | Value |
| --- | --- |
| Latest tag | v0.49.0 (2026-11-15), over v0.48.1 (bee8398). ADR 0121 (pictures go with an agent chat message), ADR 0122 (a note after narrated calls is nudged once, recent answers carried whole) |
| Change | `submit_task` and `work_admit` take `task.images` (person only; sha256 and size checked when the turn starts; refused for delegation, `agents.start`, schedules, automations, group turns); `hello` answers `images: true` and a chat asks its own runtime; `chatView` passes pictures. A brief task's one-line note after narrated calls gets one nudge; recent answers carried up to 4000 and 2000 characters with their lines; the authority line in an agent's prompt when it has someone to ask. Breaking: `TaskSpec.images` |
| Found from | The owner on 2026-11-15: a picture dropped in an agent chat only said "Screenshot..."; the trace review `../board/evidence/trace-review-20261115/REPORT.md` |
| Gates | qa (haiku): plan gates for both (images: 3 blockers; traces: 1 blocker, 4 majors), implementation gates (images: 3 blockers, then a recheck pass with should-fix items; traces: 1 blocker, then a recheck pass). Live Haiku: a picture of a red circle with "42" described correctly; an agent with changes asking called `files.write` and was approved, no "read-only" claim. The live rerun of the nudge rule on the final code was refused by the permission classifier for a subagent and waits for the owner |
| Release commit | `ci.sh` with page tests: fmt, protocol, version, macOS 11 check, clippy, workspace tests (one run before the release commit failed `conversations` `search_finds_a_fact...` on a score tie, 15 of 15 alone, card `recall-search-tie-20261115`), node 22 of 22, WebKit 178 of 178 plus `chat-view-images` 11 of 11 (now in `ci.sh`), page suite 67 of 69 (the 2 known), notification 3 of 3, release build, simulated benchmark no delta against the regenerated baseline (23 workloads) |
| Consumer | Desktop 0.17.0 pins this tag |
| Not verified | A picture dropped in the real Desktop window with a live model; the phone (card `phone-agent-images-20261115`) |
| Evidence | `../board/evidence/agent-chat-images-20261115/`, `../board/evidence/trace-fixes-20261115/` |

# Pictures in agent chats: ADR 0121 on branch agent-images, not released (2026-11-15)

| State | Value |
| --- | --- |
| Change | `submit_task` and `work_admit` take `task.images`; read and fingerprinted at admission, checked at the turn start, shown to the model, stored with the turn, on `TaskNode.images`; `hello.images`; `chatView` passes `{ images, named }` and exposes `addImages`, `stashImages`, `restoreImages`; `ark_files::images` is the one reader |
| Next | Release v0.49.0 (`TaskSpec` has a new public field: Breaking), then Desktop bumps its pin. Commits `f188daa`, `084e8b8` (and one for this note) |
| Open | A project on another computer keeps the "Added to the project" line: the page cannot read that runtime's hello (`ark.taskImages()` is false there). A busy chat refuses a picture with a message (the chat view's composer does not queue). The phone sends no pictures to a task (card `phone-agent-images-20261115`) |
| Evidence | `../board/evidence/agent-chat-images-20261115/` |

# Core 0.48.1 release: a chat opens at its newest message (2026-11-15)

| Release state | Value |
| --- | --- |
| Latest tag | v0.48.1 (2026-11-15), over v0.48.0 (766d8b8) |
| Change | A chat opens at its newest message (the saved scroll position is gone; `Thread.restore()` after the workspace re-attaches a surface, which WebKit resets to the top). Away from the end, a round arrow over the composer goes back and follows again. A sent message no longer stays the saved draft; queued ones and text put back after a failed send do |
| Found from | The owner on 2026-11-15, with a screenshot of the arrow they wanted |
| Gates | qa (haiku): 2 blockers (queued and failed-send drafts) and a leak, fixed with tests that fail without them; recheck pass, one pre-existing gap carded (`queued-message-reload-20261115`). WebKit 181 of 181, node 22 of 22, page suite 67 of 69 (the 2 known). Release commit: see below |
| Release commit | `ci.sh` with page tests: fmt, protocol, version, macOS 11 check, clippy, workspace tests, node 22 of 22, WebKit 178 of 178, page suite 67 of 69 (the 2 known); notification 3 of 3; release build; simulated benchmark no token or cost delta |
| Consumer | Desktop 0.16.1 pins this tag |
| Evidence | `../board/evidence/chat-scroll-end-20261115/` |

# Core 0.48.0 release: an agent schedules work from its own chat (2026-11-13)

| Release state | Value |
| --- | --- |
| Latest tag | v0.48.0 (2026-11-13), over v0.47.0 (d2e9280). ADR 0120 (an agent schedules work from its own chat) |
| Change | `agents.schedule` and `agents.unschedule` on a named agent's chat turn (not on scheduled runs, started or delegated work, or Plan); each run posts once into that chat as the agent's message, scrubbed; the chat's mode decides whether creating it asks (Auto no, ask mode yes); `to` is only the asker; an agent sees only schedules it made; at most 10, at most once an hour. A schedule reporting into a named agent's chat no longer fails at its first run (admission checked the chat against the wrong project) |
| Found from | The owner's plan of 2026-11-12 (P4) and the decision "a new schedule inherits the chat's mode" |
| Gates | qa: plan (4 blockers decided), implementation (1 blocker), two rechecks (2 + 2 blockers), each fixed with a test that fails without it. Release commit: see below |
| Owner to confirm | An agent with `allow_mutate` does not ask for a schedule even in ask mode (it asks for nothing today) |
| Not verified | A live model scheduling from chat; the real app |
| Release commit | `ci.sh` with page tests: fmt, protocol, version, macOS 11 check, clippy, workspace tests, node 22 of 22, WebKit 170 of 171 (`agent-sidebar` ⌘N fixture failed under load, 28 of 28 three times alone; it also flakes on v0.46.0), page suite 66 of 68 (the 2 known), notification 3 of 3, release build, simulated benchmark no delta |
| Fresh clone | `verify-release.sh v0.48.0`: stopped at `ark-browser` `a_person_surface_has_its_own_context_frames_navigation_and_popups` (Chrome start under load, as on v0.36.0 to v0.44.0); it passes alone, and the release tree passed every workspace test |
| Consumer | Desktop 0.16.0 pins this tag (committed; signing waits on the Apple developer agreement) |
| Evidence | `../board/evidence/business-team-20261112/p4/` |

# Core 0.47.0 release: an agent answers later, agents' exchanges in one line (2026-11-13)

| Release state | Value |
| --- | --- |
| Latest tag | v0.47.0 (2026-11-13), over v0.46.0 (a5156f2). ADR 0118 (an agent answers later in the same chat), ADR 0119 (agents' exchanges are read from what agents already keep) |
| Change | P3: `work.later {brief}` on the person's own turn or a group-chat turn hands the work to an unlisted conversation of the same agent and posts the answer once into the same chat as the agent's next message (`Post.kind = message`, no card); the tile shows it working, Stop ends it and posts nothing, at most 3 open, approvals as the turn. P2: `exchange_lines` and `exchange_talk`; `chatView({ exchanges })` draws one quiet line under a turn that reached other agents ("2 messages with CMO") and opens their messages over the chat (Back or Esc returns). Stored and shown text from agents is scrubbed (`ark_store::scrub_text`) |
| Found from | The owner's plan of 2026-11-12 (`../board/evidence/business-team-20261112/PLAN.md`, P2 and P3) |
| Gates | Each branch: plan/design and implementation reviews by qa (haiku) with rechecks; blockers fixed with tests that fail without them (scrubbing, offer scope, failed ask, stale read, occurrence key, hidden lanes). Release commit: see the ci line below |
| Not verified | A live model calling `work.later` for slow work and not for a quick question; real agents messaging each other in Desktop; the phone (P5) |
| Open | Exchange view: no focus trap; Esc is captured at document level; a hidden document does not refresh until the next event. P3: the phone draws a message post as a card until P5 |
| Release commit | `ci.sh` with page tests: fmt, protocol, version, macOS 11 check, clippy, workspace tests, node 22 of 22, WebKit 171 of 171, page suite 66 of 68 (the 2 known); notification 3 of 3; release build; simulated benchmark no delta |
| Fresh clone | `verify-release.sh v0.47.0`: all checks passed |
| Consumer | Desktop 0.16.0 pins this tag (committed a06c1ba; signing waits on the Apple developer agreement) |
| Evidence | `../board/evidence/business-team-20261112/p2/`, `../board/evidence/business-team-20261112/p3/` |

# Core 0.46.0 release: a chat makes a group of agents, links open, selection shows (2026-11-13)

| Release state | Value |
| --- | --- |
| Latest tag | v0.46.0 (2026-11-13), over v0.45.0 (be08c0c). ADR 0117 (a chat makes a group of agents with shared rules) |
| Change | `groups.set` on the person's own turn (first call): new members with their own role and personality, existing agents join, shared always-rules (20 x 300 per group, 20 per agent), sibling `agents.message` and `agents.start`, no delegation. Work that reaches an agent only through a group (any hop) asks before it changes anything, and a group-only member cannot message an agent with `allow_mutate`. New agents are made first; a failure ends those made and writes nothing else, and the same call later makes them again. `agents.create` no longer copies look, standing, title, description or delegates. Links in replies: web links open in the browser (`ark_open_link`), relative paths open in the file view. `--selection` token per palette; no cyan |
| Found from | The owner's requests of 2026-11-12 and 2026-11-13: agents that work as a team from chat (plan `../board/evidence/business-team-20261112/PLAN.md`, P1), selection not visible on any palette, links in replies do nothing |
| Gates | fmt, protocol, version, macOS 11 check, clippy `-D warnings`; workspace tests pass; node 22 of 22; WebKit fixtures 146 of 146 (new `palette.test.mjs`, `links.test.mjs`); real-host page suite 66 of 68 (the 2 on the v0.36.0 to v0.45.0 known list: `an_apps_conversation_draws_exactly_as_the_chat`, `primary_buttons_read_in_light_and_dark_with_any_accent`); notification 3 of 3; release build; simulated benchmark no delta. Five qa reviews (plan, implementation and three rechecks): blockers fixed, each with a test that fails without it (rollback and retry, group-only work asks, group-only message refused, a person-ended member stays ended, delegation chain asks, window group members join) |
| Not verified | A live model calling `groups.set` at the right moment and not for a one-off request; a Desktop screenshot of a group made from chat; a remote-runtime window's links (`window.open` there is still dropped) |
| Open | ADR 0113 group chats: a member's `@Name` reply starts another member's turn as a person turn (board card `group-chat-handon-gate-20261113`) |
| Fresh clone | `verify-release.sh v0.46.0`: all checks passed, release verified from a fresh clone of the canonical remote |
| Consumer | Desktop 0.16.0 pins this tag (committed; signing waits on the Apple developer agreement) |
| Evidence | `../board/evidence/business-team-20261112/` |

# Core 0.45.0 release: fixes from the owner's first day on 0.44.0, an agent keeps the role it is told (2026-11-09)

| Release state | Value |
| --- | --- |
| Latest tag | v0.45.0 (2026-11-09), over v0.44.0 (cc27fbe). ADR 0114 and 0115 amendments, ADR 0116 (an agent keeps the role its person gives it) |
| Change | One-row composer; a new group offers only the sidebar's agents (`ark.hiddenFolders()`); the sidebar's round buttons share one size (mouse and touch). Agents on another computer: `cancel_task` answers within 3 s (`stopping`), `agent_folder` acts on that computer (absolute path, checked there), `agent_move` keeps a model the target offers, the listing asks every computer at once. ADR 0116: `role.set` and `AgentSpec.standing`, offered only on the person's own turns and only as the first call of the turn, no card |
| Found from | The owner on 2026-11-09: deleted agents in the group picker (a hidden folder's agents), composer not like the reference, a slow "hi" and a dead Stop on an agent moved to a second Mac, "Checking…" stuck, folder should be on the server, button sizes; then: tell a new agent its role in chat, no UI |
| Gates | fmt, clippy `-D warnings`; workspace tests 1571 of 1571 (then `ark-ui` + `ark-orchestrate` 534 of 534 after the last review fixes); node 22 of 22; WebKit fixtures 139 of 139; page suite: see below; simulated benchmark no delta. Three implementation reviews and one plan review (qa); blockers fixed with tests that fail without them |
| Not verified | A real second computer (Stop, model list, folder); a live model calling `role.set` at the right moment and not for a one-off request (needs the owner's OK); the native window by hand |
| Fresh clone | `verify-release.sh v0.45.0`: all checks passed, release verified from a fresh clone of the canonical remote |
| Consumer | Desktop 0.15.1 pins this tag (published 2026-11-10) |
| Evidence | `../board/evidence/agent-fixes-20261110/` |

# Core 0.44.0 release: agent details, groups, an agent's computer (2026-11-09)

| Release state | Value |
| --- | --- |
| Latest tag | v0.44.0 (2026-11-09), over v0.43.1 (ccdff2f). ADR 0113 (group chats), ADR 0114 (an agent runs on a computer the person picks), ADR 0115 (an agent's details; apps without the assistant) |
| Change | Details pane: Name, Model, Computer, Folder, pet. `agent_folder`; `workspace_dir` takes the nearest folder and refuses an agent folder that is gone. `ark.newAgent({assistant:false})`: no ARK tile, latest agent opens, one New agent button when none. Groups: `group_*` calls, router or @Name, at most 6 replies a message, tiles for a `groupConversation` view, turn `author`. `agent_move` and placed agents in `agents {all}`. Phone: `agent.create` takes `title` and `look`; `AgentRow` gains `model`, `description`, `folder`, `own_folder`, `place`, `session`, `location` |
| Found from | The owner's requests of 2026-11-09 (change an agent's folder and name, setup out of the composer, no default ARK, group chats like Grok bots, pick each agent's computer, deletes reach the phone) |
| Gates | `scripts/ci.sh` with page tests: fmt, protocol, version, macOS 11 check, clippy, workspace tests, node 22 of 22, WebKit fixtures 136 of 136, real-host page suite 66 of 68 (the 2 on the v0.36.0 to v0.43.0 known list: `an_apps_conversation_draws_exactly_as_the_chat`, `primary_buttons_read_in_light_and_dark_with_any_accent`), notification 3 of 3, release build, simulated benchmark no delta. Two implementation reviews (qa, Haiku): blockers fixed with tests or cut (Description); `../board/evidence/agent-groups-20261109/REVIEW.md` |
| Fresh clone | `verify-release.sh v0.44.0`: fmt, protocol, version, macOS 11 check and clippy pass, then it stops at `ark-browser` `a_person_surface_has_its_own_context_frames_navigation_and_popups` (Chrome start under load, the environment failure of v0.36.0 to v0.40.0). Workspace tests, release build and benchmark passed in the release tree |
| Consumer | Desktop 0.15.0 pins this tag; ARK for iPhone build 20 sends `agent.create` with `title` and `look` |
| Not done | A group message to live models (needs the owner's OK); the native window by hand; a real second computer for `agent_move`; groups on the phone; placed agents on the phone |
| Evidence | `../board/evidence/agent-groups-20261109/` |

# Core 0.43.1 release: name a new agent, delete one (2026-11-09)

| Release state | Value |
| --- | --- |
| Latest tag | v0.43.1 (2026-11-09), over v0.43.0 (497c8d3). `where: "agent"` actions, toast with Undo, window calls `agent_end` and `agent_restore` |
| Change | ADR 0112 amendment: an app adds items to an agent tile's menu; `api.toast(msg, {action})`; top-level window calls end an agent in its own top folder (chats stay) and spawn its stored spec again. Chat-scoped resource ops still act only on their chat's folder (a test proves a chat ref cannot end another folder's agent) |
| Found from | The owner's review of 0.43.0 / Desktop 0.14.0: + did not ask a name, pets did not show, no delete |
| Gates | `scripts/ci.sh` passes. Web fixtures agent-sidebar, project-work, work-state: 72 of 72. Implementation review (qa): 1 blocker (authority widening, replaced by window calls), 4 majors, all fixed |
| Dogfood | Desktop `--serve --tokens` on embedded assets and a copy of the owner's store: named agent created with its pet, Delete from Settings and across folders, Undo restores |
| Release | Owner OK 2026-11-09 |
| Consumer | Desktop 0.14.1 pins this tag |
| Not done | Native window not opened by hand. iPhone does not draw `look` yet |
| Evidence | `../board/evidence/agent-polish-20261109/` |

# Core 0.43.0 release: one sidebar and an agent's look (2026-11-09)

| Release state | Value |
| --- | --- |
| Latest tag | v0.43.0 (2026-11-09), over v0.42.1 (6b8f9fd). One sidebar, + makes an agent, `AgentSpec.look` (ADR 0112) |
| Change | ADR 0112: no fixed rail; round Search and + at the sidebar top (+ calls the app's `ark.newAgent`, else New chat); tiles centered; profile and app views in the foot; trailing-edge grip resizes 200 to 400 px, hides under 150; `AgentSpec.look` (display, max 64) in graph nodes and `agents {all}` rows; `agentIdentity((name, look))` |
| Found from | The owner's review of 0.42.0 with a reference screenshot |
| Gates | `scripts/ci.sh` passes. Web fixtures: agent-sidebar 22 of 22 (4 new, each failing without its change where checked), project-work 23 of 23, work-state, vm-module 22 of 22. Implementation review (qa, Haiku): 7 majors, all fixed |
| Dogfood | Desktop `--serve --tokens` on a copy of the owner's store: + made Agent 1 to 3 with pets, rename and pet saved (`look` read back from the store) |
| Release | Owner OK 2026-11-09. Tag v0.43.0 on origin and github. Release commit: `ci.sh` passes, page suite 66 of 68 (the 2 on the v0.36.0 to v0.42.0 known list). `verify-release.sh v0.43.0` passes from a fresh clone, every step |
| Consumer | Desktop 0.14.0 pins this tag; published 2026-11-09 |
| Also | Client protocol `AgentRow` gains `look` (optional in Swift), found by v0.42.1's route test after the rebase |
| Not done | Native window not opened by hand. iPhone does not draw `look` yet |
| Evidence | `../board/evidence/agent-sidebar-20261109/` |

# Core 0.42.1 release: the phone lists agents and their chats (2026-11-09)

| Release state | Value |
| --- | --- |
| Latest tag | v0.42.1 (2026-11-09), over v0.42.0 (79dc80e). Client protocol 1.11 (ADR 0111) |
| Change | `GET /client/v1/agents`, `GET /client/v1/agents/{project}/{name}/conversations`, mutation `agent.conversation.start`; `GET /client/v1/chats` lists each agent's chats; a send to a non-default chat runs in or steers that chat (`TaskSpec.thread`) |
| Consumer | Desktop 0.13.1 pins this tag; ARK for iPhone builds on protocol 1.11 |
| Gates | pending |

# Core 0.42.0 release: agent-first window (2026-11-09)

| Release state | Value |
| --- | --- |
| Latest tag | v0.42.0 (2026-11-09), over v0.41.0 (9473c65). Agent-first window (ADR 0109, ADR 0110) |
| Change | ADR 0109: an agent has many chats (`TaskSpec.thread`), they run at once (lane lock per chat), `AgentRecord.running` with derived state, steering and late mail per chat. ADR 0110: the sidebar lists agents (ARK first), Recent chats in the title, `/history`, folders in the details pane and palette, `conversations.search`/`read` recall, `memory.suggest` for agents' chats with the person. `ark.rail` and `ark.projectSection` removed |
| Found from | The owner's request of 2026-11-09 (agent-first navigation, a reference screenshot). Owner chose: every existing chat becomes ARK's; one agent's chats run in parallel |
| Gates | Plan (fail, then pass after revision), design (pass after revision) and implementation reviews by `qa`; findings fixed with tests. Rust: fmt, clippy `-D warnings` workspace, `cargo test --workspace` pass. Web fixtures 128 of 129 (1 skipped). Real-host page suite 66 of 68: the 2 failures are on the v0.36.0 to v0.41.0 known list. Release build pass. Simulated benchmark: `board` +51 tokens (one new chat sees the recall tool), baseline regenerated |
| Dogfood | Desktop runtime on a copy of the owner's store (272 chats, 8 agents): tiles across folders, ARK Recent chats and `/history` across 7 folders, agent chat opens in its folder, New chat with the agent. Found and fixed: agent chat titles showed the rendered brief. No model call made |
| Evidence | `../board/evidence/agent-first-nav-20261109/` (PLAN, DESIGN, CONTRACT, gate logs, screens, dogfood) |
| Not verified | A live model using recall; the native Desktop window by hand; a physical phone; iPhone client calls (session aiengineering-e9 adds `client/v1` on top) |
| Live check | Owner OK: Haiku through `writer -p` on a scratch store. The first run showed recall missing (catalog apps index only tagged actions) and its results cut by the generic distiller; fixed (loaded with the turn, own distiller). Then Haiku called `conversations.search` and `conversations.read` and reported the earlier chat's figures. Logs `../board/evidence/agent-first-nav-20261109/live-haiku/` |
| Consumer | Desktop 0.13.0 pins this tag; published 2026-11-09 |
| Fresh clone | `verify-release.sh v0.42.0`: fmt, protocol, version, macOS 11 check, clippy and the whole workspace test suite pass; the run was then stopped by a SIGTERM before its release build and benchmark, which passed in the release tree |

# Core 0.41.0 release

| Release state | Value |
| --- | --- |
| Latest tag | v0.41.0 (2026-11-08), over v0.40.0 (6c5d9f4). Fixes from the owner's real Desktop traces (ADR 0108) |
| Change | `files.read` attaches png, jpeg, gif, webp up to 3.5 MB; `browser.screenshot` (Observe); one check nudge after an unchecked successful change whose namespace has an Observe action (a volatile Mutate call such as `computer.look` counts as a look), with the reply held so nothing flickers; `self_check` reads `changed N; checked after: yes/no`; `== THIS SESSION ==` line in the first message; `research_state` keyed by project and session (old rows to `#legacy`); secrets scrubbed in stored turns, traces, working state and notes; HTTP 410 is `ProviderError::Retired` and hides the model |
| Found from | 71 traced turns in `~/.ark-desktop/meta.db` (2026-10-03 to 2026-11-07). Evidence and plan: `../board/evidence/ark-trace-fixes-20261108/` |
| Checks | Plan, implementation and mutation reviews (Haiku); every fix has a test that fails without it (10 mutations caught). Gate results below |
| Not verified | A live model run (owner OK needed); the native Desktop window |

# Core 0.40.0 release

| Release state | Value |
| --- | --- |
| Latest tag | v0.40.0 (2026-11-07), over v0.39.0 (6e59609). Every chat starts in Auto (ADR 0107); an image is a picture in the composer and goes with the message (ADR 0106); a streaming reply can be scrolled up |
| Change | Auto runs every action that does not ask at every call (`ask_each_time`, `person_only`); with nobody to ask it runs only `auto_eligible`. A chat nobody chose a mode for (revision 0) is Auto, old ones too; the page's switch-to-Auto step is gone. `send` and `chat_send` take `images` (3.5 MB each, 20 MB in all, eight at most); the model is shown them; the page shrinks a larger one; `Turn::images` and `TranscriptTurn::images` keep them; Anthropic and OpenAI send a person's images. `upload_add` answers `as`. The thread lets go of the end at a wheel, touch or scrollbar |
| Found from | The owner: chats stopped on permission questions; a dropped screenshot was only named in the draft and never seen; a streaming reply could not be scrolled up |
| Checks | Two vstack runs (images, Auto) with one and two independent reviews; blockers fixed with tests that fail without them (split chats lost images; older chats went back to Manual after a message). Gates in the table below |
| Not verified | A live model reading a real image; the native Desktop window; touch; a chat placed on another computer whose project copy is skipped |

# Core 0.39.0 release

| Release state | Value |
| --- | --- |
| Latest tag | v0.39.0 (2026-11-07), over v0.38.0 (d9869a0). A panic no longer strands a chat; Enter steers a running turn; Markdown edits in place |
| Change | `Registry::run` turns a tool panic into a failed call. The host supervises each turn task: a dead turn ends with an error, closes its questions and frees the chat. Enter sends into the running turn (row reads Sending), ⌘↩ queues, split chats do the same. A `.md` file has no top bar; the block under the caret shows its Markdown (`md-inline.js`), saves on its own and merges a conflicting save by lines. A docx run of only spaces no longer panics |
| Found from | The owner opened a docx in Desktop: `task 394 panicked with message "byte range starts at 1 but ends at 0"` (`runs_markdown`), then the next turn never ended (trace `live`, the turn task was dead, `turn_finished` never sent) |
| Checks | fmt, protocol, version, macOS 11 check, clippy `-D warnings`, release build, simulated benchmark (no delta). Rust 1425 pass, 5 fail: the 5 `ark-browser` Chrome-start tests (as on v0.38.0). Web fixtures pass, including `md-inline.test.mjs` (12). Real-host page suite 61 of 67 in the full run; its one new failure, `the_plus_menu_opens_files_and_a_terminal_in_the_project_folder`, clicked the removed Markdown Edit button, was updated and passes alone. The other 5 failures are on the v0.36.0 to v0.38.0 list (`an_apps_conversation_draws_exactly_as_the_chat`, `primary_buttons_read_in_light_and_dark_with_any_accent`, `streamed_text_keeps_its_last_chunk_and_answers_once`, `text_of_a_failed_attempt_is_taken_back_and_the_retry_shows_once`, `the_window_on_a_runtime_elsewhere_has_its_controls_and_a_way_back`); `steering_lands_where_it_was_read_and_replays_the_same` passes now. Two independent reviews (default model, opus) found 2 data-loss blockers and 4 majors, all fixed with tests |
| Not verified | The native Desktop window; touch; long documents; mixed line endings are rewritten to the first-seen style |

# Core 0.38.0 release

| Release state | Value |
| --- | --- |
| Latest tag | v0.38.0 (2026-11-06), over v0.37.0 (49c5dfd). Dictation shows words while the person talks (ADR 0105) |
| Change | `dictation_preview` call, `TranscriptionProvider::segments` (default method), audio uploads while recording, no dictation labels except the model download and failures, Send closes the composer row through a spacer |
| Found from | The owner's screenshot of Desktop 0.11.0 (Core v0.36.0): `.composer-bar:has(.mode-chip)` zeroed Send's auto margin while the mode chip was hidden, so Send sat beside the microphone. v0.37.0 removed the chip. `composer-layout.test.mjs` fails on v0.36.0 (Send ends at 462 of 1020) and passes now |
| Checks | fmt, protocol, version, clippy `-D warnings`, release build, simulated benchmark (no delta). Rust 1485 pass, 11 fail: the 5 `ark-browser` Chrome-start timeouts (also on v0.37.0). Web fixtures 103 of 103 (one `work-state` failure under load passed alone and on rerun). Real-host page suite 61 of 67 with the same 6 failures as v0.36.0 and v0.37.0; the dictation scenario passes. New: `dictation_live.rs` (2), `composer-layout.test.mjs` (4, fails on v0.36.0). Independent QA found 6 defects in the first build (silence stalled previews, final text kept `[BLANK_AUDIO]`, others); all fixed, silence case fails without its fix. Not run: live Whisper on a real microphone, live benchmark |
| Not verified | Streaming dictation with real speech and the real model; native Desktop |

# Core 0.37.0 release

| Release state | Value |
| --- | --- |
| Latest tag | v0.37.0 (2026-11-06), over v0.36.0 (dd9407b). A chat changes its own mode when asked (ADR 0104) |
| Change | `mode.set` tool (person approves every change, applies from the next message), no mode chip, Send at the right edge, the open-chat strip stays over a new chat. Breaking: `createChatSurface` and `chatView` drop `mode` and `controls` |
| Known gaps | `chat_execution_mode` emits no summary event (other windows of a chat learn its mode on their next summary). No mode indicator on the page |
| Checks | fmt, protocol, clippy, release build, simulated benchmark (no delta), tests 128 binaries with only the 5 `ark-browser` Chrome-start timeouts failing, web fixtures 99 of 99, real-host page suite 61 of 67 (the same 6 fail on v0.36.0). Not run: live benchmark |
| Verification | Tag on `origin` and `github`. Fresh clone via `verify-release.sh v0.37.0` passed fmt, protocol, version and clippy, then stopped at the `ark-browser` Chrome-start timeouts (environment, as on v0.36.0) |
| Consumer | Desktop 0.12.0 pins this tag; published 2026-11-06 |

# Core 0.36.0 release

| Release state | Value |
| --- | --- |
| Latest tag | v0.36.0 (2026-11-06), over v0.35.0 (5b97a81). A calm chat page (ADR 0103). Breaking: Work and Automations pages removed |
| Change | Rail with `ark.rail` pins, title-bar identity chip and details pane, local greeting, composer chips hidden, new chats set to Auto |
| Checks | Web fixtures pass (work-state 27, project-section 42, upload-drafts 15, compose-append 3). Real-host page suite serial: 61 pass, 6 fail, the same 6 fail on v0.35.0 (`an_apps_conversation_draws_exactly_as_the_chat`, `primary_buttons_read_in_light_and_dark_with_any_accent`, `steering_lands_where_it_was_read_and_replays_the_same`, `streamed_text_keeps_its_last_chunk_and_answers_once`, `text_of_a_failed_attempt_is_taken_back_and_the_retry_shows_once`, `the_window_on_a_runtime_elsewhere_has_its_controls_and_a_way_back`). Three independent reviews triaged and fixed |
| Known gaps | `chat_execution_mode` emits no summary event (other windows of a chat learn its mode on their next summary).  |
| Consumer | Desktop 0.11.0 pins this tag; published 2026-11-06 |
| Verification | Tag on `origin` and `github`. Same tree: fmt, clippy, release build, simulated benchmark, node 22 of 22, WebKit fixtures 98 of 98, page suite 61 of 67 (the same 6 fail on v0.35.0). Fresh clone via `verify-release.sh v0.36.0` passed protocol, version and clippy, then stopped at the 5 `ark-browser` Chrome-start timeouts (environment) |

# Core 0.35.0 release

| Release state | Value |
| --- | --- |
| Latest tag | v0.35.0 (2026-11-05). Claude Code serves ARK's system prompt from its cache (ADR 0102). |
| Change | The system prompt names no project; on Claude Code a turn's preloaded actions arrive with the second request; a reply after Claude Code's structured-output enforcement is not asked again |
| Measured | 5 coding tasks x 3, live `claude:sonnet`: est. cost per success $0.080 to $0.047 (Claude Code $0.069), fresh input 211k to 88k tokens. Evidence `../board/evidence/ark-vs-claude-code-20261105/` |
| Consumer | Desktop 0.10.2 pins this tag; published 2026-11-05 on the Mac download and updater |
| Verification | Tag on `origin` and `github`. Fresh clone of `origin` at v0.35.0: version, fmt, clippy, release build, simulated benchmark (no delta) and 128 test binaries pass. Known environment failures only: 5 Chrome-start timeouts (`ark-browser`) and the 6 page tests that fail on v0.34.0 and v0.33.2 too. Logs `../board/evidence/ark-vs-claude-code-20261105/release/` |
| Not covered | orchestrated agents (`agent.rs`) still name the project in their system prompt; Claude Code's own structured-output enforcement retry |

# Core 0.34.0 release

| Release state | Value |
| --- | --- |
| Tag | v0.34.0 (2026-11-05). Compact Automations cards and the Work home. |
| Change | Automations as compact cards; Work as composer over grouped open work; runs open in the normal chat; `work-chat` and `automation-editor` views removed (ADR 0097) |
| Consumer | Desktop 0.10.1 pins this tag and opens the receipt's conversation instead of `work-chat` |
| Evidence | Web tests and real-host `page.rs` scenarios in `../board/evidence/automations-work-cleanup-20261105/` |
| Checks | Local and public fresh-clone (`verify-release.sh v0.34.0` from GitHub): fmt, protocol, version, clippy, Node 22/22, WebKit 97/97, release build and benchmark pass. Two `ark-browser` tests (Chrome takes over 10 s to start under swap) and six page tests fail the same way on v0.33.2 on this Mac |
| Not in this change | Deleting an automation (no runtime operation yet); webhook setup, execution inputs and per-step agents have no page control |

# Core 0.33.2 release

| Release state | Value |
| --- | --- |
| Tag | v0.33.2 (2026-11-04). Public checks recorded below. |
| Consumer | Desktop0.10.0 pins this tag after publication and fresh-clone qualification. |

The integrated source combines Design Studio support, direct assigned-agent Work chats,
compact automation controls, explicit automation creation and the native Computer backend.
Stored records remain compatible. Public Computer adapter changes are documented in the
changelog and ADR0095. Remote0.32.5 delivery documentation is merged into this history.

The implementation passed complete Core CI and two independent reviews before release.
The release metadata snapshot requires full CI and public fresh-clone verification.
Evidence: `../board/evidence/integration-release-20261104/` plus the local-integration,
work-automation-ui and studio-polish evidence folders from3November.

Unfinished phone-listener work, managed Blender work and inference experiments are excluded.
The normal installed Desktop app/profile is unchanged until verified signed OTA promotion.

Core0.33.0 passed source/public-clone checks and remains published unchanged. Desktop's
macOS11 package exposed an upstream bridge build-target coupling afterward. Core0.33.1
vendors only the exact pinned macOS crate and isolates its native source target from the
application target. Runtime source and application-name lookup are unchanged. The source
still uses a deprecated AppKit name resolver. A future resolver change requires separate
behavior review. Compiler warnings stay enabled; no pragma or warning flag is disabled.
Full release and fresh-public qualification must repeat for this patch.

Core0.33.2 corrects Computer opening a stopped application. Only the initial typed
AppNotFound inventory result reaches the existing guarded launch. Permission, timeout,
launch and post-launch errors propagate. Packaged native name and bundle-ID checks are
required before Desktop publication. Full source and public-clone checks repeat.
