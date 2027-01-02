# Changelog

## [Unreleased]

## [0.92.0] - 2027-01-02

### Changed

- An agent on a fixed model, or on the default one, also goes on with another ready model when its provider reaches its usage limit: the model chosen stays first, then what "ARK chooses" would go on with under the person's rules, and never a second account, a lent sign-in or a model billed per use unless the person allowed it. A limit wait stored before a restart tries again at once. With every model at its limit, work still waits for the earliest reset (ADR 0187, amendment).

## [0.91.0] - 2027-01-01

### Added

- An agent on "ARK chooses" goes on with the next ready model when its provider reaches its usage limit: an account at its limit is skipped until it resets, a switch in the middle of a run repeats no tool, and the work stays with that model until its task ends. The person's rules say which models each kind of work uses, and `agents.prefer` sets them and keeps the one before. ARK never moves work by itself to a model billed per use. A model fixed by hand waits, and its waiting line offers "Use another model", which goes on at once (ADR 0187, amendment).
- Settings > Usage shows how much of each AI plan is used and when each window resets, and ARK's use by agent, model or day. A quiet line above the composer says when a plan will run out before its reset. A paired device reads the same report (`GET /client/v1/usage`, protocol 1.19).
- Chats open sooner: older turns load while you scroll, and the next chat is read ahead from its row in the sidebar.
- Two chats at work in one git repository no longer share a checkout, also two chats of one agent: the second gets a copy on its own branch, and its chat shows the branch, the changes and a button that brings them into your folder (ADR 0190). A chat with unfinished work in your folder stays there. A Bring that fails puts your folder back as it was (after a crash ARK changes nothing there and names the files), and a copy with anything not in the default branch stays. `Engine::workspace_dir` answers the folder of the run and `Engine::chat_dir` that of a chat; `Orchestrator::agent_copy` and `bring_agent` take the chat; `ark_orchestrate::OrchError` has a new variant, `NotBrought`.

### Changed

- Claude lists Haiku (`haiku`) as a model.
- Long work uses less of a subscription: an agent's provider session is renewed at 100k tokens at most (was 200k), and each request into it is sized for a 64k window. What you added while it worked, your answers and refusals, and the files it wrote stay in full.
- While an agent works, its chat shows what it says and one line, "Working" with the time, or what a long step is for or waits for. The steps open from that line, as they do from "Worked for" after (ADR 0131, amendment).
- A message sent while an agent works: the agent is told to act at once on one that changes the work under way, to do anything else after that work, and to say which.
- Dictation is written by the computer you speak at, also in a chat that runs on another one. Words said in a chat stay in its draft if you open another. `chatView` takes `draft` and returns `leaveDraft()`.

### Breaking

- `ark_interact` `Activity` has a new field, `working`.
- `ark_model::Usage` has a new field, `context_tokens`: a Claude Code call that holds two
  requests adds up their input, and the thread was counted as twice as long and rotated early.

### Fixed

- Choosing "ARK chooses" for an agent on a computer with an older ARK says to update ARK there. It answered with a list of providers (ADR 0187).
- The menu of an agent's recent chats keeps the last list when it cannot load, with Try again under it.
- A busy or blocking service no longer signs you out: only its answer that the sign-in ended (`invalid_grant`) does. A 429 or a 403 on a token refresh leaves the account and connected apps as they are.
- A phone's home, chat list and Done open faster with many tasks: each request reads them once, not once for every agent.

### Security

- On a runtime with an owner, a joined computer that is not the owner's can no longer open, read or use a terminal or the browser, there or through it on another computer. Both held the owner's sign-in.
- A computer lends its sign-ins without being told to only to ARK Cloud. For a self-hosted runtime the switch is off until the person turns it on (`lend_sign_ins`).
- A lent reply that fails answers a fixed sentence. What the CLI said stays in the lending computer's log.

## [0.90.0] - 2026-12-31

### Breaking

- `ark_orchestrate` `Brief` has a new field, `said`.
- `ark_interact` `Activity` has a new field, `failed`.
- `ark_runtime::session::Turn` has a new field, `goes_on`.
- `ark_orchestrate::TaskNode` has a new field, `waits`.
- `ark_tools::ProducedArtifact` has a new field, `runnable`.

### Added

- An agent's chat is read in one call: `task` takes `tasks` and `agent` and answers their work and what the person sent the agent (`Orchestrator::histories`, `Store::list_person_events`). A chat view can offer `Show earlier turns` (`render(turns, { earlier })`).
- A phone can read what an agent says between its actions, with the steps under each, and the words it is writing (protocol 1.18: `turns` in a chat read, `words=1` on the events stream). `Orchestrator::tasks_trace` and `writing`, and `Store::list_task_events`, are new.
- A phone is told who works with whom (protocol 1.18: `links` beside `agents` in `GET /client/v1/agents`), by the same rule the window draws, for this computer and the linked ones.
- A question an agent leaves you as a ticket reads "Needs you", not "To do", and is listed in Now with its first line and the face of who asked. "Open chat" opens that agent's chat.
- An agent can be made with, or set to, "ARK chooses" as its model, and you can write to it (right-clicking an answer on the desktop names the model that wrote it): ARK picks a connected model for its work, never a pay-per-use one or Fable.
- You can comment on a ticket in its panel. The agent working on it gets the comment in the chat of that run, on this computer or another; with nobody at work it is kept and the next run reads it. A comment that cannot be sent stays in the box and says so.
- On a computer in Spanish, lists, their add sheet, their empty states, the add-plugin sheet and a plugin's More and Changes read in Spanish, and inside a plugin a list is called what its tab says.
- A plugin table can say what its tab is called (`ark_core::plugin::Table::tab`), so an updated POS names its tabs in Spanish over the same lists.
- `ArkUi::serve_with_host` hands the app the running host while serving, as the window does; a runtime served with a one-time token now also dials a runtime it joins.
- A question on a paired phone's Home says which chat it waits in (`chatId`, protocol 1.18), so the phone can open it.
- A paired phone can list notes and read one, with its tasks and what you decided (`GET /client/v1/notes`, protocol 1.18). A note named like a file that holds keys is not sent.
- A paired phone can read what each turn of a chat changed, file by file, before and after (`GET /client/v1/chats/{id}/changes`, protocol 1.18). Files that hold keys are not sent. Of a linked computer's chats, only the changes of one it made for this computer are read; the others are not read yet.
- A paired phone can add a task to a project, with a day or a time (`task.create`, protocol 1.18).
- A paired phone can change or clear the day and time of a task (`task.change` with `due`, protocol 1.18).

### Breaking

- `ark_orchestrate::TaskSpec` and `TaskRecord` have a new field, `started_by` (`StartedBy`), `Mail` has `by`, and `ark_runtime::steer::SteeringInput` has `owners`.
- `ark_model::Provider` has a new method, `may_be_lent`, false by default: a provider that wraps others forwards it.
- `ark_ui::access::Tokens::computer_code` and `computer_code_named` are gone: use `computer_code_for`, which takes the name and the ARK Account.
- An app that calls `Host::call` or an `Orchestrator` for its person says so with `per_agent::started_by_owner(true, ...)`; otherwise that work is not lent a sign-in.

### Changed

- On a shared ARK, a lent AI sign-in serves only its owner: their chats, tickets, schedules, group messages, agents' tasks and other computers use it, and nobody else's do. A computer lends only if its join code was made for the owner's account with `computers::invite_for`; a code from Settings, Computers names nobody. In a chat several people write in, the result of each person's work goes back to that person's turn. One that joined before is asked to join again and keeps its place.
- A computer that joins the same runtime again keeps its id, name, agents and chats, and its old credential ends when it first dials with the new one. A join that fails, or whose answer is lost, leaves the place it had.
- Another person's computer that runs the owner's schedule runs it as its own, and cannot resume it once paused. What it writes to an agent waits while the agent works on the owner's lent sign-in.
- Copies of a project now also leave out an untracked `credentials.json`, `.git-credentials` or `.aws/credentials`, as they do other files that hold keys.
- A program that asks how a team stands (`team_status`) gets its unfinished tasks, the last 10 finished and a count of the older ones, not every task it ever sent. `get_result` still reads any one by its id.
- For apps built on ARK: `guard::CallGuard`, `guard::Verdict`, `Harness::guard`, `Engine::guarded`, `Engine::call_guard` and `Provider::host_controls_tools` are removed. Nothing but tests used them.
- A yes to Install or Connect from a phone or another computer no longer lets the call go on with nothing installed or signed in: it says where to press it, and a restart halfway asks again (`Question` has a new field, `yes`).
- ARK no longer runs at most 4 to 16 tasks at once: a task starts while this computer has memory for it, leaving you a share, and otherwise waits for its turn. Your own message never waits behind agents.
- How many requests an account takes at once is no longer fixed: a subscription goes up while the provider answers and comes down when it refuses. An API key never goes above what it did before.
- Work that progresses goes on: a turn no longer stops at 40 steps (200 unattended), and a request no longer stops at 8 agents created or started. Repeating itself, your budgets and Stop still end it.
- After a restart, the tasks of one chat go on oldest first, and one that had not started takes a free chat instead of waiting behind a newer one.
- A connected program can keep 1,000 unfinished tasks in a project, as many as one call may name (was 20): a guard against a program that loops, not a working limit.
- The window’s Plan screen is called Tasks, as on the phone. Links and stored views keep working.
- A question about a command written for one time (several lines or commands, a heredoc, an inline script) no longer offers "Always allow": the saved rule would never match again. Rules already saved stay.
- Now no longer lists the tasks due today; they are in Tasks. Now holds what happened and what waits for you.
- An agent says what it understood and how it will go about work of several steps, then one line when something changes, beside its calls and with no extra model call. One that starts with no words is asked for some along with its first results. While a turn runs, the steps fold under the message that started them.
- A command's row says what it is for (`process.start` takes an optional `purpose`).
- A long message to an agent shows its first 8 lines and a round arrow that opens it.
- On the first screen, the third example asks for work that repeats every week.
- A task that has not started says why, in grey: "Next, after …", "After <agent>: …" or "Starts when a place is free", instead of "Waiting to start" in amber.
- An agent is no longer limited to 8 background commands (40 on a computer): one starts while this computer has memory for it, and a task keeps the results of its commands until it ends.
- A phone's list of agents works out who works with whom without reading every past task (10,000 tasks: 95 ms to 1 ms for that part). `ark_orchestrate::project_handoffs` and `Store::one_task_per_handoff` are new.

### Fixed

- A press on **Bring in** holds when a row of the list changes at that moment. It was lost, and nothing came in.
- A menu closed as soon as it opens stays closed, and the next Escape does what it should.
- Clicking several agents quickly shows the last one. When the project of an earlier click landed late, the last click was dropped with "Could not open Writer. Try again."
- A message that was confirmed as sent no longer reads as "could not confirm", and lists no longer come out of order, when two times fall within the same second. The store reads time order in its indexes, which it replaces the first time it opens; stored rows do not change.
- Opening a task or a chat no longer reads every event of a project: the store indexes events by task, once, when it opens (under a second on 100,000 events).
- Closing ARK no longer waits for a command an agent is waiting for: the command is stopped and the work goes on after the restart. A change under way still finishes first.
- Work a restart cut, once it ended well, no longer shows "Interrupted before it finished." above its answer, and the request is not stored twice: the line is a step under "Worked for".
- After ARK restarts (an update, a quit), an agent can run again a command that stopped with it or had failed. Before, it was told to start it again and then refused, so it ended without doing the work.
- A ticket's history names agents as you read them, says a step repeated in a row once, and shows the time it happened instead of "now" after a minute.
- A task that needs you shows, in Tasks, the first line of what is asked: the same words Now shows.
- Questions from agents show one at a time; Now lists them all.
- After a restart, an agent is told what it already said to you, so it does not say it again.
- A step the AI got wrong and tried again is no longer red: its words are in the step when you open it.
- Continue after you stopped an agent's work stays on the same ticket, and the phone offers it too.
- A list inside a list in an answer is drawn inside its item, not as more items of the outer list.
- Editing, rewriting or restoring a file keeps its permissions, so a script stays runnable and a private file private; a link stays a link (`ark_os::fs::write_atomic`).
- What an agent says between its calls stays in its chat: opened midway, after a reload, a lost connection or a restart, and in chats from before. An orchestration event carries it (`OrchEvent::said`), and a task in the graph what is being written now (`TaskNode::writing`).
- When a command's result is cut, `get_evidence` on it now reads the missing lines for as long as the command is kept; after that the cut line says to run it again. Before, it only returned the cut text.
- While a phone's change takes long (a new agent on another computer), the runtime goes on answering everyone else. Before, no new connection was served until it ended.
- An agent that waits for a long command goes on the moment it ends: it can wait 15 minutes on the command itself, not 5.
- A ticket with a time starts then, also when the chat gives it to another agent or reopens it.
- A ticket's history no longer repeats its own title after "started it".
- A deleted agent of another computer no longer comes back when that computer answers a question asked before the delete.
- A new question no longer takes the keys from the question you are answering.
- A ticket's history says "gave it to you", not "gave it to the person".
- Now, Tasks and the sidebar open an agent's work the same way, in that agent's chat: a finished item of Now opens the chat it ran in there.
- An answer to a question that fails to send says "Not sent. Try again." on its card, wherever it was answered.
- The phone's chat list no longer shows an empty chat for each project of another computer.
- A phone gets where each agent lives from its own computer too, and `GET /client/v1/computers` lists the computers that joined, in `joined`.
- Agents you make can hand work to each other from the start, older ones too unless you had set who works with whom; a hand-off that did not happen says so in the chat (ADR 0189; `Orchestrator::spawn_for_person`, `Activity::notice`).
- The changes of an agent's chat open when the agent works in its own folder: the diff, a comment on a line and Restore work, not "Could not read the changes".
- Sending a project to another computer names the files with keys it left behind (the first 3, then how many more), never what they hold.
- After Undo or Redo of an agent's move, the chat that asked for it says which folder the agent works in, so its next answer no longer names the old one.
- A Search result that is an agent's chat opens it as the agent's, with its name and its box writing to it, not to ARK.
- In an app with only its agents the window never shows a chat that belongs to no agent: at start it opens the agent you were with, and it stays with your agents when a project changes, a computer does not answer or a screen closes. Old chats with no agent are in Search, to read.
- Opening a window or a project no longer stores an empty chat.
- The example of the guide keeps what it sends until it is answered: a second press, or one after a lost answer, writes it once.
- The example of the guide says that the lists could not be read, instead of showing them as empty, and the guide shows how to read typed values, emptied numbers, cell edits and more than 200 rows.
- What an agent run by another program writes while it works on a task it was given shows in ARK Desktop as it writes it, not only at the end. It is live only: after a reload the last message stays. The web page and the iPhone do not draw it.
- A chat an app draws (`ark.chatView`) adds to a turn where it is. Before, every step drew the whole turn again, and a selection, an opened step or the place where the person was reading was lost. Text being written keeps its paragraphs, lists and code in place too.
- `ark.chatView`: `working.waits` says a run waits, in its live line; `was` gives a turn the key it had before.
- A scheduled task with a helper of its own no longer reads "its agent was deleted", and can be run now.
- After ARK is closed or crashes, the next run is told which of its commands stopped with it, and the chat says it was interrupted without opening its steps.
- A chat you stopped has a Continue button by "Stopped.", also on the phone: one press goes on with the work.
- Work an update or restart cut in the middle of a command goes on by itself in the same chat: the agent is told what was cut and checks before doing it again, instead of the task failing.
- A phone that asks for a chat this computer does not have is told the chat is no longer available, instead of losing the connection.
- Closing what you opened from the Tasks calendar puts you back on its event, also when the calendar was read again meanwhile.
- Work stopped by a provider's usage limit no longer fails: it says "Waiting for Claude, until 03:20" on Now, the ticket, the chat and the phone, and goes on by itself in the same chat at the reset, also after a restart. Stop, or another model, ends the wait at once.
- Restoring a deleted script brings it back runnable (Mac and Linux). A restored deleted file is readable by you alone; versions kept by an older ARK restore as before.
- A ticket open on the board stays as you are using it while agents work: an open menu, a press, the focused control, what you typed and the scroll place are no longer lost when it is read again.
- A task just opened no longer takes the focus to its title after you already clicked into its description, so what you type stays where you put it.
- When the account service is down or fails, `AccountError::Unreachable` says "Not available now": no status number, and no request to check the connection.
- A follow-up sent from a phone to a chat started from Tasks, while the chat was still answering or just as it ended, waits and runs next. Before, the phone showed it as sent and it could stay without ever running.

## [0.89.1] - 2026-12-30

### Fixed

- ARK builds with Rust 1.90 again, the oldest version it promises; `scripts/ci.sh` now checks it.

## [0.89.0] - 2026-12-30

### Breaking

- `ark_runtime::ApprovalDecision` has a new variant, `Unanswered`; `EventKind::Answered` has `unanswered`, and `TaskRecord` has `missed`.
- A chat is started by `Session::create` with a `NewChat`. `Session::start_named`, `start_named_model`, `start_with`, `Ark::start_named_session` and `start_named_session_model` are gone.
- Removed, nothing used them: `ark_core::CapabilityCatalog::slugs`, `ark_model::Cli::install_blocker` (use `install_blocker_where`), `ark_model::cli::session_prompt` and `render_delta`, `ark_reach::Ssh::unshared`, `ark_runtime::distill::common_distiller` (use `DistillerSet::with_common`), `ark_store::Store::records_in_states`, and on a record transaction `create_execution_session`, `execution_invocation`, `quota_used`, `records_matching_states`, `records_states_after` and `records_matching_due`.
- `ark_orchestrate::OrchError` has a new variant, `AlreadyAnswered`.
- `ark_store::Store::try_workspace_fence` gives an `ark_os::lock::Locked`, not a `File`: letting go of it unlocks.
- `ark_orchestrate::WorkStep` has a new field, `kind`, and `WorkChange` a new field, `comment`.

### Added

- A Social plugin, in `examples/social-plugin`: your accounts, posts with their photos, videos and captions, and a calendar of them. A post says Published only with its link. It does not publish by itself yet.
- A row of Now (Working, Today, waiting or finished) opens its work beside Now, in the panel Tasks uses: the ticket, or what the run says when it has none. It shows what the agent does now and the ticket's comments and activity.
- A paired phone is told when a chat's last turn stopped halfway and can go on (`canContinue` on a chat read, protocol 1.17): sending "Continue" goes on, as in the window.
- Work a program outside ARK sends (`send_task`, with an optional `title`) is a task on the board, in progress while it runs. It is To do until its run starts, as is work handed to an agent.
- Agents say on their task what they are doing: comments, kept apart from its history. Agents on Claude Code or Codex do not yet.
- Search finds finished work by what was asked, the answer or a file name, and opens its chat. Every typed word must be in a row, in any order; `-` and `_` count as spaces. Finished work is kept 7 days.
- In the sidebar, what failed or stopped goes on a second line under its chat.
- Agents are told before they try that a note does not reach another computer: `agents.start` does.
- `ark.log` says when the runtime opened and closed, with its version and why it closed (an update, quit, or the system); `ark_ui::Host::closing` names the reason.
- A paired phone reads and changes the tasks of linked computers too, as the Tasks page does (`tasks.list`, `task.change`).

### Changed

- A yes to Install from a phone or another computer installs on the computer that asked, says there how it ended, and the call goes on once it finished; a failed install asks again, saying what failed, with Try again (also on the phone), and the call does not run unless it installed. A yes to Connect says where to press it, and a restart halfway asks again (`Question` has a new field, `yes`).
- A run that had a question close says first what did not run ("Not done: nobody answered in time"), and a scheduled run that fails that way no longer counts toward pausing its schedule.
- A question nobody answers closes after 10 minutes, or 10 minutes after your last message in that chat; a scheduled run waits until its next time. Nothing runs and nothing is granted, the agent goes on with the rest, and a late tap says "This question closed. Nothing ran."
- A finished row of Now shows its whole answer in the side panel, not in place. Two running works of one agent are two rows.
- Told to read "my Gmail", Slack or WhatsApp, an agent is told where the person's accounts are: an installed app when the Computer is on, else the signed-in browser, where the person signs in once. A connection says it does only what its line says, so Mail, which sends, is not offered to read mail.

### Fixed

- Moving an agent asks the other computer only about the model it uses, so slow AI programs there no longer leave the move waiting. ARK also no longer says a store it has just closed is held by another writer.
- A plugin's screen with something under its calendar no longer draws it over the month: the screen scrolls.
- While an agent waits for a command it started, its row in the sidebar and in Now says so and for how long ("Waiting for a command, 4 min"), instead of only "Working".
- A question's "Open chat" on Now opens the agent of the question's own project, not one of the same name in another.
- Deleting a task has the same Undo on its card, its panel and in Tasks, and closing the page during it no longer brings the task back. Assigning a task on the board moves it to its new owner's computer.
- A chat that an agent set to Ask first opens says Ask first, not Auto.
- The title of a chat made for work is cut at the same 80 characters as every other title.
- A new network connection no longer reads the computer's certificates again: 0.6 ms instead of 106, and no wait in line when many start together (`ark_os::http`). A certificate added while ARK runs counts after a restart.
- A message to a chat on another computer keeps its pictures, its mode and `queue`. One that cannot go is refused and nothing is sent.
- A task from outside that waited for another now opens its own chat if the program's chat is busy when it can start, instead of waiting its turn there. It keeps the same permissions.
- A task stays "In progress" while any of its runs works, your own included; your chat cannot move it then. Cancelling your run before it starts puts it back in "To do".
- Denying an approval or stopping a task from Work now teaches the agent, as it does elsewhere. Stopping there waits up to 3 seconds, once, for the runs to end.
- A question answered in one place stays answered: a second answer from another window or phone changes nothing and no longer keeps "Always allow" after a "Not now". A window's answer counts before the install or sign-in it starts, and one that came second closes its card and says "Already answered". An answer that arrives while ARK is closing is refused and the question stays open.
- The waiting list stays as fast as on the first day: it reads what is unfinished and the last 7 days, not every task ever run (`ark_store::Store::records_in_states`, which nothing called, is now `tasks_open_or_since`).
- One damaged task record no longer stops Work from loading: it is skipped, logged with its id and left in the store, and its item is given to nobody else.
- When ARK's account service cannot be reached, everything waiting for it gets that answer
  together, not after one 20-second wait each. Checking the account and Sign in always ask again.
- Work that did not finish leaves "Needs you" and its count once you go on in its chat and that finishes.
- While an agent works, the box says what Enter does: "Add to this job, or ⌘↩ to do it next" ("Add to this job" on a phone or a narrow window).
- With a project picked, Now still shows what needs you in every project, so it no longer says nothing does while its count says 1; who is working, today and what you have already seen follow the pick.
- A chat with an agent on another computer shows the parts of a split job, one line each that opens it.
- Opening a chat with nothing waiting no longer reads the waiting list (it was read once for each chat); it is still read when what waits changes, when the connection comes back and when you open it.
- A question on Now from an agent on another computer has "Open chat" too, and it opens that computer's agent, not one of the same name here; a computer that is away shows no button.
- While the computer of the chat shown does not answer, the page no longer asks it for the context size or for dictation; it reads both once when it is back.
- Opening a project's store, changing its folder, installing a skill package or fetching ARK's browser again just after the last time ended no longer says it is busy when ARK was starting a program at that moment.
- Plugins no longer lists what cannot be added here, unless you have it already. This computer's plugins come first, then the app's, then your account's.
- The terminal of another computer is fitted again when the window changes size, and its shell is told the new size.
- When an agent is given only the end of a command's output, a first line now says that the start is missing, and how much when that is known.
- A task of Claude Code, Codex or OpenCode that waits for the project folder no longer takes one of the running places, so other agents start meanwhile.
- A computer that cannot be connected says why in plain words, with the one button that helps. A changed identity stops and offers no way past it.
- Removing a computer asks in place, as removing a tool server does: press Remove, then Remove?. Escape takes it back.
- Notes opened from a page with its side panel open no longer stays empty: a note opens once there is room.

## [0.88.0] - 2026-12-30

### Breaking

- `ark_orchestrate::OrchError` has a new variant, `InProgress`: a run works on the item.
- `ark_ui::copy`: `changes` takes a `Side`, `apply` takes a `How`, and `Applied` has a new field, `gone`.

### Added

- After files are brought from another computer, the line above the composer has Undo until your next message starts a turn: it puts back what the bring changed, deleted or added. Files you changed since stay.
- A paired phone can mark a task done, reopen it, hand it to an agent of its project or continue a stopped one (`task.change`, protocol 1.16).
- A paired phone can read the tasks of the computer it is paired with: `GET /client/v1/tasks` (`tasks.list`, protocol 1.15).
- The sidebar puts an agent that needs you first, after ARK and your pins, when the list is made; nobody jumps only for asking. A split chat says "2 of 4", so its name has room. An agent whose working chats are listed under it no longer repeats "Working".

### Fixed

- A send or bring back no longer replaces or deletes a file that changed while it ran: it asks Keep or Take. For a send, the other computer needs this version too. A bring back that stopped halfway no longer asks about the files it had already brought.
- A file the other computer cannot take (a folder or a link is in the way) is named, not counted as sent, and no longer stops the terminal there from opening. Equal copies ask nothing.
- Files that hold keys (`.env`, `*.pem`, `*.key`, SSH keys and the like) that git does not track stay on the computer where the project lives: they are not sent to another computer, and nothing brought back replaces or deletes them (ADR 0052).
- Settings: the "Keep agents on" card no longer touches the computer card below it.
- Renaming a chat now shows at once in other open windows.
- File sizes are written the way your country writes numbers ("1,5 MB"), the same everywhere.

## [0.87.0] - 2026-12-30

### Breaking

- `ark_proc::Start` has a new field, `owner`; `Refused::Limit` names the caller's own commands, and `Refused::Full` is new.

### Added

- An agent can split a task over new chats of its own and join the results: up to 4 parts at once. They do no more than the chat they came from, and spend from its limit (ADR 0186).
- A split task shows in its chat: one line per part that opens it, and "3 parts, 1 done" on the chat's row in the sidebar. The parts add no rows of their own.
- The client API (protocol 1.14) lists what each agent did, `GET /client/v1/done` (capability `attention.done`), so a phone app can show it as Desktop does.

### Changed

- Up to 16 agent tasks run at once, not 8: one per GB of memory ARK may use, at least 4. A subscription's limit of 8 now counts the requests under way, so a task that waits for a command no longer keeps another in the queue.
- Work that another agent hands over no longer waits while the agent works in its first chat: it takes a free chat, else a new one, that does no more than the first.

### Fixed

- Signing in with a login of the Vault: a frame of another site that the page already had open is held before ARK types the password. A page made to send its form into such a frame could get the password out to that site, when the computer was slow.
- A command that begins with `(`, a comment or a shell word such as `setopt` runs, instead of the answer that it is not installed.
- Agents are now told to wait for a long command on the command itself, which answers the moment it ends, and not with a fixed pause of up to 15 minutes.
- A new chat, another chat or another project chosen while ARK’s latest chat is still opening stays on screen: the late one no longer replaces it.
- Updating a computer keeps the program that works until the new one has answered: if the new one stops, the old one runs again; if it is only slow, it is left to finish; and a restart of that computer halfway never stops a later update.
- A task that goes on after a restart no longer hands a colleague the same work a second time: the hand-over made before the stop is the answer.
- A trace now has a first-token time for a reply that only calls tools or starts by thinking, with Claude and with API and Ollama models. Codex and OpenCode send nothing that ARK reads before the reply ends.
- Settings on a narrow screen: a row whose title and controls do not fit on one line puts the controls under the title, so nothing runs past the edge or gets squeezed.
- Settings › Computers says how many agents stay on this computer, and why, beside "Keep agents on".
- Agents no longer refuse each other's commands: each chat runs up to 8 at once (on the computer 2 per GB of memory ARK may use, 8 to 40), where 8 was the limit for everyone, and a refused one is told to wait or stop its own. The output of an ended command is no longer lost to other agents' commands.
- Agents are now told to write to you, progress notes included, in the language of your latest message or their brief, unless told otherwise.
- A browser screenshot asked for with an open no longer hangs for 30 s: browser actions run one after another.

## [0.86.0] - 2026-12-30

### Breaking

- `ark_runtime::per_agent::Owner` has a new field, `browser`: whether the model has `browser.open`.

### Changed

- Agents are now told to ask for all the reads and searches that do not depend on each other in one reply, so a long task can take fewer steps.
- A command that ended gives the agent up to 8,000 characters of output, not 2,000 (`process.start`) or 4,000 (the contained run): the start and the end, whole lines, and how many are missing between them. A process still running keeps 2,000.
- An agent can wait for a command to end with one check, not many; the step says "Waiting for…".
- A step that checks on a running command says which, where known: the tests or the build.

### Fixed

- An agent that wants to look at a picture of the project no longer opens it in Preview and then asks you to let it see the screen: the command is refused and it reads the file itself, which asks nobody.
- A failed `web.fetch` says what to do next: a missing page is not tried again, a refused one names `browser.open` or another source, and a file says it cannot be saved.
- The browser waits 30 s to start, not 10, and says when it crashed.
- A path with nothing there names up to five real ones.
- Listing agents reads the task records once: 5.1 ms to 2.7 ms with 500 tasks.

## [0.85.0] - 2026-12-30

### Added

- Settings › Computers, "Keep agents on": new agents are made on the computer you choose, and the agents you already have go with one press, each when it is idle. An agent with a folder of its own stays with its files.

### Changed

- Told to read "my Gmail", Slack or WhatsApp, an agent is told where the person's accounts are: an installed app when the Computer is on, else the signed-in browser, where the person signs in once. A connection says it does only what its line says, so Mail, which sends, is not offered to read mail.
- The closed line of a step says what is happening in plain words: running the tests, building, searching, reading files, saving a version, otherwise running a command. No program's name or process id. The command and its output are in the opened step.
- The approval of a kept command shows every line of it, as written, never cut.
- An opened step shows what it did and what came back; the action's name, its arguments and its full output are one press away, under "Details".
- The client API (protocol 1.13) lists an agent chat's `/` commands and runs `compact` and `skills`, so a phone app can offer them.
- A subscription agent keeps its provider session up to three quarters of the model's window (64k to 200k tokens), not 64k: a long task reads the same things again less often. Each call of a long session is billed for more tokens, most of them cached. `ARK_SESSION_MAX_CONTEXT` still sets the limit.

## [0.84.0] - 2026-12-30

### Breaking

- `ark_orchestrate::TaskSpec` has a new field, `title`: a struct literal must name it, or start from `TaskSpec::new`.

### Added

- In the sidebar, a click on a project's name shows only that project; a second click shows all again. Works with Enter and Space too.

### Changed

- A program's tasks for one agent run at once: each takes a chat of its own that is free, else a new one. Before, they waited for each other.
- A Claude, Codex or OpenCode subscription runs 8 tasks at a time, not 2: as many as ARK runs in all. `ARK_<ACCOUNT>_CONCURRENCY` still sets it.
- The token limits of a run and of an agent's day count new tokens only, not the ones the provider had cached. A long run was ended at 4,000,000 when most of it was the same conversation sent again.
- A board item's title is at most 80 characters and never cut with "…": longer words give a short title and the whole text as its description. `agents.start`, `agents.delegate` and `work.later` take an optional `title`, and `TaskSpec` has a `title` field (ADR 0134). A client's work item has `note`. A description over 8,000 characters is refused.
- A task's panel reads like an issue: the whole title, a description under it (links open), and state, who and when as chips with icons. A task or schedule that exists saves each change at once, with Undo; title and description save together, and typed words survive a reload or a failed save. Open chat, Start now and Delete are beside Close. A stopped task shows one line and Continue. Schedules open the same panel.
- Titles show whole, up to three lines. A card names its note only when several boards show together.

### Fixed

- An empty reply no longer ends a task as done. The model is asked again; a second one in a row ends the task as not finished.
- `get_result` says `not_finished` when a task stopped before its work was done.
- A chat with a program's work is named by the work it does now, not by its first task and the program's name.
- A picture of a page taken right after it opened no longer fails with "Not attached to an active page".
- A task that waits for its agent or for a free place says "waiting for its turn", not that the agent is busy or how many slots an account has.
- A command with a wrong path says which path is missing, not that a program is not installed.
- A board item no longer shows a task id, a limit's name or seconds: it says why it stopped, or "It did not finish.". Items saved before are shown that way too (ADR 0172).
- A task's description was never shown: the page put the board's name in its place. Moving a task to another computer now takes its description.

## [0.83.0] - 2026-12-30

### Fixed

- A message sent while an agent on ARK Cloud or another computer works no longer answers "That operation is not open to a computer that joined". The agent takes it as its next task (ADR 0147). `message_agent` takes an optional `request_id`, so sending it again does not run it twice.

## [0.82.0] - 2026-12-29

### Breaking

- `ark_interact::attention::Item` has a new field, `done`.

### Added

- An HTML file opens as the page it makes, at a phone's, a tablet's or the full width, with Source for its code. It is drawn again when the file changes. The page runs apart: it loads nothing from the network, keeps nothing, and sees nothing of ARK (ADR 0182).
- `documents` takes `designs: true`: only the HTML files in a folder named `designs`.
- An app's view can be kept in the sidebar and taken out of it: `ark.keepView(id)`, `ark.keepsView(id)`. `ark.previewFrame` draws a page small, `ark.ask(text)` puts words in the message box where the person is.
- Now says what each agent did: what you asked, the start of its answer, the files it left and when. A row opens in place with the whole answer. Work on a linked computer is there too.
- `attention` and `attention_all` take `done: true`: also what was read and the ends of your own turns, each with `done` (`said`, `files`, `chat`, `ran_ms`, `seen`). `attention_restore` undoes a clear. `ark_interact::attention::{try_done, try_done_everywhere, see, restore, Done}` and `Links::{done, restore}`.
- A plugin's screen has a side column whose foot stays in sight, a button with an amount, and buttons that go back or stay quiet. On a narrow window what was picked is a bar at the bottom (ADR 0174, amendment).

### Changed

- Reading a result, or opening its chat, no longer takes it out of Now. Only Clear does, with Undo. Work that did not finish is under Needs you, with Try again.
- Plugins and Skills are one screen: the tabs and the search in one bar, what you have first, one action in each row, and the same action at the top of its page. What is so reads as words ("Connected"), not as a button that cannot be pressed.
- A skill is added with Add. Removing it offers Undo in place of a question. Which computer it is on shows only when it is another one.
- Being signed out no longer reads as a failure in Plugins.

### Fixed

- The Processes panel fits its output without a resize loop.

## [0.81.0] - 2026-12-29

### Breaking

- `ark_orchestrate::UnattendedComputerGrant` and `GrantWindow` are gone, with `Orchestrator::computer_unattended`, `set_computer_unattended` and `revoke_computer_unattended`, and the window calls `computer_unattended_get`, `_set` and `_revoke`. Set the agent's `allow_mutate` (ADR 0181).
- `Orchestrator::acts_unasked` returns `bool`, not a `Result`.
- `ark.action` has no `where: "team"`.
- `ark_interact::fmt::millis` is gone: use `ark_os::time::duration`. `ark_interact::attention::Item` has a new field, `who`.
- `ark_interact::CommandInfo` has a new field, `remote`, and `ResourceOperationKind` a new variant, `AgentCommand`: a struct literal and an exhaustive match need them.

### Added

- `/` in a chat with an agent lists its commands: `/new` (or `/clear`), `/resume`, `/model`, `/compact`, `/skills` and `/stop`. `/compact` and `/skills` run on the computer the chat is on and answer in the chat. They are not sent to the agent. An app gives `ark.chatView` an `agent` to get them.
- A question from an agent shows its picture in the system notification on a Mac (`ArkUi::agent_picture`).
- `ark_interact::agent_commands`, the resource operation `agent_command` and `hello`'s `agent_commands`. `ark_interact::skills::agent_report`.
- `Command::works_held` and `CommandInfo::remote`: which commands of ARK's own chat work while it is on another computer. The page no longer keeps that list.

### Changed

- An agent has one permission, Auto or Ask first. It holds for its chats, its scheduled work, work from other agents and its use of apps. `spawn_agent` with `chats: true` puts its chats in it, and a new chat starts in it (ADR 0181).
- A list a plugin works with is in the sidebar only when you show it. It is inside the plugin.
- Search lists what you look for, with no type words, and no keys on a touch screen.
- Choices such as Repeat and a list's choice fields use the window's menu, not the system's control. A new list's amounts start in your region's currency.
- `ark.empty` draws an app's empty state as the window draws its own.
- While a turn runs, the chat shows its last steps as they end, folds the older ones into one line, and says "Thinking" between them (ADR 0131, amendment). A step says its own time from 3 s on; it showed the whole turn's.
- A process start reads "Running git show", not "Starting `...`".

### Fixed

- The list of `/` commands no longer covers the top of the message box.
- A list opened while importing a table stays open when a row changes meanwhile.
- A command that starts with a setting the shell reads (`tmp=$(mktemp …)`) is run, not refused as a missing program.
- A file in the home folder (`~/…`) is said to be outside the project, not missing.
- An agent or a chat set to Ask first asks from its next change, also in work under way.
- Now does not say nothing needs you while today has something.
- A long name in the message box ends in an ellipsis. Settings rows wrap on a phone, and the chosen Settings page is in view.
- Plan's month leaves daily schedules to Week and Day.
- Side pane tabs are capsules, as the other controls are.
- The side pane has one Details tab, which follows the chat on screen. Each chat opened another.
- The side panel toggle no longer shows before the pane has a tab. When it or "Open another chat beside" goes away with the keys on it, they move to the button beside it.
- A turn that answered shows only "Worked for" and the answer. A step it got past, or a restart it went on after, is inside the steps.
- A notification about an agent is titled with it ("Engineer is waiting for you", "Engineer finished", "Engineer did not finish"), not with its place or the app's name.
- A click on a board task whose work has a chat opens that chat; "Open task" in its menu opens the task. "Conversation", "Open chat" in Plan and Now, and a working agent's row open the chat the work is in, not a new or the default one.
- A run's time reads in minutes, hours and days (`45s`, `2m 31s`, `1h 5m`, `2d 3h`) in the chat, the step details, reports and the terminal. `ark_interact::fmt::millis` is now `fmt::duration`, and `workedFor` and `secs` of the page are `duration`.
- A chat row in the sidebar shows the maker of the model it runs on. It showed this computer's default model's maker for a chat of an agent on another model, and nothing for an agent that follows the default. Without a known maker there is no icon.

### Removed

- "Use apps on its own" in an agent's details, and the menu on a project's heading.
- An agent's details no longer repeat its name: press the heading to rename.
- The "my task" icon in a task, and the card that said there are no computers.

## [0.80.0] - 2026-12-29

### Breaking

- `ark_runtime::ApprovalRequest` has a new field, `person_only`: a struct literal needs it.

### Fixed

- An agent set to Auto stops asking at once, also in the work under way and for the question on screen. That work asked until it ended (ADR 0163).
- Work sent to an agent and not started yet follows the agent's Auto or Ask first of when it starts, not of when it was sent.

## [0.79.0] - 2026-12-29

### Breaking

- An agent is not made under the name of one placed on another computer.
- `ark_orchestrate::AgentRecord` has a new field, `moves`, and `OrchError` a new variant, `Move`: a struct literal and an exhaustive match need them.
- `ark_interact::links::Links::rehello` returns the `hello` it read.
- `ark_core::plugin::NeedKind` has a `File` kind and `ark_store::sections::Found` a `files` map.
- `ark_core::section::Value::File` holds `Files`, up to 10 paths, not one `String`. A row with one file is stored as before. An older ARK cannot read a list with a row with several files.

### Added

- A section's file field holds up to 10 files, in order: pictures and videos show in squares, can be moved, taken out and put back, and open large.
- A plugin can have a file field. Its page shows a row's photos (part `files`, a list column of kind `file` for pictures in tiles), where the person adds and orders them. The code hears only how many there are: it cannot read, search, sort or write them.
- A plugin can show a month (`calendar`): the person opens an item or moves it to another day, by drag or by its menu, and the code writes the day.

### Changed

- An agent the person set to Auto does not ask for work another program or a member of its group in Auto sent. Such work always asked (ADR 0163, 0117).
- A chat set to Ask first asks also when its agent is in Auto. It did not (ADR 0123).
- An agent made on the phone, from a board item or with `/agent new` starts in Auto. One made by another agent takes its maker's setting (ADR 0175).
- Moving an agent to another computer, or back, takes its schedules, memory, notes and mode with it. It arrives asleep and starts only after the first computer let go of it, so it cannot run twice by accident (ADR 0114, amendment). The agent's row says when a move waits, or why it was refused, with Cancel or Use it here. If the first computer is lost, the computer it arrived on offers Use it here. An agent on a computer that does not answer can be taken off the list. A paused agent arrives paused. A model the other computer cannot run refuses the move there and names it; coming back, the agent keeps its model. A move that ARK 0.76.2 left on both computers is refused, not repaired. An older ARK is refused before anything is copied.
- An agent on another computer comes back before it goes to a third. A runtime this computer joined cannot move agents to or from it.
- "Always for this agent" no longer serves a different agent of the same name.

### Fixed

- A schedule that cannot start three times in a row says in its chat why it paused. It paused without a word.
- A group's two faces stay in their square in the sidebar and the title bar.
- The name over the chat list clears the Mac's window buttons.
- A Save button's words are centred on a phone, and a menu's rows are 44 px high on touch.
- A picture or video that cannot be read shows as a file and is not asked for again and again.

## [0.78.0] - 2026-12-29

### Breaking

- `ark_orchestrate::WorkItem` has a new field, `outside`.

### Fixed

- A task an outside program set always asks first, also after the person changes it, moves its time, gives it to an agent or writes in its ticket (ADR 0163). It could run without asking, for an agent that acts alone.
- A task that waits for another still waits after its time or owner changes.

## [0.77.0] - 2026-12-29

### Added

- The Vault (ADR 0179): the person keeps logins and tokens in Settings › Vault (with Import from a password manager's CSV), and an agent asks for one with `vault.ask`, answered on a card in the chat. The value stays in the secret store: no action returns it, and tokens are not used yet.
- `browser.sign_in` (ADR 0179): ARK types a kept password on the site's sign-in page and does not hand it to the agent. The site receives it, agents can then act while signed in, and an agent allowed to run programs or control this computer is not fully walled off from it. ARK types only on that login's exact https host, holds the page's requests while it does (and closes a page it cannot hold), keeps a login stopped after any ending but `signed in` until the person says, lends nothing to another computer's hub or team, asks the person the first time (also in Auto) with "Always for this agent", and answers `signed in`, `wrong user or password` or `needs you`. A login that signs in three times in a row, each within 10 minutes of the last, is held too. Settings › Vault shows who may use an item and when it was last used. Chrome's password saving and autofill are off in ARK's profiles.
- `ActionDescriptor::asks_first`, `per_agent::Caller`, `BrowserService::keep_logins`, `BrowserService::sign_in_gap`, `Browser::acting_for`, `TaskSpec::from_computer`, `per_agent::serving`.

### Breaking

- `per_agent::Owner` has a new field, `caller` (`Caller::Chat` for a chat; the default, `Elsewhere`, is lent nothing). `TaskRecord` has a new field, `from_computer`.

## [0.76.2] - 2026-12-29

### Added

- An app can offer something for all agents of one project (`ark.action` with `where: "team"`): in the project's heading in the sidebar, which then opens a menu, and in the project menu.

## [0.76.1] - 2026-12-29

### Added

- An app with only its agents and none yet shows a first screen: one question, the chat's message box and three examples. It needs `ark.newAgent({ start })`; without it the New agent button stays.

### Changed

- With no agent yet the project menu is hidden, and an empty Now offers "Ask for something".

## [0.76.0] - 2026-12-29

### Breaking

- `ark_orchestrate::AgentThread` has a new field, `model`: a struct literal needs it (`None`).
- `ark_core::plugin::Plugin` gains `home` and `from`, and `Table` gains `hidden`. Code that builds them by hand adds the fields.
- `Engine::restore_file` takes what it expects the file to be (`Expect`) and answers `Restored::Done` or `Restored::Changed`. The window's `file_restore` needs `expect` or `force`.

### Added

- `ark.diff` (`lines`, `view`, `onNotes`): one unified diff view, with comments on lines, for an app's own diffs.
- A plugin's lists are tabs inside its page, beside its own screen. The tab bar stays, arrow keys move along it, Escape goes back to the screen, and work half done waits.
- An agent can change a plugin the person uses, also one made by another: a changed version with its own source that takes over the same lists. The person tries it, adds it, and can go back to the original. "Change" in a plugin's menu starts the request in the chat, unsent.
- Screen parts of a plugin: a list and a choice as large buttons (`as: "tiles"`), minus and plus on a number (`step`), a button that opens a new row (`new`), a narrow column (`side`).
- An app's plugin may say its state (`ark.plugin({ state })`), for the one button of its row.

### Changed

- Under an answer, the project files it changed are one line ("3 files changed") instead of a card each. It opens that answer's changes beside the chat, file by file, with Restore and Restore all. A file changed since that answer is not written over without a second step. Spreadsheets, documents, PDFs, images and other files made to open or send stay cards.
- A rail of icons beside the sidebar's list holds Chats, Now, Plan, Notes, your sections and plugins, the app's views and your account. Hiding the list keeps the rail (ADR 0180).
- Documents is no longer listed in the sidebar. Search (⌘K) and links open it.
- With every project shown, the agents under the faces are grouped under their project's name.
- An agent's chats show under it only while they matter: working, waiting for you, finished and not seen, or used in the last 3 hours, at most 3, each with its model's mark. The arrow that opened them is gone.
- Send is always in the message box, off while there is nothing to send.
- A page stylesheet that styles `.sidebar`, `.sidebar-foot-row` or `.profile` needs a look: the list is `.side-panel`, the rail is `.rail`, and `--rail-bg` and `--panel-bg` paint them.
- Under an answer, the project files it changed are one line ("3 files changed") instead of a card each. It opens that answer's changes beside the chat, file by file, with Restore and Restore all. Spreadsheets, documents, PDFs, images and other files made to open or send stay cards.
- Plugins: one list, installed first, one button a row, the whole row opens its details.

### Fixed

- Work that names a file and is answered in one line with no call made is sent back once, also when a program, a schedule or another agent gave it. A model that said it could not read the file ended the task as done.
- Settings, Computers: no "null" in Add a computer.

## [0.75.0] - 2026-12-28

### Breaking

- `ark_reach::tailnet::computers()` is `ark_reach::tailnet::read()` and answers `Tailnet` (`Missing`, `Off`, `On { computers }`); `turn_on()` is new.

### Changed

- Work on another computer reads like work here: its name no longer shows in the title, on the composer, in the side pane, in Search or in results. It shows where it matters: a question from there, an agent's details, Settings, and when it does not answer (ADR 0178).
- Plan: a task or a schedule opens in the side pane, as an agent's details do. A schedule is one row, its earlier runs are in its details.
- Settings, Computers: Get Tailscale or Turn on Tailscale when it is missing or off. `computer_tailnet` answers `{ state, computers }`.

### Fixed

- A task a schedule made for one run ends with that run when it fails or is stopped. It stayed "Working" for good. One left like that by an older version reads "Did not finish".
- The check of a done task is centred in its ring.

## [0.74.0] - 2026-12-28

### Breaking

- `PersonsAgents::apply_permissions` takes a third argument, `far: Vec<Lowering>`, and `Resolved` and `Applied` have a new field, `far`: an implementation passes and returns an empty `Vec`. `AgentsError` has new variants `NoAnswer`, `ClockOff` and `NotThere` (each with `agent` and `place`): a `match` over it needs them. `ResourceOperationKind` has a new variant, `LowerAgents`: a `match` over it needs it (ADR 0175, slice D).
- Slice D review fixes (ADR 0175): `Lowering` has a new field, `not_changed` (`Vec::new()`; in `Applied::far` it lists the chats the computer left as they were and `chats` the ones that changed). `AgentsError` has a new variant, `NotKnown` (the call to the computer failed, so the agent may have changed): a `match` over it needs it. `Fixed::Folder` has a new field, `new` (`false` for a folder that exists). `Acts` is `Auto` and `Manual` (it was `Alone` and `Ask`; a call that says `alone` or `ask` still reads), and the `to` values `agents.permissions` offers for acting alone are `auto` and `manual`, the words of a chat's mode. `ark_interact::team::folder_or_new` and `Target` are new.
- `BrowserService::browser()` returns `Option<PathBuf>` and fetches nothing (before: `Option<&PathBuf>`, a path read once). `Surface::snapshot` returns `Seen` (a `SurfaceSnapshot` or an `Unready`), and `Surface::open` and `reload` return `Option<Unready>`: a caller that read the frame reads `Seen::Frame`. `BrowserService` has no `bin` field.
- `ApprovalRequest` has a new public field, `items`, and `Choice` a new one, `safe_default`: a struct literal of either needs them (`Vec::new()`, `false`).
- `PersonsAgents` has two new required methods, `resolve_permissions` and `apply_permissions`: an implementation outside ark-ui needs them (return `AgentsError::Unavailable` to offer nothing).
- `AgentsError` has new variants (`NoSuchAgent`, `SameName`, `Itself`, `ChangedSince`, `Refused`, `Unchanged`, `Ended`, `MovedTo`, `Folder`, `OncePerTurn`, `Exists`, `ActsAlone`): a `match` over it needs them. `Want` and `Fixed` have a `Folder` variant.
- `PersonsAgents` has three more required methods, `create_in` (its `NewAgent` carries the creating `task` and request `root`; make the agent with `Orchestrator::spawn_made_by`), `start_in` (it takes the `stand_in` task to end with the work's answer) and `message_in` (ADR 0175, slice C): return `AgentsError::Unavailable` to offer nothing. `AgentTools` has two new public fields, `moves_agents` and `reaches_agents`.
- `ApprovalItem` has a new public field, `title`: the name the person gave the agent (`String::new()` to show its name). `agent` stays the name that seeds the face.
- `PersonAgent` has a new field, `id` (the agent's own name when it is not its title; `None` otherwise). `PersonAgent::name` is now the agent's title, and `agents.list` gives chat modes as `Plan`, `Ask first` and `Auto` (before: `plan`, `manual`, `auto`). A caller that matched the old words reads the new ones.
- `section::Row` has a new field, `wrote`: `None` for a row you build. `sections::Search` has
  `equals` and `part`: add `..Search::default()`.
- `section::Field` and `plugin::Need` have a new field, `also`: other names for its column in a
  list from elsewhere. `Vec::new()` keeps what it did.
- `OrchError::Sections` and `EventKind::Sections`: a `match` over either needs the new case.
- `TurnTools` has a new field, `on_demand`: `false` keeps what it did, `true` leaves the actions
  to the capability index until the model loads one.

### Added

- An agent on the person's own turn puts the person's agents that run on another computer, linked over SSH or an address, in Ask first (ADR 0175, slice D). The same `agents.permissions` card lists the agent with its computer and each chat "→ Ask first"; Allow sets them there and the line says "Set redagro-ceo to Ask first on macbook", with no Undo. Only a chat in Auto goes to Ask first. Raising, Plan, acts alone, folders and agents whose home joined through a hub stay dimmed rows, with "macbook is away", "macbook needs an update" or "Open it once to see its chats" where it applies. A failure says "macbook did not answer, redagro-ceo not changed.", "macbook's clock is off..." or "redagro-ceo not changed on macbook." Both computers need this version.
- Slice D review fixes (ADR 0175): an operation id is 32 lowercase hex characters, anything else is refused as malformed. A lowering whose call fails or whose answer does not read is reported as "macbook did not answer, redagro-ceo may not have changed", never as not changed; only a refusal the computer gave (a seen id, the clock, a chat not in Auto) says not changed. The computer answers each chat by title (`lowered`, `unchanged`, `unreadable`), one chat that cannot be read no longer stops the rest, and the line says which chats changed and which did not. The merged "In its chats" row names up to three chats by title, else "In its chats (n chats)". Undo sits after what this computer changed and before the sentence about another computer. `agents.move` may name a new last folder whose parent exists: the card marks it "New folder", Allow makes it after the same folder rules (parent resolved through links, no hidden or Library part, not home, not ARK's store, inside the work root) are read again, Not now makes nothing, and Undo moves the agent back and leaves the folder.
- Automatic updates (ADR 0054, amendment): with the person's switch "Update automatically" in Settings, General, the native app looks for a version every six hours and, once one is ready, restarts itself only when nothing works and the person is away: no turn, task or lent call, no open question, queued message, program an agent started, Terminal with a program in front (an idle prompt does not count), schedule due in 5 minutes, input in the last 2 minutes or a hold (an open sheet or dialog, a plugin's page, an upload, a dictation), for 2 minutes in a row. It never stops anything; it waits. `ark.updates` gained `auto()` (null where the app cannot restart itself), `setAuto(on)`, `input()` and `hold()`. `ark-orchestrate` gained `admission()` (`Admission`, `Ticket`) and `OrchError::Restarting`: while the app closes to restart, a start is refused. The native `Status::Ready` gained `auto` and `waiting_on`, `{"kind":"program","name":...}` or `{"kind":"open"}` after a day of waiting.
- ARK fetches its own pinned Chrome for Testing when a computer has no Chrome, Edge or Brave (ADR 0177, `ark_browser::get`). It is fetched on first need, checked against a pinned sha256 before it is unpacked, resumed after an interruption and shared by the processes of one computer. The Browser pane shows a bar and keeps a typed address until it is ready; an agent's `browser.*` waits up to 10 minutes. After 10 minutes with no byte, or with no space, the pane says what the person can do. `ARK_BROWSER_GET=off` turns it off. `scripts/browser-pins.mjs` measures the pins. `.fv-opening` and `.fv-center` are now `.opening` and `.opening-center`.
- Numbers and amounts are written and read as in the country the computer is set to: "4.500" in
  Argentina is four thousand five hundred (`ark_os::region`).
- A plugin keeps what the person did when its code forgets the name of a new row or wraps a value
  twice or not at all, and the field that names a row is found under any label (ADR 0174).
  `plugins.offer` answers `check` when a list the code only reads would be new and empty. On a phone
  its lists and menu stay on one line.
- The details pane draws `asks` of an identity: rows for where an agent asks before it acts.
- A section as a chart, beside List and Board: its rows by a date, a choice or a link, how many or
  what they add up to. A press on a mark shows its rows. `Store::group_rows`,
  `ark_core::section_groups`, `Search::part`, and `chart` as a component of a plugin's screen
  (ADR 0173 and 0174). The charts of a workbook use the same drawing and fit a phone.
- `agents.move` and the widened `agents.create`, `agents.start` and `agents.message` (ADR 0175, slice C): on the person's own chat turn, an agent moves another agent's folder (one card, once a turn, with Undo), makes an agent in another project and folder (it starts in Ask first and never acts alone), and starts work or leaves a note for `name in project`. Work started in another project runs in Ask first, also for an agent that acts alone, and its answer comes back to the asking chat once. Agents a request made in other projects count against its creation limit with the ones made here. Work that cannot be followed ends its stand-in as "<agent> did not finish".
- `agents.permissions` (ADR 0175, slice B): on the person's own chat turn, an agent asks to change the mode of another agent's chats on this computer (Plan, Ask first, Auto) or whether it acts alone. One approval card lists every agent, its chats, and before and after. There is no Always choice, a value changed since the card was shown is left as it is and named, and an agent never changes itself. Each call is kept 30 days as an `agent_change` record, and the page's Undo (window call `agent_change_undo`, Redo for 10 seconds) puts the values back by the same rule. An agent on another computer shows on the card as not sendable. `PersonsAgents` gained `resolve_permissions` and `apply_permissions`, and `AgentsError` the kinds this slice produces.
- Approval card for a request that lists what it changes: `ApprovalRequest::items` (`ark_core::ApprovalItem`, at most 50 rows with 20 changes each, `more` counts the rest) and `Choice::safe_default`. The page shows one row per agent with its face, scrolls the list inside the card, focuses Not now, gives Allow no `↩`, and answers Escape only when focus is inside the card. A card the runtime could not take gives the buttons back with "Not sent. Try again."
- `Adapter::prepare` and `Registry::prepare` (ark-tools): an adapter may complete a call with the current values and list what it will change before the person is asked, or refuse it so no card is shown. The call then runs with what was shown. Default: no change.
- `ark_core::plugin` and `ark_store::plugins`: a plugin reads and writes only the sections and
  fields a person links it to, and what it changes can be undone for 30 days (ADR 0174). An install
  makes the sections, fields and options that are missing, all or nothing.
- The window shows a plugin as a row of the sidebar with a page of its own: its code describes the
  screen and ARK draws it. `ark.addPlugin(plugin, project)` shows the sheet that adds one; its menu
  has what it changed, each with Undo, its lists, the version before and Remove. A button of a
  plugin can print a part of it or open one of its lists; a field is heard while it is typed.
- An agent makes a plugin when a person asks for a screen, a form or a button:
  `plugins.guide` and `plugins.offer`, on the person's own turn. The link in the answer opens it
  (`ark:plugins/<id>`): Try works on a copy of the rows, Add keeps it, and one that stops while it
  is tried, or sends a write only its code can mend, goes back to its chat with Ask to fix it,
  unsent. `Store::offer_plugin`,
  `plugin_offers`, `try_plugin`; `folder_plugins` has `offer` and `try`. `OrchError::Plugins` is new.
- `agents.list` (ADR 0175): on the person's own chat turn, an agent lists every agent the person has, in every project and on every computer, with its project, folder, model, chats and their mode, whether it acts alone, its groups and its computer. It is loaded on demand. `ark_orchestrate::persons_agents` has the seam `PersonsAgents`, with `PersonAgent`, `ChatMode` and the typed `AgentsError`; the app fills it with `Orchestrator::set_persons_agents` or `OrchestratorSet::set_persons_agents`, and `ark-ui` does for every project from what the host keeps (no call to another computer; a chat on another computer shows no mode, an agent on one that does not answer is marked `away`). At most 50 agents at once, with `more` for the rest. `SessionRecord::mode` is the mode the next turn runs in. Without a seam no agent is offered the action.
- Sections (ADR 0173): lists a person keeps, with their own typed fields, described as data.
  `ark_core::section`, `ark_store::sections`, the window call `folder_sections`, and for agents
  `sections.list`, `sections.read`, `sections.write` and `sections.offer`. An offer changes nothing
  until the person saves it.
- Sections in the window: each is a row of the sidebar, with the ones that wait for a Save marked.
  A list or a board, a form beside it, search, sort, totals, links, a table brought in from a file,
  a file out, and Undo for each change. Sections on another computer or ARK Cloud work the same
  (`folder_sections` takes `place`; `ResourceOperationKind::Sections`). Both computers need this
  version.
- A section offered by an agent carries the rows the person already gave; one Save keeps both. The
  agent's answer has a link that opens it (`ark:section/<id>`). A number or an amount shows a total
  only when it is told to (`total`, `Change::SetTotal`, Totals in the section's menu).
- The results of `sections.*` reach the model whole, up to 12,000 characters. `Activity.link`: the
  way to what a step left for the person to look at; the turn shows it when the answer does not.
- Documents (ADR 0176): the documents, sheets and PDFs of the person's projects and agents, on
  each of their computers, last changed first, with a search. The window call `folder_documents`,
  `ark_files::Look`, `ResourceOperationKind::Documents`. Both computers need this version.
- A document, a note or a section can be shown in the sidebar or hidden from it, and put in order
  by dragging or with Move up and Move down. "Remove section" reads "Delete section".
- A long press opens a row's menu on a touch screen, in every list that has one.
- Searching rows of a section and documents ignores accents (`ark_os::text::plain`).
  `Section::has` takes what to look for as a function.
- A submenu's Back has its arrow and starts where the rows do, in every menu.
- `ark.view` takes `row` (a row of the sidebar) and `waits` (it needs the person).
- `folder_sections` gives what a screen of rows needs: totals and counts of all rows found, a sort
  by any field, what links to a row, refusals as `{refused: {code, about}}` with the rows as they
  are now after a stale write, `remove` with its undo, and `preview` and `import` of CSV text.
- A `file` field: the path of a file in the project.
- A list imported again changes the rows it already has, by a code or a name, and adds the rest:
  both values are seen before saving, and one Undo takes it back. Columns with common names in
  other languages find their field, and the ones a person matched are remembered.
- `ark_core::section_import` reads a table as rows: how a column writes amounts and dates is
  guessed from its values, told, and the person can change it.
- Import takes Excel workbooks (`.xlsx`, `.xlsm`) as it takes CSV, by the type of each cell: 1.234 in
  a cell is 1.23 dollars, a day is that day, and nothing is asked about how a column is written. A
  title over the names is passed over, in a CSV too. With several sheets the person picks one.
- Bringing in a list with a column whose field was guessed works at the first press. It asked again
  without a word.
- `section_import::read` takes cells (`Cell::Written`, `Number`, `Day`). `ark_files::csv_table` and
  `ark_files::book_tables` read a file as them. `preview` and `import` take `text` or
  `book: { data, sheet }`. `SectionError::NoTable`.
- A whole number shown with zeros before it (`0042`) reads as shown, in the file view too
  (`Fmt::Padded`). `#,##0.00 USD` is an amount, no longer a date.
- An Office file that takes more than 512 MB once unpacked is refused.
- Notes sit in folders. Drag a note onto a folder, or use Move to folder in its menu. A folder exists while a note is in it. `Board::folder` and `BoardChange::folder` hold its name.
- Search in Notes, over titles, folders and what the notes say.
- Notes link each other with `[[Name]]`. Typing `[[` offers the notes, a click opens the note or makes it, the linked note lists where it is mentioned, and links follow a new name.
- Agents, tasks, notes and schedules on another computer or ARK Cloud are made, changed and deleted from any window, as the ones here (ADR 0170). Both computers need this version. `ResourceOperationKind` gains `BoardNew` and `ScheduleSet`.
- A chevron on an agent in the sidebar shows its last three chats, the ones at work first.
- Settings, Agents, For every agent: one text every agent reads after its own role, the same on every computer (ADR 0171). `ark_runtime::instructions`; window calls `instructions`, `instructions_set`.
- A web address in a reply is a link with short words (a GitHub pull request reads `owner/repo#12`), and `[Models](ark:settings/models)` opens that place of the app.
- `files.edit` says which other text files (not Markdown) name the file it changed ("Named in orders.py, test_orders.py"), so an agent checks what uses it. Nothing is said when more than six do.
- `ark.setting` takes `page`: "general" or "agents" makes the section a part of that page.

### Changed

- Stop on a task that stands for work elsewhere ends it as cancelled at once. Before, it stayed open (`Orchestrator::cancel`).
  - Work started in another project: Stop ends that work too (ADR 0175).
  - Work on another computer: Stop ends it here only. The work there keeps running, in Ask first (ADR 0140).
- Work in another project is still watched when its second `project_handoff` write fails. A restart resumes from the record kept before the submit, sends the same request again and gets the same task. The failed write is not tested (the store cannot be made to fail). The resume with an empty task is.
- Work handed on in Ask first or Plan asks even of an agent that acts alone (`allow_mutate`) (ADR 0175, slice C, ADR 0140 amendment). This covers a hand-off from another computer too: one from a chat in Ask first to an agent that acts alone, which ran unattended, now waits for the person's answer. A hand-off from an Auto chat is unchanged. `ark_interact::team::folder` is public.
- A lesson that holds a change of mode or of acting alone ("auto mode", "in auto", "modo auto", "acts alone", "act alone", "actúa solo", "agents.permissions", "agents.move") is dropped, as other grants are (ADR 0166, 0175). The phrases match whole words in a row, so "in automatic mode" is kept. `ark_store::power::grants_power`.
- A run that a limit or a repeated step ends early is no longer shown as an error: it reads "Stopped early", with one line why, and its chat offers Continue, which goes on from what it did (ADR 0172). `TaskRecord::stopped_early`, `stopped_words`, `TaskNode.stopped`, `state_view::task_run`. Breaking: `state_view::task_calendar` takes whether the run stopped early, and `TaskNode` has a new public field.
- A run that works is no longer ended by the clock ("budget exceeded: time: 3600s"). `Budget::timeout_secs` is now the longest a run may do nothing (ADR 0172). The time limit is gone from a schedule's form and from `agents.schedule`.
- Settings has six pages in place of ten: Account, General, Agents, Models, Devices, Advanced. A section with nothing to set is not shown.
- A turn with up to three files shows them as links, not cards. A file the answer links to is not repeated, and a file's name in the answer opens it. Links are underlined.

- The project list no longer groups or labels projects by computer. Two projects of one name show their folder.
- Tasks in Plan sit on one grid: state, title, note, date, agent.
- One scale for text sizes, corners and motion in the page, checked by `scripts/hygiene.sh`.
- What waits on the person is amber everywhere.
- A text box grows with its text instead of showing a resize corner.

### Fixed

- The guide an agent reads to make a screen says what an event gives and that a list says a press
  only with `press: true`; its example searches and chooses a row. Before, screens made on request
  stopped at the first letter typed, or no row could be chosen.
- An agent looks in the person's lists for a list they name, not only in files.
- Three fixes from live runs of ADR 0175. A bare name of an agent in another project (`agents.start`, `agents.message`) answers with the form that reaches it, `"name in project"`, and each match when there are several; it is never resolved without `in`. Whether an agent acts alone is worded Ask first or Auto everywhere (`acts_word`, the card, `agents.list`, `agents.permissions`), and its card has its own line, "Scheduled work and work from other agents", besides one for its chats (the chat's title when one changes, "In its chats" when several change the same way); `acts_alone` keeps its name in JSON. The refusal of `agents.move` and `agents.create` for a folder lists every rule (it must exist; not the home folder, ARK's own data, Library or a path with a hidden part such as `.attic`). A refused `agents.move` also names the folder the agent works in, read at that moment, so after the person's Undo the agent no longer says it works in the folder it was moved to (`AgentsError::FolderStays`).

- A plugin runs in Chromium too, the engine of the window on Windows: a constant there that cannot be
  deleted (`TEMPORARY`) stopped every one. A new list no longer shows a New button that goes away.
- A chat opened while an agent works in it shows what the agent wrote when it ends. It stayed empty
  (`Interaction::catch_up`).
- An open menu in the list of notes no longer closes when news arrives that changes no note.
- Search finds a row of a list by any of its fields, and a note by its text, with or without accents.
- Enter in the name of a new note goes on to its text.
- A menu is placed by its real width and height: on a phone the New agent sheet is all in view.
- Every empty page has its picture at one height. With Settings open, no agent reads as chosen.
- An import takes away the Undo of the change before it, which read as its own.
- An agent's change of the person's other agents (`agents.permissions`, ADR 0175) now shows in an app's agent chat as it does in the chat: the Undo line is drawn, live and after a reload (a view gave a stored turn its key after its steps were drawn, so the call that feeds the line failed unseen). The question shows as one card, in the conversation, not also in the tray over the composer (`chatView` tells the page, which keeps in the tray only what no view on screen shows; a chat hidden or closed while it asks sends its question back to the tray). An agent named in a call is found by its name or its title, and `agents.list` gives its name as `id` when that is not its title; a word two agents go by is refused, never guessed. A view that cannot draw a result says "Could not show this." with Retry. The card and the model say the agent's title ("Redagro Sales", "Alfred"), and `agents.list` gives the chat modes as the app does (Plan, Ask first, Auto). The refusal for an agent changing itself says only what is true. The card's list shows four rows before it scrolls.
- The line an agent's change leaves says "Put back ..." when it is drawn again after Undo (a reload, another window): it asks where the kept change stands now (window call `agent_change_state`), not only what the call did. Its Undo is underlined in the text colour, as the toast's, and so is "Choose model". `agents.list` leaves `acts_alone` out for an agent that asks outside its chats, so the model no longer says none acts alone right after naming chats in Auto. A question in an agent chat keeps the keys on Not now when its turn is drawn again while it waits (the card made again took the focus to the page or left it in the composer). Two page tests wait for what they read: a note list sorted again after a rename, a dictation check after a click.
- A CSV an agent makes holds the result of a formula ("447000"), not its text ("=SUM(B2:B4)"), which most
  programs that import a CSV do not compute. Changing cells of a CSV keeps the formulas it has.
- An agent knows what day it is: each turn says today and tomorrow with their weekdays. It guessed both
  before ("tomorrow, Sunday" on a Monday).
- A chat no longer lets go of its end while an answer is drawn, and a message sent in an app's chat
  view comes into view wherever the person was reading.
- Deleting an agent that runs on ARK Cloud no longer says "not open to a computer that joined".
- A chat stays at its newest message when a step closes or an answer is redrawn. The page took that move for the person scrolling up.
- The field in use in a schedule's form keeps the focus and the caret when the list updates behind it.
- Work an agent hands to an agent on another computer is no longer the person's own turn there: it runs in the stricter of the sending turn's mode and its chat's, is offered no person-only action, and is not learned as the person's words (ADR 0140). `TaskSpec::handed` and `TaskRecord::handed` hold the sending turn's mode; `Handoff::mode` carries it. Turns open across the update are marked at load from the old record and run as Manual.

## [0.73.0] - 2026-12-28

### Breaking

- `ark_runtime::memory::keep_person_said` takes `also: Option<&ProjectId>` and returns the
  sentences it kept as the person wrote them, not a `(usize, usize)`. It no longer forgets:
  `memory::forget_that` does, when the person's turn starts.
- `ark_runtime::memory::recall` takes the lessons the run picked (`&[String]`) before the task.
  `memory::lessons` and `memory::forget_that` take the asking agent's name (`Option<&str>`), and
  `Harness::lessons_from` takes it with the group's project: a lesson of scope `Agent` is read and
  forgotten only by the agent it was learned for.
- `MemorySource::Learned { agent }` and `ProjectMemory.lesson: Option<Lesson>` (serde default,
  skipped when none): a `match` on `MemorySource` needs the new arm; a struct literal needs the
  field. `ark_store::Store::record_memory` refuses `Learned`; use `record_lesson`.

### Added

- Signals from the person's actions (ADR 0166): `ark_runtime::learn::{Signal, record, signals}`
  keep a stop, a refused approval, a model change on an agent's chat with a turn, an undone
  file and a sentence ADR 0136 kept, as `learn_signal` records of the agent's project (30 days,
  200 an agent, 14 days once read). Recorded only at the person's own window and paired phone:
  never for a call of a joined computer or of a hub. Text only for a sentence, never one with a
  secret; a model spec with a key in it is dropped. `ark_runtime::memory::secret_text`.
- Reflect (ADR 0166): `ark_runtime::reflect`. On the orchestrator's tick, an agent with 12
  unread signals, or one and 20 quiet minutes, that runs no task, gets one model call with no
  tools (its own model, or `ARK_LEARN_MODEL`): the newest 40 signals and its lessons, 6,000
  tokens in. The reply is JSON; code checks it (a new lesson cites one sentence or two other
  signals, ids exist, `when` 100 and `do` 200 characters, `grants_power` false) and writes
  what passes as lessons. One reflect per agent every 4 hours, one per tick, the agent served
  longest ago first. A malformed reply writes nothing; a second one marks the signals read.
  A reflect that fails still takes its window (`reflect::claim`); lessons take at most half the
  request (`reflect::LESSON_TOKENS`); signals are marked read before the reply is written.
  `ark_runtime::learn::grants_power`, also checked in `Store::record_lesson`.
- A daily cap of 100,000 reflect tokens for the runtime (`learn_day`, `learn_settings`;
  `ARK_LEARN_TOKENS` overrides): `/memory budget <tokens>` sets it, 0 turns learning off, and
  `/memory` ends with today's tokens and the model that spent them, says when
  `ARK_LEARN_TOKENS` sets the cap (`learn::cap_from_env`), and dollars when the app has a price.
- `ark-bench` workloads `learn-repeat-said`, `-stopped`, `-model`, `-denied`, `-undone` (ADR 0166):
  the person corrects an agent in one chat (by saying so, a stop, a model change, a refused
  approval, an Undo), the agent sits idle so a reflect runs, and a second chat must not need
  the same correction. `Workload::person_acts` returns `Option`: `None` means no idle time and
  no reflect after that turn.
- Lessons (ADR 0166): `Store::{record_lesson, note_lesson}`, `ark_core::{Lesson, LessonScope}`,
  `memory::{lessons, forget_lesson}`. A lesson is project memory (topic `lesson-...`), active on
  write, 24 for each scope, retired after 2 misses, on a newer sentence of the person on its
  subject, or unconfirmed for 90 days. A run picks its lessons once, without a model call, and
  they ride in the first message's memory section after the person's sentences, up to 400
  tokens; the system prompt does not change. `/memory` lists them as Learned and forgets one.
- "Forget that" runs when the person's turn starts (`memory::forget_that`), forgets the newest
  sentence, else the newest lesson, or all that share a word with what they name, and tells the
  agent what it forgot (`Harness::forgot`, `Harness::lessons_from`).

## [0.72.0] - 2026-12-27

### Breaking

- Removed public items nothing calls: `Store::list_running_invocations`,
  `RecordTransaction::invocations_of_work`, `ark_tools::subprocess::{tool_exists, run_ok}`,
  `McpClient::list_tools`, `FakeSource::reconcile_with`, `ProducedArtifact::with_provenance`,
  `ModelsBuilder::session_policy`, `ark_runtime::distill::looks_interesting`,
  `ark_runtime::notebook::write_session_log`, `ark_interact::orchestration::task_report`,
  `Orchestrator::webhook_connection_id`, `Recorder::cache_writes`,
  `ark_account::pairing::SharedRuntimePairingVerifier`.
- Removed Automations and webhooks (ADR 0169). Gone: `ark_orchestrate::automation`, the
  `Orchestrator` methods for automations and webhooks (`save_automation`, `activate_automation`,
  `execute_automation_run`, `automation_run`, `webhook_endpoint` and the rest),
  `ark_orchestrate::{automation_attention_runs, automation_projects_with_work,
  automation_question, stored_automation_run, ScheduleExecutionKind}`, `ark_tools::events`,
  `ark_ui::ClientListener::webhook_origin`, the 21 resource operations `automations`,
  `automation_*` and `webhook_*`, and the `/webhooks/v1/` route.
  `OrchestratorSet::answer_with_engine` is gone: use `answer`. Removed fields: `WorkItem::run`, `WorkEntry::{run, delivery_error}`,
  `WorkView::{run, delivery_error}`, `TaskRecord::execution_step`, `CalendarSnapshot::runs`,
  `ScheduleRunReceipt::kind`. Removed variants: `EventKind::Automation`,
  `WorkRunRef::Automation`, `ApprovalRef::Automation`, `ControlOutcome::AutomationSubmitted`.
  New `EventKind::Retired` and `WorkRunRef::Retired` read what an old store wrote; nothing writes
  them. Stored records are kept and not read. The client protocol schema is unchanged.
- `ark_files::snapshot::Progress::phase` is a `Phase` enum, not a `&'static str`.
- `ark_orchestrate::WorkItem::state` and `done_ms` are private: read them with `state()` and
  `done_ms()`. Columns change only through the crate's `move_to` and `set_state`.
- Removed `ark_interact::orchestration::task_tone`; use `ark_interact::state_view::task(state).tone`.
- `ark_orchestrate::ScheduleRecord::{paused, next_ms, failures, counted, continuations,
  continue_next, partial}` are private: read them with the getters of the same names. They change
  only through `apply(ScheduleEvent)`. Stored JSON is unchanged.
- `ark_runtime::Turn::{cancelled, incomplete, error, pid, pid_start, ran_out}` are private: read
  them with `cancelled()`, `incomplete()` and `error()`, or all at once with `outcome()`
  (`TurnOutcome`). A turn ends only through `apply(OutcomeEvent)`. Build a running one with
  `Turn::begin(index, input)`, not a struct literal. Stored JSON is unchanged.
- `ark_client::Client` errors are typed. A call that gets no answer fails with `ark_client::Failure`
  (`Unreachable`, `TokenRefused`, `Status`, `StreamClosed`, `UnknownMethod`, `FromInside`), found
  with `downcast_ref`, instead of text to match. `Failure` is also exported from
  `ark_interact::remote` and `ark_ui::remote`. `ProtocolError::is_transport()` tells an answer that
  was not the protocol's error from one that was. The words people read are unchanged.

### Added

- `ark_interact::links::State::word()`: the word clients read for a link's state, the same as its
  serde name.

### Changed

- A link's state changes through one transition (`Followed::apply` in `ark_interact::links`) and a
  tunnel's through one (`apply` in `ark_reach::tunnel`). The words, serde names and the computers
  route are unchanged.
- One state view (`ark_interact::state_view`): the word, tone, `needs_you` and `ended` of a task,
  agent, schedule, general work, automation run or work item come from one place
  (`state_view::StateWords`). Board tasks, board agents, `WorkView` and `ScheduleView` carry it as
  `view`; the page reads it instead of its own state lists, and reads `state` for a row from an
  older runtime that has no `view`. Old fields stay.
- `ark_os::time::now_ms`, `ark_os::text::{clip, cut}`: the one home of helpers copied across
  crates. `ark_orchestrate::record::now_ms`, `ark_interact::fmt::clip` and
  `ark_runtime::distill::short` stay as re-exports.

## [0.71.0] - 2026-12-27

### Breaking

- `ark_reach::Tunnel::socket()` is now `Tunnel::local()`, a `LocalEnd`.
- `TaskSpec` and `TaskRecord` gain the public field `outside`. Code that builds either with a
  struct literal adds it.
- `AgentSpec` gains the public field `made_by`, the outside program that made the agent. Struct
  literals add it or use `..Default::default()`.
- `ark_interact` `Control::AddBoard` and `Control::ChangeBoard` carry the board's page
  (`BoardChange`). `Board` gains `body`, `ScheduleView` gains `item`: add them to struct literals.

### Added

- Linking a computer over SSH no longer needs Unix sockets here: on Windows the tunnel is a port
  of 127.0.0.1 (ADR 0052, amendment). `ark_reach::Tunnel::open_port`, `LocalEnd`, `Ssh::unshared`.
- A program in a Terminal can copy to this computer's clipboard (OSC 52), and a file dropped on
  a Terminal is copied into its project with its path typed at the prompt. `upload_add` also
  answers `root`, the project folder.
- Another agent can run a team (ADR 0163, `docs/OPERATOR.md`): an operator socket
  (`ArkUi::operator`), a credential scope that opens only the `team` calls, and an MCP server
  (`ark_ui::mcp`) with six tools. Work it starts asks before it changes anything.
- `Orchestrator::set_group`, `group_members`, `leave_group_named`, `outside_thread`,
  `acts_unasked`, and `When::upcoming`.
- Programs ARK starts carry `ARK_CHILD=1`.
- A server on a linked computer opens here as `localhost`: click its printed address or "Open in
  your browser" on its process. Add a computer lists the Tailscale computers that are on. A
  computer that has not updated keeps working without it (ADR 0164).
- Client protocol 1.12: a paired phone can rename a chat or an agent, stop a running reply, delete
  and restore an agent, pause, resume, run and delete schedules, and send files with a message
  (`POST /client/v1/uploads`, `chat.send` with `uploadId`). See `docs/MOBILE.md`.
- Window: Now, Plan and Notes over the agents in the sidebar. Plan shows tasks, schedules and the
  connected calendar as a list, a board, a day, a week or a month, with one form and dragging. Notes
  are a board's page with its tasks. Now lists what waits, what works, what is due today and what
  finished, and answers questions there (ADR 0165).
- ⌘K is one field: agents, chats, tasks, notes and actions, or a new task from one line with its
  day, time and `@agent`.
- `Board.body`, a board's page in Markdown: `board.write` adds to it or changes exact words, `board.list`
  returns it. A whole page sent with the one it was read from is refused when it changed since.
- A board item's `due` takes a day or a day and time (`ark_orchestrate::Due`). An agent's item with a
  time ahead, set by the person, starts then.
- `folder_board` window call: the board of any project, whichever chat is shown.
- Projects of other computers are listed apart from this computer's, with their folder and computer
  (ADR 0161).
- Up to three agents' chats side by side in one window: a split button in the title bar, or drag
  an agent from the sidebar onto the chat (ADR 0162). Apps with an `agentConversation` view get it;
  the view must allow more than one instance.
- Page API: `ark.setChip(chat, id, chip)` attaches context to a chat's next message as a chip over
  its field, `ark.currentChat()` names the focused chat, `ark:chat` says it changed. `chatView`
  takes `chat()` and passes `options.context` to `submit`.
- `ark-bench doctor --store <dir|meta.db> [--since-hours N] [--json]`: reads a store read-only (a running app keeps its lock) and lists simple failures in real turns, with no model: `stall.note`, `stall.nudged`, `turn.dead`, `claim.uncalled`, `tool.long_wait` (over 2 min), `calls.repeated`, `provider.retry`, `answer.empty`. Evidence is scrubbed of secrets and cut to 120 characters.

### Changed

- In Auto an agent is told that the person's request is its permission, reading their data included, and work it hands to another agent runs in Auto too. Scheduled runs, automations and group work still ask (ADR 0107 amendment).
- The Schedules view is Plan (`openView("plan")`). The Notifications button is gone in apps with
  agents: Now lists the same.
- A computer or folder that does not answer is asked again quietly; what it last said stays.
- A linked computer no longer holds up this one. Agent and chat lists answer from what is
  remembered and read the computer behind it. A chat held there shows its last turns, kept here,
  while the computer is slow or off (ADR 0052). Sends and approvals still need the computer.
- Coming back to the window, a network change or waking from sleep tries every link again at
  once and replaces dead connections.
- Keys typed into a terminal on another computer no longer wait for each other's answers.

### Fixed

- Window: views and the side pane are laid out by their own width (container queries), so a narrow
  pane or column in a wide window folds as a narrow window does. A table in a chat or a file scrolls
  in its box instead of breaking words into letters. A code block's language no longer sits on its
  first line. Touch rows are at least 40 px. Buttons and switches are capsules (BRAND.md section 13).
- Two linked computers with a project of the same name, read at the same time, could leave one
  computer's agents unlisted.
- A short order in a chat ("mergea y manda a prod") whose first reply is a one-line note with no tool call ("Reviso el estado de git y las reglas de deploy antes de mergear.") is sent back, so the turn does the work instead of ending there. A short question, a short answer ("pong", "Gumroad.") and JSON are still kept as the answer (ADR 0160).
- Going to a column of an agent on another computer no longer hides the chats for a moment, and what is typed meanwhile stays in that chat.

## [0.70.2] - 2026-12-23

### Fixed

- Switching to an agent shows its name capsule in the title bar at once, from the sidebar row, instead of after the agent's folder has answered (slow for an agent on another computer).
- `ark:linked` page event: a link to another computer came, went or changed state.
- A Board item's detail puts its status and owner under the title instead of at the bottom of the pane; the owner shows the agent's face and name as the sidebar does (the `board` call carries each agent's `title` and `look`); the menu button and the History row read as controls.

## [0.70.1] - 2026-12-22

### Fixed

- A file opened from a chat of an agent on a linked computer opens from that agent's folder there instead of failing with "no linked chat owns that resource" (ADR 0124 amendment).

## [0.70.0] - 2026-12-21

### Breaking

- `TaskSpec` and `TaskRecord` gain public fields (`expect`; `expect`, `missing`, `used_model`,
  `written`). Code that builds either with a struct literal adds them, or builds from
  `TaskSpec::new` and `..Default::default()`. `ark_interact::orchestration::Control::Submit`
  holds its `task` in a `Box`: write `Box::new(spec)`. `ScheduleChange` gains `budget` and
  `expect`, `ScheduleSet` gains `budget` and `expect`, `ScheduleView` gains `last_run`,
  `max_minutes`, `max_tokens` and `expect`, `RunView` gains the fields of `RunEnd`: build
  them with `..Default::default()` where they have it.

### Added

- A job is a task with declared outputs (ADR 0159). `TaskSpec.expect` lists the files a task
  must leave (relative paths or simple globs: `*`, `?`, `**`); a path outside the project is
  refused when the task is admitted. A run that closes without one of them written since the
  task started (a file that was there before does not count, nor an empty one) is `Failed`
  with `expected output missing: ...` and the new `TaskRecord.missing`. A run that already
  failed on a limit keeps its `budget exceeded:` error. A schedule's run that is missing a
  file and made progress continues as one over its budget does.
- `TaskRecord.used_model` (the model that answered the last reasoning call, so the one of a
  chain that did), `TaskRecord.written` (files its calls wrote, at most 200) and
  `TaskRecord.expect`. `TaskRecord::end()` and the `task` call's `end` give why it ended in one
  word: `completed`, `ran_out`, `looped`, `budget`, `cancelled`, `failed` or `incomplete`;
  `null` while it runs.
- `submit_task` takes `expect` and `budget` outside the chat-turn path. A job with no `budget`
  has the unattended one, as a scheduled run does; one with a budget is cut to its ceilings.
  The chat-turn form (`request_id`) takes neither, and a hub or a joined computer is refused
  a task that sets either.
- A pattern with an empty path segment (`out/`, `out//a.md`) is refused at admission. When the
  search for a file stopped at its limit of entries or folder levels, `expected output missing`
  says so.
- `ark job start|get [--wait]|cancel` (`ark_cli::Verb`, `JobCommand`, `run_job`) start, read
  and stop a task on a served runtime, which goes on when the terminal or the SSH session that
  started it ends. `get --wait` exits 0 completed, 2 incomplete, ran_out or looped, 1 failed
  or budget, 130 cancelled, 3 when the job waits for an approval or a question (the task is
  printed with `waiting`), 124 at `--timeout SECS` (the job keeps running). `--connect` also
  takes `unix:/path`, for `-p --connect` too.
- `-p --json` and `--events` results carry `written` and `used_model`; a local one carries
  `ran_out`. Exit codes of `-p` do not change.

- A schedule takes limits and files (ADR 0154, 0151, 0159). `ScheduleSet` and `ScheduleChange`
  gain `budget {max_minutes, max_tokens}` (`ScheduleBudget`, cut to the unattended ceilings; a
  field left out keeps the schedule's, `0` clears it) and `expect` (checked like a job's; an
  empty list clears it). They are kept on the schedule's task, so every run has them. The
  window's Schedules editor has one row for the time limit; tokens and `expect` are for the
  `folder_schedule` call and `/schedules set {json}` only. Hubs and joined computers are
  refused them.
- `ScheduleView.last_run` and `RunView` carry how the run ended (`end`, `says`, `tokens`,
  `used_model`, `missing`), and the list says in words when it did not complete: "Stopped at
  its limit", "Missing report.md" (`ark_interact::orchestration::end_says`). `ScheduleView`
  also carries `max_minutes`, `max_tokens` and `expect`.
- `/schedules set {json}` makes or changes a schedule with the fields of the window's `set`.
- `Orchestrator::schedule` and `schedule_with` now check the files a task declares in `expect`
  when the schedule is made, as a job's are: a path outside the folder is refused then, not at
  the first run. A task with no `expect` is made as before.

### Changed

- A schedule's continuation that does not start counts as a failure of the run it was to carry
  on, which was not counted while it was to continue. That is the limit of 3 continuations and
  a refused admission. A schedule the person paused or stopped does not count. A run the
  agent's daily token cap stopped is not continued and not counted. Three failures in a row
  pause the schedule.

- Empty states follow one look (`js/empty.js`, internal to the page, not on `window.ark`): one line, one action, and the ARK mascot only where a whole view is empty. The start with no agent and the sign-in screen show the hello pose, a board with no item and Schedules with no agent to schedule show the blocks pose, and a Schedules list with nothing in it keeps text only, and utility panes (Files, Processes, Calendar, Search, Settings lists) keep text only, in `--text-2` so it reads in light and dark. Schedules holds New schedule in its empty state and keeps the header button when a folder does not answer. "Not connected" has Try again. Permissions, Processes and the browser's blank tab lost their explainers; search and plugin or skill lists echo the words typed and offer Clear search. Poses ship in `web/mascot/` and are served as `image/webp`.

### Fixed

- `TaskRecord.usage.measured` was `false` on every task, measured or not: a task began with
  a derived `Usage::default()` and each call only cleared the flag further. It starts `true`
  and turns `false` once a call's usage was estimated.

- The Chats menu and Search list the chats of an agent that lives on another computer (moved
  there, or made there on a computer linked over SSH or by address), and a chat chosen opens on
  that computer. The menu said "Could not load": the page asked that computer with this
  computer's folder id ("there is no project ... here"), or this computer, which has no such
  chats. The window call `agent_chats` now answers for every agent and asks the agent's
  computer through the chat held there; the far computer needs only the `agent_conversations`
  operation of 0.68.0.
- Search lists one row per chat of an agent on another computer (it listed one row for the
  agent) and each row says its computer ("Scout · laptop"). A computer that went away since the
  sidebar read it counts as unavailable: Search says "Some results are not available" and keeps
  the rest. A moved agent whose held chat is gone now says "<computer> no longer holds
  <agent>" instead of listing its old chats from this computer.
- The Chats menu says why it could not load ("laptop did not answer in time") above Try again.
- New chat with an agent on another computer starts a new conversation there. It opened the
  agent's existing chat.
- Undo after Delete brings an agent that lived on another computer back on that computer. A
  moved agent came back on this one, a made-there agent said "no agent". The delete keeps the
  agent's record (`placed_agent_ended`) so that Undo knows where it ran.
- The Schedules view lists the schedules of agents on other computers, read through the chat
  held there (`folder_schedule` takes `place`), and pauses, resumes, runs and deletes them
  there. Their words and time are not changed from here (the far computer has no call to set a
  schedule), and New offers only agents of this computer.
- A tile of an agent on another computer shows Needs you, and its chats at work list under it
  as they do for an agent of this computer. The row's `asking` and `live` come from the far
  computer's `agent_conversations`, read only for an agent its record says has work.
- The Terminal of an agent on another computer opens in the agent's own folder there. The
  `terminal_open` resource operation takes `agent`; a computer older than this version ignores
  it and opens the project's folder.

- The sign-in screen (the code field a browser or phone shows with no session) was blank in a window under 760 px wide, because the side pane covered it, and sat at the top of the window at any width. It is now centered and visible.
- Eleven more palettes in Settings › Appearance, each in the light or dark set that system mode
  picks from: Grok Light and Grok Dark (monochrome, the primary action in the text colour),
  Solarized Light and Dark, Nord, Tokyo Night, Catppuccin Latte and Mocha, Gruvbox Light and
  Dark, One Dark. Code, charts and the terminal follow them like the classic palettes.

- Connecting OpenCode (or any app job) for a chat that runs on another computer no longer
  stays on "Installing..." forever. A job the window asked for there reported its progress
  and its end as that computer's own events, and the link dropped them. The events the app
  declared as job events (`ArkUi::job_event`) now reach the job waiter of the window that
  asked, tagged with that chat's `location`; no other event name or payload of another
  computer crosses, and events nobody asked for there stay there. The far computer needs this
  version for the end to arrive: an older one still drops them (ADR 0052 amendment).
- A setup terminal for a program on another computer (Install, Sign in) no longer shows
  "Finished" and Done when the step did not take: it reads the computer's state again and
  offers Retry with "Could not confirm ..." instead.
- OpenCode installed by its own installer (`~/.opencode/bin`) is found by a runtime started
  by launchd or systemd. It read "not installed", so the person was offered the install again.
  The agent programs (`ark-acp`) are found in the same usual places, not on `PATH` alone.
- Programs a runtime starts get the runtime's `PATH` and the usual places after it
  (`ark_os::find::path_for_children`: Homebrew, `/usr/local/bin`, `~/.local/bin`, nvm, bun,
  volta). An install ran `npm` from a service's short `PATH` and failed with "command not
  found". This covers programs started through `ark_os::process`, setup terminals and agent
  programs.
- An install that needs Node.js or `curl` on a computer that has none says so in plain words
  (`Cli::install_blocker`) instead of printing a shell error in a terminal.
- Undo after Delete brings back the agent deleted last. A scout deleted on another computer, then
  a scout made and deleted here, brought the far one back. Deleting an agent here now drops the
  kept record of an older delete of that name, and a kept record is dropped after Undo used it
  and after a day. Undo asked again after it stopped half way takes the agent already running
  there instead of starting a second, and ends one it started when it cannot place it.
- The Schedules view pauses, resumes, runs or deletes only schedules of agents this computer
  placed or lists on that computer. It forwarded any schedule id of the far folder.
- A listing of agents asks each computer within one 3 s bound for everything (its agents, their
  folders and chats at work) instead of 3 s for each step, reads each computer's agent list once
  per folder, and reuses what it read for 2 s, so the sidebar, Schedules and Search at once ask
  it once. A chat at work on another computer can show up to 2 s later.
- The Chats menu words a computer's raw failure ("laptop: serde: ...") plainly and keeps the
  computer's name.
  (`Cli::install_blocker`) instead of printing a shell error in a terminal. A setup
  terminal keeps the `PATH` its caller passes and adds the usual places after it.

## [0.69.0] - 2026-12-21

### Added

- An agent hands work to one of the person's agents on a computer linked over SSH or by
  address, as it does through a team's runtime (ADR 0140 amendment): on the person's own turn
  its name reaches the agent there, the work runs there once, and the chat here goes on with
  the answer. It said "there are no other agents you can reach". Work handed on that way, or
  through a team's runtime, reaches no further computer.

## [0.68.2] - 2026-12-21

### Fixed

- Search lists an agent on another computer by name and opens its chat there. It asked this computer for that agent's chats, failed, and said "Some results are not available".
- Choosing a model in a chat that runs on another computer works again. The picker reads that
  computer's model accounts and plan usage (`chat_model_accounts`, `chat_model_account_*`,
  `chat_subscription_usage`), and the link refused them with "does not cross to another
  computer": they were never in the calls a held chat may make.
- With a chat of another computer on screen, the sidebar's groups, agents' exchanges and
  contacts, the Schedules view, attention items, this Mac's Computer settings, lending, a
  project Terminal and a detached window's new chat answer from this computer. The window
  refused them ("is not routed for resources on ..."): found live with an agent of the
  MacBook open, where `groups` and `exchange_lines` failed every 2 to 3 seconds.
- Search and an agent's Chats menu, with a chat of another computer on screen, list this
  computer's agents' chats again. They asked the other computer, which knows no folder here
  ("Some results are not available"). New window call `agent_chats {project, agent}`.
- A chat that runs on another computer no longer asks for its agents' exchanges every 2 to 3
  seconds: they are kept on that computer, and the call answered from this one with "there is
  no project here". The quiet line under a turn is not shown for such a chat.
- DeepSeek V4.1 Flash on OpenCode Go writes its tool calls as `<｜DSML｜ calls>` with a space
  after each tag. ARK read only `tool_calls` without the space, so the markup showed as the
  answer and nothing ran (a file it was asked to write, a schedule). Found in the live check
  between two computers.

## [0.68.1] - 2026-12-18

### Fixed

- A window that opens before its computers answer lists their agents once a link comes up,
  without a reload: the page asks for the agents again on each link change (`attention` with
  `linked`). Found on the owner's Desktop 0.34.0: the sidebar stayed empty until a reload.
- A computer that answers within two seconds of the last read of computers' agents is read at
  once; the pause between reads holds only for computers already read.
- The page refreshes the agents at most 250 ms after the first event of a burst, so events
  that keep coming no longer hold the refresh back.

## [0.68.0] - 2026-12-18

### Changed

- A window lists the agents made on a computer it reaches (over SSH or by address), not only
  the agents it moved there: `agents {all}` mirrors them as it mirrors a joined computer's
  (`hub_agents`). Opening one reaches its chats there. `hub_agents` takes `copies: true` to
  list the computer's copies of the asker's projects with `copy_of`; the asker leaves out the
  agents it moved there, so those are listed once. The computer needs this version too. ADR
  0139 amendment.

### Breaking

- `ark_interact::held::copies_of` returns a map from each copy here to the project it copies
  on the origin (`HashMap<String, String>`), not a set. Use `.keys()` or `contains_key` where
  a set was used.

## [0.67.0] - 2026-12-18

### Changed

- Scheduled and automation runs are no longer cut at 16 steps. They are bounded by time (90
  minutes), tokens (4,000,000), model calls (250) and a 200 step ceiling, filled where the task
  and its agent set nothing (`Budget::unattended`, `Budget::resolve`). `UNATTENDED_STEPS` is
  200. ADR 0154, amends ADR 0125.
- A scheduled run that ends on a limit or on `ran_out` after making progress queues a
  continuation with the earlier run's answer and `done_before`, up to 3 per slot. Daily token
  cap per agent for unattended runs (20,000,000). Breaking: new public fields on `TaskSpec`
  (`previous_run`), `TaskRecord`, `ScheduleRecord` and `AgentRecord`.

### Added

- A model chain: `opencode-go:deepseek-v4-pro>claude:sonnet` asks the next model when a call
  fails, and the failed one rests 5 minutes. `ARK_MODEL_FALLBACK` adds models to the end of
  every chain. ADR 0158.
- `web.search` asks DuckDuckGo's HTML results by POST (the way its own form does) before
  Brave and Wikipedia. `ARK_WEB_SEARCH=duckduckgo,brave,wikipedia` picks the order.
- OpenCode Go lists `deepseek-v4-pro`.
- `ArkCli::pick_default_model(true)`: a one-shot or terminal run with no `--model` and none
  saved starts on the first model a connected provider runs, as the window does (ADR 0142).
- `browser.upload {ref?, files, via?}`: files of the project into a page's file input, or the
  file chooser a button opens, with no dialog of the computer. Paths inside the project, kind
  checked by content, size limits, a private copy that is removed after, SHA-256 in the result.
  A file input is listed with role `file` (hidden ones too, when a label shows). ADR 0156.
- Accounts for the browser: `browser.open {account}` opens a profile of that account alone,
  one agent at a time with a lock that waiting never frees, paced by the runtime between
  changes, capped per local day and by hours (`accounts.json`), and stopped at a sign-in,
  checkpoint, captcha or block with a cooldown and `BrowserService::attention()`.
  `browser.wait {account?, seconds?}`. ADR 0155.
- `ark_browser::NEEDS_PERSON`, `BrowserService::{with_env, account_wait, accounts, clear_pause,
  attention}`; `ACTIONS` lists `browser.upload`.
- `agents.schedule` takes a `budget {max_minutes, max_tokens}`, cut to the unattended ceilings.
- `Harness::ending_loops`: the same call or error three times within ten steps ends the run
  (`HarnessEvent::Looping`). On for unattended runs.
- `ActionDescriptor::waits()`: a step whose calls all wait is not idle for the stall guard.
- An agent can use the Computer in scheduled and automation runs without asking, under a
  grant the person gives it: apps, actions, sends per run and per day, an optional window and
  an expiry of at most 90 days. Only the person's window makes, reads or revokes it
  (`computer_unattended_get`, `computer_unattended_set`, `computer_unattended_revoke`); no tool
  can. Without a grant, or outside it, the Computer asks as before. ADR 0157, amends 0128.
- The Details pane of an agent has a "Use apps on its own" row: off by default, the apps, sends
  a day and 7, 30 or 90 days to turn it on, "Until <date>" and a Revoke once it is on.
- Before such a run, Accessibility is checked and never prompted; Screen Recording missing
  refuses `see` and `point` for the run. After each `computer.look`, a QR, sign-in,
  verification code or captcha (English and Spanish, `signals.json`) stops the run with the
  reason, and a destructive button's action is refused. A send over the daily cap is refused.
- `ark-runtime`: `StandingGrant` and `Standing`, and `Harness::standing`, a hook consulted only
  for actions marked `once_a_turn`. `ark-core`: `Invocation.granted_by` (optional) names the
  grant that allowed a call. `ark-computer`: `Screen::screen_recording`,
  `ComputerService::permissions`. `ark-orchestrate`: `UnattendedComputerGrant`,
  `GrantWindow`, `Orchestrator::computer_unattended`, `set_computer_unattended`,
  `revoke_computer_unattended`.
- The browser and the Computer refuse to type into a password field. ADR 0155, 0157.

### Fixed

- OpenCode 1.x works as a model: ARK reads `opencode --version` once and, before 2.0, runs
  without `--standalone` and with the 1.x configuration (agent `ark`, every tool off). Before,
  every call failed with "no reply". The sign-in check reads 1.x's text listing.

## [0.66.0] - 2026-12-17

### Added

- A document an agent names in the chat (a link, or the turn's file card) of kind Markdown,
  document or PDF opens in a reader over the thread: a title pill, a close button, the
  document in the chat's column, the composer still below. Esc, the close button or a sent
  message bring the thread back. Other files open in the side pane as before. Links to such
  documents carry the document mark. ADR 0153.
- `ark.mountFile(el, path, params)`: the file view a tab would draw, mounted in an element, at
  the same location as `openFile`. The composer's form sends `ark:sent` when a message goes.

### Fixed

- `agents.open_chat`: when the person's words named more than one ready model and the agent
  asked which one, the person's answer now opens the chat. The answer and the message it
  answers count together (ADR 0152 amendment). Before, "the OpenCode Go one" was refused
  because the model's other words were only in the earlier message.
- OpenCode: a reply whose text is calls in DeepSeek's own markup (`<tool_calls><invoke
  name="..."><parameter name="...">`, also with `｜DSML｜` tags, or a bare `<invoke>`) is read
  as those calls. In those calls only, a mangled name is the tool's, and a string value the
  tool's schema types as a number, integer, boolean, object or array is read as that JSON.
  Before, DeepSeek V4 Pro on OpenCode Go wrote its calls so, the reply was refused as a tool
  call written as text, and one bare `<invoke>` reached the person as the answer. A reply that starts like that markup and does not read is now malformed, so
  the model is asked again (ADR 0050 amendment).

## [0.65.0] - 2026-12-17

### Breaking

- `TaskSpec` has a new public field, `opened`. A struct literal needs it or `..Default::default()`.

### Added

- An agent opens another chat of itself on another model when the person asks: `agents.open_chat
  {model, title, brief}`, on the person's own chat turn of a named agent and on a continuation
  of one. The model is matched as the person wrote it (`ark_model::match_ready`: case, spaces,
  punctuation and word order do not matter, the provider word is optional, two matches are never
  guessed between) and must be words the person wrote. The chat is listed under the agent,
  titled "<title> · <model name>", runs on that model, follows the asking chat's mode, and its
  result comes back to the asking chat as a colleague's does (ADR 0126). At most 3 hand-offs at
  work per agent (`work.later` counts too) and 3 opened chats per person message. ADR 0152.
- `ModelResolver::ready_models`, `ModelsBuilder::ready`, `TaskNode.opened` (a page draws the
  opened chat's first turn as the agent's message), `TaskSpec.opened` and `TaskRecord.opened`.
  `ark-bench` workload `handoff`.

### Changed

- A conversation of an agent, other than its default one, with a model of its own runs on it
  (`SessionRecord.model`, ADR 0144 amendment). Such chats ran on the agent's model before; the
  default conversation and chats with no model of their own are unchanged. Simulated bench: the new tool adds to the schema of agent chat turns
  (`teamwork` cost per success +1.7%, `agent-memory` and `agent-memory-aside` +0.3%); baseline
  regenerated.

## [0.64.1] - 2026-12-15

### Fixed

- The sidebar's projects are the folders agents work in: agents of one top project, each in
  its own folder, now list one project per folder. The project line always shows, so New
  project is always reachable. + in such a project passes `location.folder` to the app's
  `newAgent`. Schedules of a picked project list only its agents'. ADR 0112 amendment.

## [0.64.0] - 2026-12-15

### Added

- The sidebar shows an agent's chats at work: with two or more, each is a row under the agent
  (a tile's after the tiles, with its face), waiting first, and opens that chat. A row's grey
  line says "Needs you", "Working" or "n working" while there is a state. `agents {all}` rows
  carry `live` (ADR 0112 amendment). `ark_orchestrate::agent_threads_with`.
- A finished turn that took steps shows "Worked for 1m 12s", which opens its steps (ADR 0131
  amendment). `chatView` turns take `elapsed_ms`.

### Fixed

- The Terminal of an agent of this computer opens here, in the agent's own folder when it has
  one, also when its project mirrors another computer's (ADR 0147) and also over a window
  chat that runs elsewhere. It said "ARK Cloud is not set up here". `project_terminal_open`
  takes `agent`: with an empty `place` and a live agent of that top project on this runtime,
  the shell opens on its context. The page sends the agent and its place (from the sidebar
  row) while an agent's chat is on screen.

## [0.63.9] - 2026-12-15

### Added

- Schedules: a button in the sidebar foot (apps with agents) opens one list of every schedule
  of the folders this computer shows, running first, then the soonest, paused last. A row opens
  in place to change its words and time, pause or resume, run now, open its chat or delete it
  (with Undo for 6 s). New makes one for an agent: every day at a time on chosen days, every
  15 minutes to 12 hours, or once on a date. Its runs post into the agent's chat. With a
  project picked in the sidebar it lists that project's schedules.
- Window call `folder_schedule {project, op, input}` on a top folder of this computer, whichever
  chat is shown: `list`, `set` (`ark_interact::orchestration::set_schedule`), `pause`,
  `resume`, `run`, `delete`. `set` makes or changes a schedule: a repeat is at least every 15
  minutes, no cron line, at most 50 schedules in a folder, and the chat must be the agent's.
  A change of words alone keeps the kept time and its zone. `ScheduleView.when` carries the
  kept time. The hub and joined computers are refused. ADR 0151.
- `Orchestrator::schedule_within(agent, task, when, opts, cap)`: refuses a new schedule when
  the project keeps `cap`, counted under the insert's lock.
- `Orchestrator::default_thread(agent)`: the agent's default conversation, made now when it
  has none, so a schedule made for a new agent reports into the chat its runs open.
- Projects in the sidebar: with agents in two or more folders, one line above the list picks
  All or one project (kept per computer). The list shows that project's agents, + makes the
  new agent there, and New project turns a folder into a project and opens New agent in it.

### Changed

- An agent's chats, and ARK's, list those waiting for the person first, then those working,
  each newest first. A tile opens the first, so a working agent opens the chat that works.

## [0.63.8] - 2026-12-15

### Fixed

- From a chat on another computer, clicking an agent of this computer opens it in its folder.
  Before, its chats were asked of the other computer, and the page said "Could not open".
- An agent on a computer that does not answer opens at once and says it can't be reached.
  Before, the window showed a plain chat for about 5 seconds first.
- The latest click wins: a slow open of a chat on another computer no longer takes the window
  back after the person went to another chat (page and host, `held_open`).

## [0.63.7] - 2026-12-14

### Fixed

- A new chat with an agent is listed while its first turn runs (`agent_conversations`, the
  Chats menu, `/history`, Search, the phone). Before, it was missing until that turn was
  written, so a person who went to another chat could not get back to it. A phone send to it
  now goes into that running turn, as for any running chat.
- Search lists every shown agent's chats with the agent's face and name, a running one too,
  and opens the chat. It no longer lists chats of hidden folders (where deleted agents' folders
  go), nor ARK's chats in a window without ARK. Agents' chats are searched where an app draws
  them (`agentConversation` view), four agents at a time.

## [0.63.5] - 2026-12-10

### Fixed

- A failed turn never shows the runtime's raw text (`provider: anthropic returned 401: {...}`).
  A sign-in, limit, outage or unreadable-reply failure reads as one plain line, with Choose
  model where picking another helps; any other raw failure reads "Something went wrong with
  this AI. Try again." The terminal keeps its own text.
- A runtime behind a proxy no longer offers "Notifications on this device" (the proxy refuses
  service workers). The pairing code stays.
- The card that asks a question docks on the composer at any height of the composer, and the
  last lines of the chat stay clear of it.
- "Close the window to leave. Your work is saved." replaces "The session is saved."

## [0.63.4] - 2026-12-08

### Fixed

- With the sidebar closed or on a phone, the button that shows it carries a dot while a failure
  or a result waits, so the Notifications button is not the only sign.
- The Notifications list stays inside a narrow window.

## [0.63.3] - 2026-12-08

### Fixed

- A Send that cannot send now (the chat holds the message, for example while its computer does
  not answer) reads as off instead of looking ready.

## [0.63.2] - 2026-12-08

### Changed

- Work that waits for the person (a failure, a result posted into a chat nobody was in) no
  longer floats over the chat. It sits behind a Notifications button left of Search, which shows
  only while something waits and says how many (ADR 0043 amendment). Questions stay as cards
  over the composer.

## [0.63.1] - 2026-12-08

### Fixed

- Clearing the open chats and splits saved before 0.63.0 logs an error when storage refuses,
  instead of hiding it.

## [0.63.0] - 2026-12-08

### Changed

- A window shows one chat (ADR 0150). The strip of open chats, the split button, split panes and
  dragging a chat out to a new window are gone; chats are switched from the sidebar, the Chats
  button and Search, the same for ARK and every agent. The title bar's capsule always shows the
  face and the name. A saved split or list of open chats opens as one chat.

### Removed

- The native `ark_detach_chat` command and the page's `transport.detachChat`: nothing opens a
  chat in a window of its own now.

### Fixed

- A double-click on the title bar no longer turns the capsule into a text field (Escape left the
  plain text "ARK" with no capsule and no Chats button). A chat is renamed from the details pane's
  Name row.

## [0.62.1] - 2026-12-04

### Fixed

- A debug build no longer overflows a 2 MiB worker stack when a chat call opens an agent: `Host::call`
  hands its own methods to `own_call` and `Host::resource_call` to three functions by operation, so
  the large frames of a chat or resource call are no longer on the stack together. The most a test
  needed fell from 2.1 MB to 1.1 MB.

## [0.62.0] - 2026-12-04

### Added

- A phone paired with a runtime opens a result file of an agent on a computer that joined it:
  `Links::client_read_bytes`, `ark_client::Client::client_read_bytes` and `Download`, and
  `links::CLIENT_RESULT_BYTES` (the 50 MiB cap moved from the server).

- `Host::busy()` and the event `{"kind":"busy","on":bool}`, sent when it changes: true while a chat
  turn or an agent's task runs on this computer, so an app can keep the computer awake.

- A runtime with no model of its own uses the Claude Code or Codex sign-in of a computer that
  joined it (ADR 0149): `lent:<provider>:<model>`, `ark_model::lent::{Lender, register}`,
  `ProviderError::Away`, `BackendKind::Lent`, `turn_finished.model_away`, `Links::lend`,
  `ark_client::Client::post_events`, the hub-token route `/lend/v1/complete` and the calls
  `lend_offers` and `lend_sign_ins` (`{on, today, last_ms}`). A lent model is the last default
  (ADR 0142).

- OpenCode (`opencode`) is a sign-in model provider next to Claude Code and Codex:
  `ark_model::Cli::Opencode`, the spec `opencode:<provider>/<model>`, and a joined computer
  lends it (`lent:opencode:<provider>/<model>`, ADR 0149 amended). It runs with every action
  denied and no MCP, project or Claude Code configuration, in the folder ARK gives, and answers
  with one JSON object it is told to write. The catalog lists it as "OpenCode" (not installed,
  signed out, ready) and its models only when `opencode auth list` shows a connection. Not the
  `opencode-go` API key provider, which stays. No pictures, accounts or vendor sessions.

### Changed

- The same account opens an agent's Files, Terminal and Browser from any device while its
  computer is joined (ADR 0138 and 0147, amended): the hub page and another computer's window
  work on the agent's chat as the person does here, on chats a computer anchors for the hub.
  Screen capture and process stop stay refused. `hello` lists `opens`; `links::Shown` has `opens`.
  A mirror project's Terminal (and a phone's `terminals/open`) opens on its computer through the
  anchor, never a copy. Leave closes the Terminals and browsers the hub opened. A member hears
  only the Terminals it opened. `taskImages` and `agentChatFiles` are no longer off for another
  computer that lists `opens`. A hub opening the Terminal of an anchored project gets the project
  Terminal the person has; Leave drops what the hub subscribed to, so a runtime that joins later
  hears only what it opens.
- A computer counts a lent call when it starts, so a cancelled or failed call counts toward the
  300 a day, and two calls at once never pass the limit. It lends only a model it offers (with an
  effort it lists) and refuses another with `not_lent`. A lending switch that cannot be read
  reads as off.
- `places` no longer lists the team place or a computer that joined this runtime: neither takes a
  new chat.
- A question from a computer that joined this runtime, or from the runtime this one joined, offers
  only Allow once and Deny in the attention list, the page and the phone.
- Breaking: `ProviderError::Away`, `AgentError::ModelAway` and `BackendKind::Lent` are new
  variants; an exhaustive `match` on them needs an arm.

## [0.61.0] - 2026-12-02

### Added

- A work root for runtimes reached from a browser (ADR 0148): `ArkUi::work_root(dir)` and
  `Engine::set_work_root(dir)`. Each top-level project gets `<dir>/<its name>` at start and when it
  is made; `workspace` and `agent_folder` refuse a folder outside it (symlinks and `..` resolved)
  with "Choose a folder inside <dir>."; the project Terminal opens in the default folder instead of
  asking for one. New: `Engine::{work_root, ensure_workspace, reserve_folder}`,
  `Interaction::reload_project`. A project whose stored folder is outside the root silently moves
  to its default folder at its next use; its agents then see an empty folder and the old files stay
  where they were. A folder with files in it is never given to a new project, and the root itself is
  not a project folder.
- `ark_os::process::{scrub_runtime_credentials, without_runtime_credentials,
  runtime_credential_vars, hold_credential, endpoint_key_var}`.

### Changed

- Every program ARK starts through `ark_os::process::{command, std_command}` (model CLIs, MCP
  servers, ssh, the browser, tools), a Terminal, a program started in one and a command run through
  ark-proc no longer inherit `ARK_SECRETS_KEY`, `ARK_ACCOUNT_*` or a model
  endpoint's key variable (`<NAME>_API_KEY` for `ARK_ENDPOINTS` and registered endpoints). Other
  variables are unchanged.

## [0.60.1] - 2026-12-02

### Fixed

- The computer menu (`.places-pop`): each computer's name starts right after its icon. It sat in the
  middle or at the right edge, depending on whether the row had a check or "Not answering".

## [0.60.0] - 2026-12-02

### Added

- Agents share the project's board: an agent's turns are offered `board.list`, `board.add` and
  `board.update` as far as its `tools` allow. It changes only items it owns or nobody owns (taking
  them), gives items only to itself or the person, and its changes carry its name. ADR 0023
  amendment.

### Changed

- The side pane menu (layers button) lists Tasks, which opens the project's board, in apps that
  run agents. Processes is no longer in it: it opens when an agent starts a process, and from the
  palette.

## [0.59.0] - 2026-11-30

A computer gives the runtime it joins a hub token, which opens only what a hub does (ADR 0138 amendment). A joined computer shows the team in its own window over its dial (ADR 0147).

### Added

- Dial version 2: a runtime answers `ark-dial: 2` in its 101 and lets the computer open streams (odd ids; the runtime's are even), at most 32 at once. A computer asks with `ark-dial: 1` as before and opens streams only after it sees `2`; either side at version 1 behaves as before. `dial::PROTOCOL` is "2", `dial::MEMBER_STREAMS` is 32.
- Member scope (`member_scope.rs`): a stream a computer opens is served as that dial's computer and answers `/rpc` (`hello`, `attention`, `hub_agents`, `chat_resource`, `approve` once or no) and `/events` (`attention`, `sessions`, `orch`, `resync`; at most 4 streams per computer) only. Everything else is refused.
- The computer links the runtime it joined as a place (a Unix socket of its own, named "ARK Cloud" for an `aiark.dev` address) and mirrors the team with the same `hub_agents`, `adopt` and `mirror_op` a runtime uses for its computers. The runtime lists for a member its own agents and the other computers' mirrors, never the member's own. `hub_agents` skips projects that are mirrors on every runtime.
- A send through the runtime keeps its request id and runs once on the other computer; a computer may answer a question of the team once or no, never one raised by work it started.
- `computers` answers `account_hub` while a listener with an account pairing serves the host; the page then hides its own Computers list.
- `dial::joined(store)` reads `hub.json` without the credential; `dial::team_name` and `Host::dial_secrets` are crate-private.

- `Tokens::create_hub(name)` and `Tokens::check_hub(token)`: a hub token (`arkh_` and 64 hex), kept hashed apart from every other token. `access::is_hub_token(token)` checks the shape; `CredentialScope::Hub` names the scope (`check_scope(token, Hub)` reads it).
- `ark_ui::computers::invite(store, name) -> anyhow::Result<String>`: a ten-minute join code (`XXXX-XXXX`) for a computer named `name`, made by an app's command on the runtime's store. The computer gets that name whatever it sends. `Tokens::computer_code_named` and `Tokens::redeem_computer_named` are the same at the token level.
- `ark_ui::computers::remove_joined(store, id) -> anyhow::Result<bool>`: ends the credential of the computer `id` (`c` and 12 hex) from an app's command. The serving runtime forgets that computer within about 3 s, as when the person removes it there. Whether it was a live member; a second call returns `false`.

### Changed

- The dial credential lives in the app's `Secrets` (the Keychain on Desktop, `FileSecrets` on a server), not in `hub.json`. A `hub.json` that holds one moves it on the first read.
- Redial backs off to 15 s at most (it was 60 s); links back off to 15 s too. The membership is read every 2 s, and a window starts dialing when a membership appears, without a restart.
- Names, titles and previews a computer or the team sends are one line and capped when kept, and capped again (60 and 120 letters) in the sidebar.
- `dial::join` makes a hub token, not an owner token. With it, the runtime that joined reaches only: `hello` (without setting the time zone), `attention`, `approve`, `attention_open`, `attention_clear`, `hub_leave`, `hub_agents`, `hub_reached_done`, the chat calls of a held chat without new chats, sign-ins, keys, installs, project Terminals and copies, and in `chat_resource` only the project operations it needs (a person's chat turn with a request id, conversations, task reads, cancel, agents, graph, board, an agent's folder read); also `/events` without Terminal bytes and app events, and the two `client/v1` reads of ADR 0139. A message from it cannot carry an execution mode: its turns run under this computer's own rules. It answers only questions this computer raised, and only `allow_once` or `deny`. A hub can no longer place agents, copy projects or start a chat outside an agent on a joined computer.
- `/hub/v1/join` refuses a token that is not a hub token: 400 `{"error":"Update ARK on this computer"}`, before the code is used.
- `Tokens::list` and `Tokens::revoke` include hub tokens.

### Breaking

- `dial::join(store, secrets, url, code, name)`, `dial::leave(store, secrets)` and `dial::membership(store, secrets)` take the app's `Secrets`; `Membership::credential` is not written to `hub.json`. An app passes the store its other secrets use (Desktop: the Keychain).
- `CredentialScope` has a `Hub` variant: an exhaustive `match` adds an arm.
- A runtime of this version refuses to be joined by a computer on ARK v0.58.1 or older (it offers an owner token). Update the computer, then join again. Computers that joined before keep working with the owner token they gave until they join again. Running an older ARK on a computer that joined drops its hub token; after the upgrade it joins again.

## [0.58.1] - 2026-11-29

Fixes from the live product audit of Desktop 0.24.0 (`board/evidence/product-audit-20261129/LIVE.md`, L1 to L8).

### Added

- `ark.chatView` turns take `from: { name, avatar(size) }`: a message another agent wrote is drawn on the agents' side with its name and face, not as the person's bubble (L6).

### Changed

- An approval offers Allow and Not now, with "Always allow this" (or "Always allow this command") as a small choice under them. "Allow for this session" is no longer offered; `approval_choices` returns these three; a computer step or a call that asks each time gets only Allow and Not now (L7). The terminal menu follows: `1`/`y` allow, `2`/`n` not now, `3`/`a` always.
- The tray of questions keeps room at the end of every thread, so it never covers the agent's last lines (L7).
- Settings › Permissions with nothing allowed says what a chat does: "In a chat, agents do what you ask without stopping to check. Tell a chat "ask me before changes" and it will." The old line promised agents ask before any change, which Auto (ADR 0104) does not do (L1). `/grants` and `/processes` drop the same promise.
- An agent another agent creates gets a display title from its name (`lucia` is "Lucia") (L6).
- The empty chat's greeting is one line for every chat, and never uses an email address as a name; the sidebar shows no email as a name either (L5).
- A failed step's row drops the "tool error: " prefix (L8).

### Fixed

- A task's stored turn holds the request (objective and context), never the rendered brief: chat titles, search and the waiting tray no longer show "Task t-… == OBJECTIVE ==" (L2). The model still gets the brief.
- A reply that is only a tool call written as text (`<tools>{"name": …}`, `<tool_call>`, or a bare JSON call) is an unusable reply (ADR 0050): it is withdrawn, the model is told, and after the repairs the turn fails with "The model's reply could not be used." It is never the answer and never reaches the self-check (L3).
- Text before tool calls ends its paragraph, so the next call's text no longer runs into it ("teammate.Creating") (L8).
- A numbered list with blank lines between items stays one list, and keeps its first number (L4).

## [0.58.0] - 2026-11-29

Phone notifications go to the relay's generic path, and the embedding app sets the relay in code.

### Added

- `Host::set_native_push_relay(origin: &str, route_id: &str) -> anyhow::Result<()>` and `Host::clear_native_push_relay()`: the embedding app turns phone notifications on and off in code (ADR 0059 amendment). Push is on only for the client listener whose route id is `route_id`. The setter refuses an origin that is not `https`, not port 443, has a path, query, user info, an IP address or a `.local` host, and a route id outside 1 to 200 characters of `[A-Za-z0-9_-]`.

### Changed

- A native push registration lasts as long as the phone and relay agreed, up to the relay's 90 days. The 31-day pilot limit is gone.
- A registration is bound to the relay origin it was made under. Changing the origin drops the registrations of the old one with their capabilities. Clearing or changing the relay stops the sends still waiting in a pass.

### Breaking

- ARK no longer reads `ARK_NATIVE_PUSH_RELAY_ORIGIN`, `ARK_NATIVE_PUSH_ROUTE_ID` or `ARK_NATIVE_PUSH_UNTIL`. An app that set them calls `Host::set_native_push_relay(origin, route_id)` with the relay origin and the account route id instead, at every start (the config is not saved), and `Host::clear_native_push_relay()` on sign-out. `ARK_NATIVE_PUSH_UNTIL` has no replacement.
- Phone notifications post to the relay's generic path, `/v1/self-hosted-push/deliveries/{push registration id}`. The old `/v1/mobile-push/deliveries/{id}` path is removed, with no fallback.
- A registration id must be a 36-character hyphenated UUID. Registrations stored by v0.57 or earlier are dropped on the first pass; the phone registers again.

## [0.57.2] - 2026-11-29

The window follows Grok's apps as BRAND.md section 13 (ark-site ADR 0011) describes.

### Added

- `ark.action({ danger: true })`: a menu puts a destructive action last, under a line, in the error colour.
- `ark.searchSource({ face(entry, size) })`: a search row shows who it is with. ARK's own chats show ARK's face.

### Changed

- The title bar is one capsule with the face and the name of who the chat is with; it opens the details. A round chats button beside it opens the recent chats (it was the title with a chevron). The details are one grouped card; a lone details tab is not drawn.
- The options button shows only when the view has entries. The button that opens Terminal, Browser and Files in the side pane is a layers glyph, not a +.
- A file card shows the name without its extension and the kind under it (the extension, as `JSON`, for a kind ARK does not know), on a quiet fill, without a chevron. An image shows as itself, 260 px wide at most, without a caption.
- Send appears when there is something to send, in `--send-tint` when the app sets it.
- Plugins: a grid glyph, capsule Connect and Open buttons, a capsule search field, and the signed-out line in secondary text, not red.
- Search rows show a face, and their date is never cut. The agent list fades under the sidebar's foot. Settings' Advanced row has a chevron instead of +.

## [0.57.1] - 2026-11-28

### Fixed

- A page served through a proxy loads again on the first try (ADR 0146). A listener took one of 16 places per connection as it accepted it and answered `503 connection limit reached` at once when none was free, and the page's event stream kept one for as long as the page was open. A page loads about 55 modules at once, one connection each through a proxy, so about 1 fresh browser link in 2 lost a module and never showed the sidebar. Now a request waits up to 5 s for one of 16 working places (32 on the client listener), then gets 503 with `Retry-After: 1`. Event streams have 32 places of their own. A listener holds at most 128 other connections and turns the next away at once, with `Retry-After` (at most 64 such answers at a time; past that it closes the connection). A request's head must arrive within 10 s. A 503 is read to the end before the connection closes, so a client sees the answer and not a reset.

## [0.57.0] - 2026-11-28

Agents work together on the board, tell the person once, and keep what the person said. Computers dial out to the person's runtime and their agents work from there. The runtime owns the model it starts on, a message sent while a turn runs is never dropped, and pets' eyes move.

### Added

- Client protocol: `AgentRow.online` (optional), whether the computer an agent runs on answers now (ADR 0139). The phone no longer adds it by hand.
- A computer joins the person's always-on runtime by dialing out to it (ADR 0138): Settings › Computers, "Add with a command", gives one line with a one-time code (`ArkUi::join_command`); `dial::join` trades it at `/hub/v1/join`, and the serving process keeps one WebSocket to `/hub/v1/dial` whose streams carry the runtime's link to the computer. Computer credentials are hashed in their own array and open only the dial and reach routes. Remove signs the runtime out there.
- A runtime shows the agents of the computers that joined it (ADR 0139), in the page's sidebar and in `GET /client/v1/agents` with `place` and `online`; the phone reads their chats and sends to them through the runtime. An agent whose computer does not answer is dimmed.
- On the person's own turn an agent hands work to an agent on another computer (ADR 0140): `ark_orchestrate::others::OtherAgents`, a stand-in task with its card, `Orchestrator::finish_elsewhere`; the chat continues with the answer and the person is told once. A phone paired with the runtime hears of what waits on the computers that joined it.
- An agent's face has two eyes that blink, glance around and follow a mouse that is within about 200 px. `agentFace` adds two empty `span.face-eye` children (hidden until an app's CSS shows them) and `ark.faceEyes(el)` does the same for an app's own avatar. Still under reduced motion; blink only under 24 px and on touch; alive only in view and while the tab is visible (ADR 0145).

### Changed

- The catalog marks each model a person can chat with (`ModelOption.chat`) and lists every backend's models as `model_options`, Ollama's and named endpoints' too (named without `:latest`). The page's picker and the phone's model list offer only chat models (ADR 0144).
- One header row of 52 px across the sidebar, the title bar and the side pane, sized with the sidebar's tiles. The agent's face is 28 px and its name 15 px semibold; Search, New agent and the title bar's buttons are 36 px and sit on one line. `--header-h`, `--header-control`, `--header-icon` and `--header-face` hold the sizes.
- A working agent shows a small spinner on its face instead of a pulsing dot, and a row no longer says "Needs you" beside the face: the badge says it. The spinner holds still for `prefers-reduced-motion`.
- Fewer words and lines: the lead lines under Permissions, Skills and Tool servers, the rule above More appearance options, and the "queues it" hint in the composer's placeholder (a message sent while an agent works is queued as before) are gone.
- On a phone the page draws edge to edge (`viewport-fit=cover`) and pads the header and the dock for the notch and the home bar. The browser bar takes the page's colour. Fields are 16 px on touch screens, so focus never zooms the page. The message field gets its own row below 520 px. ARK alone stays plain; an app's stylesheet draws the header band for browser and window alike (ADR 0133).
- Work an agent hands on without naming a board item (`agents.start`, `agents.delegate`, `work.later`) gets a card on the board of the request it serves, owned by the agent doing it (`WorkItem.handed`); it moves to done with the task, and a stopped hand-off's card goes to done too (ADR 0134). Titles are scrubbed. A card made from the brief alone is not repeated in the worker's brief.
- A person's request that went to colleagues ends with one finished item in the attention list (and so one notice on their devices): its last answer in the chat (ADR 0135). A turn a continuation carries on is never the end. The attention list also reads open tasks an agent started and open continuations.
- An agent keeps the lasting sentences of the person's own messages ("my manager is...", "I prefer...", "from now on...") as active project memory in its own project, and every task of that agent loads the newest 8 within the memory cap (ADR 0136, amends 0079). A newer sentence on the same subject replaces the older; "forget that" or "forget X" in chat forgets; a turn whose `role.set` kept it keeps no second copy; secrets (PIN, card or account numbers, recovery phrases, long digit runs) and pasted text are never kept. They do not offer `memory.suggest`; `/memory` lists them by their words.
- On the person's own turn, `agents.message` to an agent with nothing open says it waits unread and to call `agents.start` (ADR 0137). `role.set` reads `text` as its instructions.
- `ark-bench`: `teamwork` and `agent-memory` workloads run the person's messages through a named agent's chat (`Workload::agent_chat`); `Verdict::scored` and `RunRecord.scores` keep part scores.

### Fixed

- The generated Swift protocol (`crates/ark-protocol/generated/ARKProtocol.swift`) compiles: a field named after a Swift keyword (`AgentConversation.default`) is written in backticks.
- The page opens an agent whose chat is on another computer (placed, ADR 0114, or on a computer that joined, ADR 0139) on that computer's chat. It opened on this runtime's own project and said there was no such agent: the view drew before the window had moved to the chat.
- A phone following an agent on a computer that joined this runtime hears when that agent's chat changes, as for an agent here: the runtime passes on the computer's chat changes as numbered events under the phone's id for the chat (ADR 0139).
- A click on a model in the page's model menu applies it with its default level; the level is an optional second step behind the row's chevron. Before, a model with levels applied only after a level was picked (ADR 0144).
- A message sent to a chat while its turn runs is no longer lost or refused. `send`, `chat_send` and the phone's `chat.send` are one operation (`Host::send_message`): the message waits in the chat's queue, kept in the store, and runs as a later turn, in order, with its model and mode, also after a restart and also after Stop. One that then cannot start is kept in the chat as a failed turn. The phone's receipt reads `accepted` "Queued" while it waits and `completed` once its turn started; a retry queues it once (ADR 0143).
- A runtime with no model chosen no longer starts on Ollama's `qwen3:4b-instruct`, which may not be there. It starts on the model the person picked last (kept in the store, so every client and a restart see it), else, with `ArkUi::pick_default_model(true)`, on the first model a connected provider can run (subscription, local, API key; never an app's endpoint or a second account), else on no model: clients ask for one and a turn says "Choose a model." (ADR 0142).
- Sidebar tiles in one row share one height: a tile whose name takes two lines no longer stands taller than its neighbour.
- A message the agent never answered (its turn failed or was stopped) is carried to the next turn whole, up to 4000 characters. It was cut to 300, so an agent told "take the role from my message above" saw a fragment.
- A turn that failed because its model could not be reached reads "That model is not available here. Pick another." with a Choose model button that opens the model menu, instead of the runtime's "provider: http: error sending request for url (...)".
- The tray of questions and failures no longer covers the composer of an app's chat view: it sits above the composer and follows a resize.
- A failure notice goes away once a later task of the same agent finishes in the same chat.
- The agent a schedule made for itself (`agents.schedule` without `to`) is no longer listed as one of the person's agents: not in `agents`, `agents {all}` (the sidebar and `client/v1/agents`), `agent_contacts`, the phone's chats and home, the board, delegation or the names a chat turn reaches. The agent record says so (`AgentRecord.kind`, `for_schedule`), set when it is made; an older store is marked when its project loads (ADR 0120 amendment).

### Breaking

- `ark_model::ModelOption` has a new field `chat`; struct literals add it (the catalog sets it).
- `send` and `chat_send` are one method. `send` takes an optional `session`; `chat_send` is an alias that requires it. While a turn runs, both answer `{queued: true}` instead of failing with "the agent is already working"; a client that follows its own turn live sends `queue: false` and is still refused (the terminal's remote client does). Pictures are still refused while a turn runs.
- With no `ARK_PROVIDER`, `ark_model::from_env()`, `from_env_arc()` and `ModelRouter::from_env()` return `ark_model::NoModel` instead of Ollama with `qwen3:4b-instruct`. Set `ARK_PROVIDER=ollama` (and `ARK_MODEL`) to keep Ollama. A tier's `ARK_MODEL_FAST` or `ARK_MODEL_STRONG` alone, or a bare model in `model_spec`, no longer means Ollama: name the provider. `ProviderError` has a new variant `NoModel`; `Provider::chosen()` and `ModelRouter::chosen()` are new.
- `ark_bench::Verdict` has a new field `scores` (struct literals add it; `Verdict::pass`/`fail` set it).

## [0.56.1] - 2026-11-28

### Fixed

- A step an app shows for the person to review (a `toolRenderer` with `render`, such as a design proposal to keep or discard) stays in sight after the turn: its block keeps a line naming it and stays open. 0.56.0 hid it with the other steps, so the review could not be opened (ADR 0131 amendment).

## [0.56.0] - 2026-11-28

The chat and the sidebar read like the owner's reference (answers without step lines, big faces for pinned agents, each agent's last message under its name); the Computer works behind the person's window (ADR 0132); a Mac set up over SSH serves in its login session.

### Changed

- A finished turn shows no step summary ("Writing package.json and 1 more step" is gone, ADR 0131). A block has one line only when a step failed, was denied or was refused, shown as soon as it happens; the line names that step and opens the steps. While a turn runs, its steps stay folded and the working line names the step that runs. A picture the Computer took shows under the folded steps.
- Sidebar (ADR 0112 amendment): tiles in two columns with 64 px faces, ARK and pins first, two tiles at least, at most eight. Rows have a 40 px face, the name and one line of the agent's last message; the date is gone (rows still say "Needs you"). The default width is 272 px (was 236).
- `agents {all}` rows: `preview` is the first line with words of the newest answer in the agent's latest chat, without Markdown marks or code fences, else that chat's title as before (also when that turn does not read). One turn is read, four when the newest has no answer. A chat another agent started showed "Task t-… delegated".

- The Computer uses a Mac app behind the person's window (ADR 0132): `open` starts or finds the app without bringing it forward, presses and checkboxes use the app's accessibility actions, `type` sets the field's value (select-all and typing only when the field does not take it), keys go to the app's process. Only a step with no such way (a point, a scroll, a control without an action, a key to an app with nothing focused) brings the app forward, after the person has paused, and then gives back their window and pointer; while they keep typing it is refused with "try again when they pause". Nothing else waits for the person, and nothing asks for the app to be in front. Checked live on this Mac: Safari stayed in front while TextEdit was typed into and Calculator pressed.
- `Screen::in_background` (default `false`): a screen that acts behind the person's window. `FakeScreen::background()` for tests.
- An app behind the person's window with several windows is acted on in the window the agent last looked at or opened, else its front-most visible one (was: refused, "No unique focused native window").

- A Mac set up over SSH with the person logged in at its screen serves from a launchd agent in that login session (`~/Library/LaunchAgents/dev.aiark.<name>.plist`, `launchctl bootstrap gui/<uid>`), not from `nohup` under sshd, so the Computer there can see and use its apps once the person allows ARK on that Mac. An old SSH-started copy is stopped first; removing the computer boots the agent out and deletes it. Without anyone at its screen it starts as before. `Facts.gui` and `Started.screen` say which. Checked on this Mac: the start script bootstraps a throwaway agent, a second run finds it running, the remove script takes it out (`ARK_REACH_LAUNCHD=1`).

### Breaking

- `ark_reach::Facts` has a new field `gui` (struct literals add `gui: false`).
- `ark_orchestrate::latest_thread_title` is now `latest_thread_preview` (same arguments; it returns the last answer's first line before the title).

## [0.55.0] - 2026-11-20

An agent reaches the person's agents by the name they write (ADR 0130).

### Changed

- On the person's own turn in an agent's chat, the agent may start (`agents.start`) and message any of the person's live agents. Before, it reached only its contacts (`delegates_to`, parent, agents it made, groups), and an agent asked to "delegate to Engineer censu" was refused three times. Delegated, started, scheduled, automation, group and Work item work keeps the contact rules; `agents.delegate` still goes only to `delegates_to`.
- `agents.start`, `agents.message`, `agents.delegate` and the person's chat hand-off take the name as written: case, spaces, punctuation and word order do not matter, the title counts, and a name of six letters or more may have one typo in each six, never in a digit. A name two agents could have is not guessed. A name that matches nothing is answered with the agents it may reach, as `name (Title)`.
- `to` lists the agents the sender may reach, with titles. `agents.message` says to use `agents.start` to give an agent work.

## [0.54.0] - 2026-11-20

An agent does what it is asked (ADR 0129).

### Changed

- The rule every agent's system prompt carries no longer says that "actions that change state need explicit human approval". It says to call the actions the task needs, including ones that change things, that the host asks the person when an approval is needed, and never to ask in text or to say it is read-only. Agents in Auto chats answered "the project is read-only" and did nothing.
- Codex is told its read-only sandbox is only for itself and does not limit the host's tools. Codex passes its sandbox to the model, which then told the person it could not write.
- `code.run` says to load `process.start` for a project's own commands when the session has a terminal. It said "when it is offered", and agents read an unloaded `process.start` as missing.
- The check nudge (ADR 0108) says the person has not seen the reply it holds back and asks for the whole answer. A model answered "I already checked it" and the credentials it had made were lost.
- `browser.click`, `browser.type` and `process.start` count as a look for the check nudge: their answer is the page or the command's output after they ran. They still ask where approvals ask. A navigation click no longer brings a "check your change" round, and tests run after an edit check that edit.
- `find_capability` for an installed program says to run it with `process.start` (it said only "pnpm is installed.").

## [0.53.1] - 2026-11-19

### Fixed

- `ark-reach` builds for Windows again (it used `tokio::net::UnixStream`, which tokio has only on Unix). On Windows, `Tunnel::open` refuses with "Linking a computer over SSH is not available on Windows yet", where before it failed on the path check.

## [0.53.0] - 2026-11-19

The Computer asks once a turn, and an Auto chat does not ask (ADR 0128).

### Changed

- The Computer asks once a turn, not at every action (ADR 0128). Every Computer action but `apps` shares the approval class `computer` and is no longer `ask_each_time`. An Auto chat uses the computer without a question: the person's message asked for the work. Otherwise the first action of a turn asks ("ARK wants to use your computer:", Allow or Deny) and the yes covers the rest of the turn, sends included; it is never remembered. An agent allowed to act alone still asks once a turn when someone can answer.
- Turning the Computer on no longer says "It still asks before each step.".
- A click in a picture (`computer.point`) is no longer asked with the ring on the spot when the turn already allowed the computer.
- A stored lasting grant `computer:<app>` no longer matches any call.

### Added

- `ActionDescriptor::once_a_turn` and `ask_once_a_turn()`: outside Auto one question a turn per approval class, never remembered.
- `GrantKey` with no fields gives its group as the class. `ark_computer::GRANT`.

## [0.52.0] - 2026-11-17

A note is sent back after each step, the first reply included; a rotated Claude Code session keeps its cached system prompt (ADR 0127).

### Changed

- A one-line reply with no tool call is sent back as the first reply to a task that is not trivial on the person's own turn, not only after narrated calls. The reply after the nudge is the answer.
- The note nudge and the reply that announces work are sent back again after any step that ran a call, at most 8 a turn (was once a turn).
- The check nudge after an unchecked change is once per change (was once a turn).
- The system prompt asks for all of the work asked, no optional extras and no asking whether to continue (it asked to end with the single most useful next step).
- A one-line reply that cites a result (`inv:`) is not sent back as a note.
- A reply sent back for naming a file no call wrote is withdrawn, so the person sees one answer; a sentence saying a file "has to" be made is not read as a claim.
- The system prompt allows one more try of a call that failed or did only some of the work (it said not to re-run any tool), and has no em dash.
- `ark-bench`: `recall-answer` checks turn 3 against the price the model's own table gave P-107, so it can pass live.
- A vendor session that rotates opens with the lane's first system prompt; changed instructions and tools loaded later go as a `<host_update>` before the transcript, so Claude Code keeps reading the system prompt from its cache.

### Added

- `SessionBackend::open_from` (default: opens as before).
- `Harness::first_note` (default on): whether a one-line first reply is sent back. The orchestrator turns it on only for the person's own turn.

## [0.51.0] - 2026-11-16

A chat turn is nudged once on a one-line note and has 40 steps (ADR 0125). Colleagues started from a person's chat with a named agent continue that chat when they finish (ADR 0126).

### Changed

- A turn that ends on one line of at most 240 characters after narrated calls is asked once to continue, in the person's chat turn and group chat turns as in brief tasks. Not when the line ends in `?`, a call was refused or denied, or the turn called an action with `ends_with_short_reply`.
- Default step limit 16 to 40 (`Harness`, `Ark`). Scheduled runs and automation steps use at most 16. A brief's own `max_steps` still wins.
- The forced answer at the step limit says what was done and what is left, and does not ask to continue.
- A one-line note that gets this nudge is taken back from the page (`TextWithdrawn`) when it was streamed, so an answer the model gives again shows once.
- `Harness::brief_task` is deprecated and does nothing.
- When every colleague a person's chat turn started with `agents.start` has ended, the agent continues that chat once with their results (as data), in the chat's mode. At most 3 continuations per person message; nothing continues when the person stopped them all, or when the turn that started them was stopped or failed. The continuation's stored turn has no person message. `agents.start` from such a turn is `ends_with_short_reply`.
- `agents.create` from an agent with its own folder gives the new agent that folder.
- The phone shows a continuation as the agent's message only; `chatView` draws no person line for a turn with no input.

### Added

- `ActionDescriptor::ends_with_short_reply` (set on `role.set`, `groups.set`, `work.later`, `agents.schedule`, `agents.unschedule`, `mode.set`), `DEFAULT_STEPS`, `UNATTENDED_STEPS`.

### Breaking
- New public fields `Mail.result`, `TaskRecord.continues`, `TaskNode.continues`. Struct literals add `result: false` and `continues: None`.

## [0.50.0] - 2026-11-16

A named agent's chat turn follows the chat's mode (ADR 0123). Files in a named agent's chat are in the agent's folder (ADR 0124).

### Fixed

- A named agent's chat in Auto no longer asks before every change. The orchestrated harness ran as Manual whatever the chat's mode was; the person's own turn in an agent's chat, and the `work.later` work of such a turn, now take the chat's mode (Auto runs what does not ask every time, Manual asks, Plan offers no changes). Group turns, delegated and started work, schedules and automations keep asking.
- An agent allowed to act alone (`allow_mutate`) still asks for actions that ask every time (`ask_each_time`, `person_only`) when there is someone to ask. It ran them without a question before. This holds for every host of the harness (the plain chat and the SDK too): with `allow_mutate` and an approval gate they ask, with no gate they act alone as before. It includes `agents.schedule` in ask mode and `computer.*` steps. A scheduled run, delegated work or group work of such an agent now waits for the person at those steps: the task stays `Waiting` on "your answer" with its question listed, with no timeout, until it is answered, stopped or cancelled. Automation steps are unchanged.
- Files in a named agent's chat open, list, upload and show their thumbnails in the agent's own folder (ADR 0124). A chat's file location may name the agent's chat (`{ runtime, project, session }`); the host answers for a session that is a conversation of an agent of that project and refuses any other. They were read in the project's top folder, so after the agent's folder changed a link, card or thumbnail failed with "No such file or directory (os error 2)". `hello` answers `"agent_chat_files": true`; `ark.at(location).agentChatFiles()` is true only for the page's own runtime with the flag; `chatView` with a `location` option sends file calls and `openFile` there.
- A file that is not in the folder says "<name> is not in <folder>" instead of the operating system's error.
- Pictures are admitted and checked at the turn start in the agent's own folder. One that is not there fails the task with "The picture <path> is not in <agent>'s folder."
- `ark_orchestrate::agent_chat_scope` answers the scope of an agent's chat from the store.
- Residuals: files an agent wrote in a folder it had before a change stay there, and a link to one says it is not in the new folder (no fallback). A chat of an agent on another computer, and a runtime without the flag, keep today's behavior.

### Changed

- An agent's prompt line for changes that ask is one line in every mode: "Some changes ask for approval first: call the action, it runs or the person decides. You are not read-only." An agent with `allow_mutate` and an approval gate gets the same line; "You make changes without asking." is left for `allow_mutate` with no gate.
- `TaskSpec.later` and `TaskRecord.later` (set only by `work.later`, never read from a sent task) mark the work a turn handed off.

### Breaking

- `TaskSpec` and `TaskRecord` have a new public field, `later: bool`. Build a `TaskSpec` with `TaskSpec::new` (or `..Default::default()`), or add `later: false`. Stored tasks load as before.

## [0.49.0] - 2026-11-15

Pictures go with a message in a named agent's chat (ADR 0121). A delegated task that ends on a note is asked once for its result, recent answers are carried whole, and an agent knows its changes ask (ADR 0122).

### Added

- `submit_task` and `work_admit` take `task.images` (project paths, at most 8, 3.5 MB each, 20 MB together, PNG, JPEG, GIF or WebP), as `chat_send` does. The orchestrator reads each picture when it admits the message and records its `sha256` and `size` on the task (`TaskRecord.images`, `TaskImage`) and on the work submission. When the turn starts it reads them again and fails the task, naming the file, if one was removed or changed. The model is shown what was checked, the stored turn lists the paths, and `TaskNode.images` lets a client draw them. An agent on a program is sent no picture: its brief lists `ATTACHED IMAGES` with the paths. Only the person's own message carries pictures: delegation, `agents.start`, schedules, automations, group turns and posted results refuse them. Steering (`message_agent`) stays text only.
- `hello` answers `"images": true`; a client attaches pictures only when it is there. A chat asks `ark.at(location).taskImages()` with its own location (true only for the page's own runtime with the flag, false for another computer); `ark.taskImages()` answers for the page's own runtime. `ark.chatView` passes `{ images, named }` to `submit` and exposes `addImages`, `stashImages` and `restoreImages`. A dropped image still over 3.5 MB after the page shrinks it is refused with a message and goes into the project as a file.
- `ark_files::images(root, paths)` and `AttachedImage`: the one reader of a message's pictures (the limits of ADR 0106), used by `chat_send` and by tasks. `ark-orchestrate` depends on `ark-files`. New exports: `ark_orchestrate::TaskImage`, `Orchestrator::general_work_pictures` (what a new chat's first turn is sent, checked as a task's start checks it).
- Benchmark workload `recall-answer`: a table written in turn 1 is asked about in turn 3. It fails on 0.48.0 and passes now.

### Changed

- A delegated, started, scheduled or automation task (an automation step included) whose last reply is one short line (a note on its steps, as in "Checking the project files") after it narrated its calls is sent back once to give the result. Whatever it answers next is its result and the task ends `Done`; nothing fails for a second note. `Harness::brief_task(bool)` and `reads_as_note` are new; the orchestrator sets `brief_task` for every task that is not the person's chat turn.
- The carried conversation keeps the newest answer up to 4000 characters and older carried answers up to 2000, with their line breaks, and says "(clipped: N of M characters)" when it cuts one. It was 500 characters per answer, joined into one line. `CarryPolicy` gains `newest_answer_chars` and `older_answer_chars` (stored policies read with the defaults). The carried conversation of a long session is about 740 tokens larger (`long_session`: 770 to 1,507 tokens at 1,500-character answers).
- An agent's prompt says "Your changes ask for approval first: call the action and it is approved or refused. You are not read-only." when it has someone to ask (an approval gate, or an automation run), and "You make changes without asking." when it may. Work that reached the agent through a group says it asks. With no one to ask there is no line. About 24 tokens per agent request.
- With no one to ask in the run, the refusal of a state-changing call says that no one can approve it there and to report what would have changed, and no longer tells the model to "reason from read-only evidence".

### Fixed

- A table or list an agent answered two turns ago is still in the next turn's carried conversation, with its rows on separate lines. The carry-over used to join an answer into one line of at most 500 characters.

### Breaking

- `TaskSpec` has a new public field, `images: Vec<String>`. Build one with `TaskSpec::new` (or `..Default::default()`), or add `images: vec![]`. Stored tasks, graph nodes and submissions load as before.

## [0.48.1] - 2026-11-15

A chat opens at its newest message, and a round arrow returns to it.

### Added

- Away from the newest message, a round arrow over the composer scrolls back to it and follows the reply again.

### Fixed

- A chat opens at its newest message. It used to open where a saved position said, usually the top, and a chat surface put in the page again (a split, a tab) went back to the top.
- A sent message no longer comes back as a draft when the chat is opened again.

## [0.48.0] - 2026-11-13

A named agent schedules work from its own chat, and each run answers there as its next message (ADR 0120).

### Added

- `agents.schedule` and `agents.unschedule` on a chat turn of a named agent (not on a scheduled run, started or delegated work, or an agent program; `AgentSpec.tools` can leave them out). Each run's answer is posted once into the chat that asked, as the agent's message (`reply`, scrubbed). The chat's mode decides the approval: Auto asks nothing, ask mode asks each time, Plan does not offer them; an agent with `allow_mutate` does not ask. The agent made for a schedule has no more tools than the asker and asks before it changes anything. An agent sees and stops only its own schedules, keeps at most 10, sets runs at most once an hour, and may schedule only for itself or for an agent made for the schedule.

### Fixed

- A schedule that reports into a named agent's chat no longer fails at its first run: the result chat is checked outside the project transaction, which cannot read an agent's scope.

## [0.47.0] - 2026-11-13

Agents answer later in the same chat (ADR 0118); agents' exchanges show as one quiet line that opens them (ADR 0119).

### Added

- `work.later {brief}`: on the person's own turn and a group-chat turn, an agent hands its work to the background and ends the turn with a short reply. The work runs as the same agent in a new conversation that no list of the person's chats shows (`SessionRecord.background`), reports to the chat it came from, and its answer is posted once as the agent's next message. A new message in the chat does not cancel it; stopping the work (the tile's Stop) posts nothing. One hand-off per turn, at most 3 open per agent. It keeps the approval behavior of the turn: same origin, same agent, same gate, and the conversation records the chat's execution mode (nothing reads it for an orchestrated agent today). Offered only on a chat turn (`person`, or the new `TaskSpec.group_turn` the group driver sets); not on an SDK `submit` of a plain task, Give work, delegated, started, scheduled, automation or Work tasks, on the work it started, or to an agent on an agent program; an app can leave it out through `AgentSpec.tools`.
- `Post.kind` (`PostKind::Result` by default, `Message`) and `Post::message()`; `TaskSpec.reply`, `TaskSpec.group_turn` and the same on `TaskRecord`; `SessionRecord.background`; `ark_store::scrub_text` and `ark_runtime::scrub_text` (the store's scrubber, public); `ark_orchestrate::EMPTY_ANSWER`. The posted answer and its notice are scrubbed of secrets; an empty answer is posted as a failed message. A post or task stored before reads as before.
- The page draws a `message` post as an agent turn (no card, title or caption); a failed one is a notice. The window host shows a message that lands in a group member's thread as that member's next message in the group. The notice for a finished or failed answer says the message or the reason.
- `ark_interact::exchanges`: `lines` (what one chat's turns started with other agents: a note, a brief, a reply, grouped per turn, with a plain label) and `talk` (the messages between two agents, newest 200, each clipped to 2000 characters). `ark_orchestrate::said`, `known`, `Said`, `Known`: the same read from the store.
- Window calls `exchange_lines {project, agent, session?}` and `exchange_talk {project, a, b}`.
- `ark.chatView(el, { exchanges: { project, agent, name?, look? }, ... })` (the `exchanges` option): a turn keyed `task:<id>` gets a line ("2 messages with CMO", "Messaged CSO and CMO") when that task reached other agents; the line opens what they said over the chat surface (Back or Esc returns at the same scroll). The name takes `--pet-ink` and carries `data-variant`.
- `chatView`'s `exchanges` option may be a function returning the descriptor or null, read at each use; `view.refreshExchanges()` after a switch of agent or chat.

### Breaking

- `Post` gains `kind`, `TaskSpec` gains `reply` and `group_turn`, `SessionRecord` gains `background`: a struct literal adds `kind: PostKind::Result`, `reply: false`, `group_turn: false`, `background: false` (or uses `Post::new`, `TaskSpec::new`). `ark_runtime::PostKind` and `ark_orchestrate::WORK_LATER` are new exports.

### Changed

- The record of an `agents.message` note keeps its text, masked for keys and passwords (clipped to 1000). Notes saved earlier have none and are not shown in exchanges.
- A failed write of that record is logged instead of dropped silently.

### Known gaps

- The phone draws a message post as a result card until the client protocol carries `kind` (plan P5).
- The page has no reduced-motion rule for turns; a message that arrives live rises like any turn.
- A notification shows the message as written, markdown marks included.
- `TaskSpec.reply` and `report_to` are settable by any client that can submit a task, so a client can draw a result as a message.
- An answer posted into a chat that was deleted is not shown; the result stays in the task record.
- Not verified with a live model: that it calls `work.later` for slow work and not for a quick question.

## [0.46.0] - 2026-11-13

A chat makes a group of agents with shared rules (ADR 0117). Links in replies open. Selected text shows in every palette; no palette uses cyan.

### Added

- `groups.set {name, rules?, members}`: from the person's own chat message, makes a group of agents, or updates the group of that name in the folder (rules replaced by the call's list, listed members added, others stay; removing a member is a window action). A new name becomes an agent with its own role and personality (`standing`); an agent of the folder joins and keeps its own. Members may `agents.message` and `agents.start` each other, never delegate. Rule set `group-<id>`, all always, at most 20 rules of 300 characters per group and 20 per agent. Offered only as the first call of a person's turn. Members already on a group of that name (one made in the window) join too. The same input twice changes nothing. New agents are made first; if one cannot be made, those this call made end, nothing else is written, and the same call later makes them again. Work a member starts on another through the group asks before it changes anything, even on an agent with `allow_mutate`, and such an agent takes no message from it.
- `AgentSpec.groups` (group ids), `ark_orchestrate::group`, `Orchestrator::put_group`, `Orchestrator::leave_group`, `EventKind::Group` (live only), `RuleBook::remove`.
- The window's `group_update` and `group_delete` take the group off the members left out, and delete remove the group's rule set.

### Breaking

- `AgentSpec` gains `groups`: a struct literal adds `groups: Vec::new()` or uses `AgentSpec::new`. It is left out of the JSON when empty: a reader of `agents {all}` rows treats a missing `groups` as none.
- `Group`, `Member` and the `#groups` scope are defined in `ark_orchestrate::group`. `ark_interact::groups` re-exports `Group`, `Member` and `SCOPE`, so paths through `ark_interact` keep working. `EventKind` gains `Group`: an exhaustive match adds an arm.

### Changed

- `agents.create` no longer copies its creator's `look`, `standing`, `title`, `description` or `delegates_to` to the new agent. It still keeps the model, tools, budget, profile and skills, and the creator and the new agent still contact each other.
- `role.set` may now follow `groups.set` in the same turn (and the other way round); a refused or failed `role.set` or `groups.set` no longer uses up the first call.
- No palette uses cyan. Monokai's accent, cursor and literals are its orange (`#fd971f`), its doc colour its purple. Chart colours: Dracula, GitHub and Xcode replace their cyan or teal; the default sage and sky blue become green-grey (`#86a68c`) and muted violet (`#9089b8`). `palette.test.mjs` fails on any cyan custom property.

### Fixed

- A link in an agent's reply did nothing when clicked in the window: the window opens no windows of its own, so `target=_blank` was dropped. A web link now opens in the person's browser (window call `ark_open_link`, http and https only; in a browser, a new tab). A link to a path with no scheme (`[plan](./PLAN.md)`) opens the file in ARK's file view. `links.test.mjs`.
- Selected text was hard to see: 22% of the accent gave 1.36:1 against the page. A `--selection` token now sets it per palette (32% of the accent on light palettes, 45% on dark): at least 1.5:1 on light and 2:1 on dark, with text above 5.6:1. Apps restyle selection through `--selection`. `palette.test.mjs` checks every palette in WebKit.

## [0.45.0] - 2026-11-09

Fixes from the owner's first day on 0.44.0: a moved agent's Stop, model list and folder; a one-row composer (ADR 0114 and ADR 0115 amendments).

### Added

- An agent keeps the role its person gives it in chat: `role.set` stores `AgentSpec.standing` (4000 characters), and the agent's next message starts from it (ADR 0116). Offered only in turns the person started.
- `ark.hiddenFolders()`: the folders the person removed from the sidebar, so an app leaves their agents out of its own lists.
- `agent_folder` on an agent that runs on another computer changes its folder there (resource op `agent_folder`); that computer checks the path. `agents {all}` rows of such agents carry that computer's `folder` and `own_folder`.

### Breaking

- `AgentSpec` gains `standing`, `TaskSpec` and `TaskRecord` gain `person`: a struct literal adds `standing: String::new()` / `person: false`, or ends with `..Default::default()` (for `TaskSpec`) or uses `AgentSpec::new`.

### Changed

- The composer is one row: + on the left, the text, then the microphone and Send. Long text grows the row; the buttons stay on its last line.
- The sidebar's round buttons (Search, +, Settings, an app's views) share one size and one icon size, with a mouse and on touch.
- `cancel_task` asks the task to stop and answers within 3 s: `{stopping: true}` while a step that cannot be cut short still runs. A Stop on an agent on another computer no longer times out.
- `agent_move` keeps the agent's model only when the other computer offers it (or does not answer); otherwise the agent uses that computer's default.
- `agent_folder` refuses a path that is not absolute.

## [0.44.0] - 2026-11-09

An agent's details hold its setup, apps may list only their agents, group chats, an agent runs on a computer the person picks (ADR 0113, ADR 0114, ADR 0115).

### Added

- An agent's details (ADR 0115): rows Name, Model, Computer (`identity.computer`), Folder; the face picks the pet (`identity.pet`). Window call `agent_folder {project, agent, path|null}` gives one agent a folder of its own (`Engine::workspace_dir` takes the nearest folder up the chain); `agents {all}` rows carry `folder`, `own_folder`, `model`, `description`.
- `ark.newAgent({ open, assistant: false })`: only the app's agents and groups in the sidebar, the latest opens at start, one New agent button when there is none; `open` gets `anchor`. `ark.askFolder(anchor, title)`.
- A view with `groupConversation: true` makes the sidebar list `groups` as tiles. `ark.chatView` turns take `author`.
- Client protocol: `AgentCreateInput` gains optional `title` and `look`.
- An agent runs on a computer the person picks (ADR 0114): window call `agent_move {agent, project, place}`; `agents {all}` rows of agents on other computers carry `place`, `session` and `location`; they work through the held-chat resource routes, and show as remembered when their computer does not answer.
- Group chats (ADR 0113): window calls `groups`, `group_create`, `group_update`, `group_delete`, `group_messages`, `group_send` and event `ark:group`. A message goes to the `@Name` members, else the only member, else one router call, else the last speaker. Replies that name `@Other` hand on, at most 6 per message. The rules are in `ark_interact::groups`.

### Changed

- The details pane's Title row is now Name: it renames the agent (or the chat when there is no agent).

## [0.43.1] - 2026-11-09

Name a new agent, delete one (ADR 0112 amendment).

### Added

- `ark.action({ where: "agent" })`: an item in an agent tile's menu (not ARK's), with `{ agent: { name, project, title } }`.
- `api.toast(message, { action: { label, run } })`: a toast with a button (Undo); it stays 6 seconds.
- Window calls `agent_end {project, agent}` and `agent_restore {project, agent}`: end an agent the sidebar lists, in its own folder whichever chat is shown (its chats stay), and bring it back as it was. Chat-scoped resource calls keep acting only on their chat's folder.

## [0.43.0] - 2026-11-09

One sidebar like the owner's reference (ADR 0112).

### Added

- `AgentSpec.look`: how the app draws an agent (an avatar key it chooses). In graph agent nodes and `agents {all}` rows. `ark.agentIdentity` resolvers get `(name, look)`.
- `ark.newAgent({ open({ location }) })`: what the sidebar's + does. Without it + starts a chat.
- Client protocol: `AgentRow` (`GET /client/v1/agents`) gains `look`, optional in the Swift bindings, so the iPhone can draw the same pet.
- The sidebar's trailing edge resizes it (200 to 400 px, remembered), hides it when dragged under 150 px, resets on double click and moves with the arrow keys.

### Changed

- Agent tiles center in the sidebar (one alone, two side by side, a fourth on a centered row).
- The sidebar's top holds round Search and + buttons; its foot holds the profile (from `ark.profile`), which opens Settings, and the app's `nav` views as round buttons.

### Removed

- The fixed rail (`#destinations`), its Chat button and compact bottom bar; the hide-sidebar button; the New chat row. New chat stays on ⌘N, `/new` and a tile's menu.

## [0.42.1] - 2026-11-09

The phone lists agents and their chats (ADR 0111).

### Added

- Client protocol 1.11 (`agents.threads`): `GET /client/v1/agents`, `GET /client/v1/agents/{project}/{name}/conversations` and mutation `agent.conversation.start`. `GET /client/v1/chats` lists each agent's chats with turns. A send to a non-default chat of an agent runs in that chat (`TaskSpec.thread`), or steers it while it runs; it was landing in the first chat. The conversation read shows that chat's tasks. See `docs/MOBILE.md`.

## [0.42.0] - 2026-11-09

Agent-first window (ADR 0109, ADR 0110).

### Added

- An agent has many chats. `TaskSpec.thread` names the chat a person's task runs in (a session in the agent's scope); none is its first chat, `agent.session`, as before. Host calls `agent_conversation_start {agent}` and `agent_conversations {agent, project?}`; `Orchestrator::start_thread`, `threads`, `message_thread`. A thread is refused when it is not a chat of that agent, and for agents on an agent program.
- Chats of one agent run at the same time. One task runs per chat; the first chat, Work and automations share one lane as before. Each chat has its own working state, steering, vendor session and browser; identity, tools, memory and folder are shared.
- `conversations.search` and `conversations.read` (Observe): an agent or ARK looks back at its other chats on request. Word match over titles, gists and stored turns of the newest 200 chats, 40 turns each; at most 5 excerpts and 2,000 characters, one chat read at most 4,000. Offered only when the scope has another chat with turns, and then loaded with the turn (an app's capability catalog does not name it) with a distiller that shows its bounded output whole. Work and automation sessions are never searched, nor another agent's chats.
- Agents' chats with the person (not tasks another agent delegated) get `memory.suggest` under the same rule as the general chat (asked to remember, or the scope already has memory).
- Runtime-wide host calls `agents {all: true}` (every top project's agents, with `preview`, `running`, `program`) and `sessions {general: true}` (top projects' chats only, with the project name).
- `/history [words]`: this agent's chats, newest first; in a general chat, the chats of every top project with their folder.
- The sidebar lists agents: ARK first, then pinned, then recent, as tiles then rows, with no project tree. The title opens Recent chats; New chat starts a chat with the current agent. Folder actions are in the details pane and the palette.

### Changed

- `AgentRecord.running` lists what runs now and is the only source of it; the agent's state is derived from it. `current_task` is still written (the first entry) for older readers. `Mail.thread` keeps a late message with its chat. Graph: `AgentNode.running`, `TaskNode.thread`. `Control::Message` and `Control::MessageWithContext` take `thread`. **Breaking for struct literals and exhaustive matches** on `TaskSpec`, `TaskRecord`, `AgentRecord`, `Mail`, `AgentNode`, `TaskNode` and `Control`: add the fields (`..Default::default()` where available).
- `agents {all}` skips a damaged agent or task record instead of failing the whole list.
- `EventKind::Message` has `thread`: the chat a note went to. A message that names no chat steers the first chat's running task, else the only running task, else the inbox.
- `PerAgent::release` (default method, does nothing) and `BrowserService::release(owner)`: a chat's browser pages and sign-in lease close when its task ends.

### Removed

- **Breaking:** `ark.rail` and `ark.projectSection` (they throw a named error), the sidebar project tree and its Boards section (the board panel and palette stay). Creating a named project with no folder.

## [0.41.0] - 2026-11-08

Found in the owner's ARK Desktop traces, 71 turns from 2026-10-03 to 2026-11-07 (ADR 0108).

### Added

- `files.read` attaches a png, jpeg, gif or webp of up to 3.5 MB as a picture the model sees. A larger file says it is not attached and why. Before, the model was told pictures are not readable, so a screenshot the person added could not be seen.
- `browser.screenshot` (Observe) returns the browser view as a JPEG, so the agent can see the page it opened. What is on screen, a signed-in page included, goes to the model provider, as `browser.read` text already does.
- The first message of a turn says what the session has: `== THIS SESSION ==` with terminal, local pages, pictures and Computer. It is built from every registered action, so a preloaded action withheld from the first request (ADR 0102) is still stated. Before, the agent guessed and said "no terminal" one turn before starting a server.

### Changed

- An agent that changed something it can check (a Mutate call that succeeded, in a namespace that has an Observe action, such as the browser, a process or the computer; a file write is not nudged; a volatile call such as `computer.look` counts as a look) and answers without looking again gets one round asking it to check the change or say plainly it is unchecked. Never twice in a turn. While that round is still possible the reply is held, so an answer that gets it is never shown and taken back. `self_check` reads `changed N; checked after: yes|no` and fails when the change stayed unchecked or the turn ran out of steps; that failure does not start the critic. Before, `self_check` passed whenever any evidence was cited (61 of 62 traced answers), including answers the person then said did not work. Scripted tests that change something in such a namespace and then answer need one more scripted answer.
- Working state (`research_state`) belongs to a chat: the table is keyed by project and session, and a migration moves old rows to the session `#legacy`, which nothing reads. Orchestrated work without a chat uses its task id, an automation run its run id, a CLI one-shot `""`. `Store::get_research_state` and `put_research_state` take the session; `Harness::chat` sets it. **Breaking for code that calls these directly:** pass the chat id, or `""` for a one-shot run. Before, one chat's working state reached every chat of the project (a "hello" was answered with another chat's Rust program).
- A turn's input and answer, every text in its trace, its working state and its notes are stored with secrets replaced by `[redacted]`: URL passwords, `NAME=value` (or JSON `"name": "value"`) where the name ends in KEY, TOKEN, SECRET or PASSWORD, or has it before `_` or `-`, and `sk-`, `ghp_`, `github_pat_` and `AKIA` keys. The running turn still has the real text. Files and tool call records are not changed.
- A model a provider answers 410 for fails with "<model> was retired by <provider>. Pick another model." and leaves the model list for the rest of the process (`x` and `x:latest` are the same model). New `ProviderError::Retired`. **Breaking for exhaustive matches on `ProviderError`:** add an arm.

## [0.40.0] - 2026-11-07

### Changed

- Every chat starts in Auto, and Auto runs every state-changing action without a question, except what asks at every call: image generation (it spends money), Computer (the person's own screen), installing or connecting a capability, standing work set up by a schedule, and `mode.set`. A chat nobody chose a mode for (revision 0) is Auto, including older ones; a mode someone asked for in words (revision above 0) stays. Before, Auto skipped questions only for file writes and edits, a new chat started in Manual, and only the page switched it to Auto once. The page no longer does that step (ADR 0107). `ActionDescriptor::auto_eligible` now only decides what an automation, or a one-shot client with nobody to ask, may run unattended. Sending mail or posting through a connected service now runs without a question; connecting the service still asks.
- An image dropped on the chat, pasted into the composer or chosen with the plus button is a small picture above the text, with a remove button, and goes with the message. Before, the composer got the line `Added to the project: Screenshot.png` and no picture. Other files keep that line. A message may carry up to 8 images of up to 3.5 MB each (20 MB in all); the page makes a larger image smaller first (ADR 0106).
- `send` and `chat_send` take `images`, project paths. The model is shown them with the message; a model that does not read images is told so. The stored turn lists them (`Turn::images`, `TranscriptTurn::images`) and the conversation draws them, also after a reload. `upload_add` also answers `as`, the dropped name for each path. **Breaking for code that builds `ark_runtime::session::Turn` by hand:** add `images`.

### Fixed

- The Anthropic and OpenAI providers send the images of a person's message: Anthropic sent only a tool result's images (a person's would have been dropped), and OpenAI labelled them "The picture from the last result".
- The chat can be scrolled up while a reply streams. Before, a scroll up was pulled back to the bottom at the next chunk: a snap already queued ran after the person moved, and anything within 80 px of the end counted as the end. A wheel, touch, key or scrollbar press now lets go of the end at once, and scrolling back near the bottom follows the stream again.

## [0.39.0] - 2026-11-07

### Changed

- While the agent works, Enter sends the message into the running turn and ⌘↩ queues it for after. The waiting row reads "Sending". Before, Enter queued and only ⌘↩ sent.
- A Markdown file has no top bar. The person types into the page: the block under the caret shows its Markdown, the rest stays drawn, and edits save on their own. If the file changed elsewhere meanwhile, changes to different lines are merged; changes to the same lines keep the other version and say so. The raw editor, Edit and Done are gone for `.md`.

### Fixed

- A tool that panics fails its own call, and a turn whose task dies ends with an error, closes its questions and frees the chat. Before, one panic left the chat on "working" for good.
- Opening a `.docx` with a run of only spaces no longer panics (`byte range starts at 1 but ends at 0`). The spaces are kept.

## [0.38.0] - 2026-11-06

### Added

- Dictation shows the words while the person talks (ADR 0105). New call `dictation_preview` and `TranscriptionProvider::segments` (a default method, so existing providers keep working and show their words at Stop). Audio uploads while recording; a preview reads at most 30 s.

### Changed

- Dictation draws no label while listening or transcribing. A line shows only for the speech model download and for a failure. The draft is read-only while listening.
- Send closes the composer row on the right through a spacer, whichever controls the row draws (v0.36.0 left it beside the microphone when a hidden mode chip stayed in the row).

## [0.37.0] - 2026-11-06

### Breaking

- `createChatSurface` no longer takes `capabilities.mode` or returns `mode` and `controls`, and `chatView` no longer returns `controls`. The `chat-view-controls` slot is gone. An app that filled it puts the control elsewhere or drops it.

### Changed

- The composer has no mode chip and no Shift+Tab. Send sits alone at the right edge of the composer.
- The strip of open chats stays over a conversation view (a new chat) and shows it as a selected tab. Tabs keep their element while open, so the selection moves with a transition and a click highlights at once.

### Added

- A chat changes its own execution mode when the person asks in words. The model calls `mode.set`, the person approves every change, and the mode applies from the next message (ADR 0104). Plan keeps the tool, so a person can leave it. New action flag `stays_in_plan`.

## [0.36.0] - 2026-11-06

### Breaking

- The Work and Automations pages are removed (ADR 0103). Delete calls to
  `openView("work")`, `openView("schedules")`, `openWork` and the `registerWork` and
  `registerSchedules` page modules. The runtime operations are unchanged.
- The page no longer draws the app's `welcome` title, subtitle or suggestions. An empty chat
  shows a typing mark, then one local line.

### Added

- `ark.rail({ id, render(el, api) })`: buttons in the fixed rail for what the person pinned.
- `ark.profile(() => ({ name }))`: the person's name for the first line of an empty chat.
- `identity()` on a view's controller, and an optional `mark(model)` on `ark.modelPicker`: the
  title-bar chip and the details pane.

### Changed

- The composer hides the model chip until no model is chosen and the mode chip while the mode
  is Auto. A new chat with no turns is set to Auto before its first message; older chats keep their mode.

## [0.35.0] - 2026-11-05

### Changed

- The system prompt no longer names the project. The project's name, target and newest
  artifacts open the first message (`== PROJECT ==`), so the system prompt is the same for
  every turn of a profile and a vendor's prompt cache can serve it (ADR 0102).
- On a provider that caches its system prompt only whole (Claude Code), a turn's preloaded
  actions are offered from the second request. They stay listed in READY TO CALL.

### Added

- `Provider::caches_system_prompt_whole` and `SessionBackend::caches_system_prompt_whole`,
  default false. `MockProvider::with_whole_system_cache` for tests.

### Fixed

- A Claude Code answer that the CLI made the model resend through StructuredOutput is no
  longer asked again as if the model had given up. Only a refused native tool call counts.

## [0.34.0] - 2026-11-05

### Breaking

- The `work-chat` and `automation-editor` page views are removed. Open a work item's
  conversation with `ark.openSession(receipt.conversation)` (or `openWork(api, id)` from
  `work.js`) instead of `openView("work-chat", {work})`. Automations are edited on their card
  in the Automations view.

### Changed

- Automations is a list of compact cards: name, steps in plain words, when, an On switch for
  timed ones and Run. Typing saves. The canvas, execution inputs, step sources, history and
  revision labels are gone from the page; saved fields the card does not show are kept.
- Running an automation or a schedule, or opening a piece of work, opens its conversation in
  the normal chat.
- Work is a composer with the open work grouped under it (Needs you, Working, Waiting,
  To do). Failed and interrupted work is under Needs you. Stop, Start, Retry, Mark resolved and
  Archive are on a row's context menu. View all moves the composer up and shows the board.

## [0.33.2] - 2026-11-04

- Computer can launch a stopped application. An initial not-running result now reaches
  the guarded launch path. Permission, timeout and post-launch errors still propagate.

## [0.33.1] - 2026-11-04

- Isolate the pinned Computer native bridge build target from the consuming application.
  macOS11 application packaging now retains the bridge's upstream10.15 source target,
  with all compiler warning checks enabled. Bare application-name lookup is unchanged.
- Core0.33.0 remains immutable. Its Computer dependency fails packaging when a macOS11
  consumer overrides the bridge target. Consumers building that configuration use0.33.1.

## [0.33.0] - 2026-11-04

### Breaking

- Computer adapters carry bounded native action and recovery evidence. Custom Screen
  implementations must implement the new signatures in ark-computer. Existing stored
  chats, Work records and automation records remain compatible.

### Changed

- Blank automation canvas clicks no longer create drafts. Use Add automation or the
  explicit keyboard action. Studio's shared floating conversation starts at the right.

- Simplify Work controls and open its conversation directly after sending. Create and assign an agent when needed, with recoverable submission retries.
- Edit automation names in the header and start new drafts with a valid default name.

- Combine Design Studio, contextual menus and compact controls with the native Computer backend.
- Preserve current Work receipts, selection context, approval checks and cancellation fences.

## [0.32.5] - 2026-11-02

- Keep keyboard movement and focus on unsaved automation cards.
- Reconcile recovered save receipts into one automation card at its latest canvas position.

## [0.32.4] - 2026-11-02

- Open Automations as a canvas. Create in empty space, configure within the section and
  arrange automations with drawing, shapes, pan and zoom controls.
- Keep pending automation drafts available on the canvas. Preserve save and start attempts
  when configuration is closed and reopened.
- Remove the repeated Tasks heading. Simplify shared board cards and ticket properties.
- Compact vertical spacing, desktop fields and Start nodes. Connector lines follow actual
  port centers in compact and touch layouts.

## [0.32.3] - 2026-11-01

- Work uses the existing board controller and ticket detail, including pointer and keyboard moves and manual ticket creation. The compact message field preserves the assigned target, selected conversation and retry identity. Active executions refuse manual status changes.
- Automations uses one canvas editor. Add, zoom and fit controls stay in its lower corner. The inspector has one close control, aligned fields and contextual step actions.

- Repeating an admitted task start preserves the live in-memory attempt when another start already owns execution. Observers no longer overwrite that attempt with an older stored snapshot.
- Native Chats and Home hide internal workflow-step conversations. The canonical Work conversation, persistent agents and historical chats in ordinary child projects remain visible. This uses the existing execution marker without changing stored data or the client protocol.

## [0.32.2] - 2026-11-01

- Work and board tickets share their detail shell and properties. Board cards with a conversation open the same Work ticket. Board status and assignee use the same keyboard menu. Controls use compact desktop spacing and retain touch targets.
- Canvas keeps Save and Run visible, with secondary actions and step types in contextual menus. Zoom, close and reorder use accessible icon controls. Menu focus survives validation and layout saves.

- Native replies to Work conversations preserve the admitted General or agent target and create one durable followup. They no longer test an assigned agent against General model readiness.
- Retrying a native reply after admission or receipt loss recovers the same Work receipt. Completed agent tasks are acknowledged without execution after the agent is retired. Invalid cross-project work bindings are refused. Retired or deleted agents return a terminal refusal so the device can continue using its ordered mutation counter. Temporarily blocked admissions stay accepted for retry without discarding the message.

## [0.32.1] - 2026-11-01

### Changed

- Work reuses the board columns and cards. Each card opens a dedicated ticket with conversation, approvals, results and properties. Its admitted agent remains the responsible party for followups.
- Automations opens a diagram gallery and Canvas editor. Selecting Start or a step opens its inspector. Text and file ports create the actual bindings between consecutive steps. Steps remains a keyboard alternative.

### Fixed

- Native clients and the terminal see sequence approvals and results through the existing attention protocol. Retained question identities support retries after completion without repeating execution.
- Startup discovers active manual sequences in other projects. Task and schedule read failures propagate instead of hiding pending work behind an empty list.
- Work-bound agent conversations remain separate from the persistent agent conversation.

## [0.32.0] - 2026-11-01

### Breaking

- `ActionDescriptor` gains defaulted `person_only`; Rust literals must supply it. `AgentError` and `ArkError` gain admission and persistence errors; exhaustive matches must handle them. `SessionRecord` and interaction `Summary` gain defaulted work bindings.

- `TaskRecord` gains defaulted submission, conversation and execution ownership fields. `WorkItem` gains defaulted conversation and archive metadata. Rust struct literals must supply them.
- `StoreError` adds `Busy`; exhaustive Rust matches must handle it. `ark_ui::computers::kept` returns `Result<bool>` so callers must handle store errors instead of treating them as absence.

- `ApprovalRequest` gains defaulted invocation and project identity. `Invocation` gains a defaulted descriptor fingerprint. Rust literals must supply the new fields.
- Schedule execution methods are async. Await `run_schedule_now`, `run_schedule_now_with_key` and `tick_schedules`. `ControlOutcome::AutomationSubmitted` distinguishes workflow executions from agent tasks.
- Providers and session backends must certify host-controlled actions before an automation can use them. The default refuses certification. Existing ordinary chat remains supported.

- `ResourceOperationKind` adds Work, automation and webhook operations. Exhaustive Rust matches must handle the new variants.

- Manual automation admission requires a registered `ManualStart`. Use `admit_manual_automation_run`, retain the request receipt and acknowledge it. The low-level manual path refuses unregistered requests.

### Changed

- Work admission records a canonical request identity, work item, conversation and optional task in one scoped transaction. Duplicate requests recover the same receipt; conflicting payloads are rejected.
- Work edits, claims, retries and board removal validate durable records inside one transaction. Saved answers can repair their conversation without repeating model calls.
- Opening a store takes a cooperative process lock. A second current runtime cannot open the same store until the first closes it. Older binaries and direct database writers do not take this lock.

- New chat starts Work with General or an existing agent, without creating an agent. Each execution has a private conversation and context. Work groups results and approvals, preserves retry receipts, and supports scoped cancellation, resolution and archive.
- Automations combines a library, authoritative Agenda and an editor with Steps and Canvas. Definitions have immutable revisions. Canvas layouts use separate conflict checks. Up to eight sequential Agent, Approval and Result steps share typed text and file inputs.
- Manual, scheduled and authenticated webhook starts use the same execution records. Activation freezes choices and authority. Pending approvals, saved answers and result delivery recover without repeating confirmed actions. Delegated tasks inherit frozen authority and shared quotas.
- Existing schedules remain unchanged when read or saved as drafts. Explicit activation validates the source configuration, preserves policies and history, and switches the schedule to its frozen revision.
- Webhooks use signed preview and delivery on existing listeners, bounded input, replay identity, quotas and cutover checks. Local verification is displayed separately from external HTTPS configuration.

## [0.31.0] - 2026-10-31

### Fixed

- Project disclosure keeps sidebar rows stable, reverses smoothly and releases hidden controls after closing. Keyboard and reduced-motion toggles finish immediately. Chat lists no longer replay entrance animations on refresh. Project actions stay visible on touch screens.

- Let a project conversation occupy the main column with scoped lifecycle, upload ownership, title actions and keyboard focus.
- Keep an agent display title and description separate from its stable identity and behavioral instructions. External chat lists and snapshots use the same display metadata.
- Accept exact, idempotent objective/context chat turns through an optional submit request identifier.

### Breaking

- AgentSpec, AgentNode and AgentContact expose defaulted display metadata fields. Rust struct literals must supply them. Stable identities and stored conversations remain compatible.

## [0.30.0] - 2026-10-31

- Let window consumers choose a named agent directly from New chat. Atomic project-scoped creation does not overwrite an existing agent.
- Agents can choose an optional model and reasoning effort when creating a colleague. Omitted choices preserve the creating turn's resolved account and model.

### Breaking

- ResourceOperationKind adds CreateAgent. Exhaustive Rust matches must handle the new operation. Custom model resolvers must implement selection validation to offer explicit creation choices.

## [0.29.0] - 2026-10-31

### Added

- Protocol1.10 lets external clients create scratch projects and idle agents with durable mutation receipts. Agent profiles include server-rendered schedule timing. Idle agents can select an available model and reasoning effort. Older clients can ignore the optional fields.

### Fixed

- Creation retries preserve exact agent provenance and later edits. Project names are checked atomically across writers while legacy records remain readable. Applied model changes survive receipt loss and later catalog retirement.

### Breaking

- Rust `AgentRecord` and `MutationReceipt` literals need their new optional provenance/resource fields. `ConversationAgent` literals add `schedules: None` when schedule data is unavailable.

## [0.28.0] - 2026-10-30

### Added

- Native client protocol1.9 combines optional agent identities with advertised `agents.conversations`, `models.select`, `connections.authorize` and `push.native` capabilities. Existing1.x clients can ignore the added optional fields. Provider authorization remains bound to the authenticated external client and account route. Native push remains optional and operator-configured for a finite private route; this release does not open public push service.

- Agents can create persistent colleagues and start independent conversations with bounded briefs, inherited permissions and restart-safe handoffs. Chat-created agents can name their contacts.
- Project agent identities can be searched without opening their conversations. The shared search accepts application sources.

- View separate subscription usage and reset windows directly from the native status menu. Open model account settings from the same menu.

- Keep multiple model-provider accounts with isolated credentials, sessions, capacity and usage. Existing model choices retain their original account. See [Provider accounts](docs/PROVIDER_ACCOUNTS.md).

### Fixed

- Preserve independent usage buckets and omit unmeasured allowance. Changing account or connection revision starts a new vendor session.

### Breaking

- Rust `Backend` literals need the new optional `identity` field. Catalog JSON includes provider-reported subscription identity when available.

- Rust callers constructing `UsageWindow`, `CliStatus`, `LaneRecord` or `ManagedSession` literals must supply the added account, identity, bucket or revision fields. Stored legacy records use defaults.

## [0.27.4] - 2026-10-30

- Add OpenCode Go coding models through a separate key-backed provider.
- Keep simultaneous first Browser requests on one owned page.
- Keep conversation identity stable across coding, auxiliary calls and retries without changing shared providers.
- Saving a Go key reports configuration only. Public discovery does not verify subscription access.

## [0.27.3] - 2026-10-29

- View authoritative scheduled starts and actual run states in Calendar.
- Preview, install and export private data-only skill packages with digest and destination checks.

What changed for people building on ARK, per release. Not a commit log.

- Sections: `Added`, `Changed`, `Fixed`, `Breaking`. A `Breaking` entry says what an app must
  change.
- New entries go under `[Unreleased]`; a release renames it (see `docs/RELEASING.md`).

- One line per change where possible. Link to a doc instead of explaining it here.

## [0.27.2] - 2026-10-29

### Added

- Calendar JSON files and artifacts have month, week and day views, item details and visible snapshot times. Reading creates no scheduled work. See [Calendar snapshots](docs/CALENDAR.md).

- Apps can register reviewed skill packages. People can browse, install and remove them from Plugins › Skills or `/skills`. Releases use durable receipts, and removal preserves local files. See [Skill packages](docs/SKILL_PACKAGES.md).

### Changed

- View commands such as `/agents` open immediately, including while a chat is working.
- File cards use compact rows and show an honest fallback label for unknown formats.

### Fixed

- Marketplace search uses readable text on touch devices while keeping browser zoom available.
- Keep CLI completion compatible with the declared Rust 1.90 minimum.

## [0.27.1] - 2026-10-28

### Fixed

- A computer that takes only a password could not be set up: the password opened one connection, and the tunnel after it had none. Answering in a terminal now adds ARK's own key, `~/.ssh/ark_ed25519` (made once, without a passphrase), there after the password once, and checks it. Every ARK `ssh` passes that key with `-i`.

## [0.27.0] - 2026-10-28

### Added

- A Mac with Apple silicon can be set up as one of the person's computers (ADR 0052, Reach). The setup scripts use `shasum`, `ps` and `stat -f` where Linux's tools are missing.

### Breaking

- `ark_reach::Facts` has `os` (`linux` or `macos`). An app that builds a `Facts` sets it, and picks the build from `os` and `arch` together.

## [0.26.1] - 2026-10-28

### Fixed

- An app view (Plugins, Agents, Schedules, Settings) showed empty in v0.25.3 and v0.26.0: the chat kept above it for its approvals painted its background over the view. The chat now paints nothing there.

## [0.26.0] - 2026-10-27

### Breaking

- `ark_orchestrate::board::summary(boards, items)` takes the boards (was `summary(items)`). The chat's `board.add` requires `board`; an app that scripts it passes a goal.

### Changed

- Boards per goal (ADR 0083). The board leaves the fixed rail and opens beside the chat as the `board` panel, with an item opening in its place. The current project lists its boards. `board.add` needs `board` (a goal or a board id) and a new goal makes a board. `Board`, `Orchestrator::{boards, add_board, change_board, remove_board}`, `WorkItem::board`, `WorkChange::board`, `EventKind::{Board, BoardRemoved}`, window methods `board_rename` and `board_delete`. Existing items join one board named "Board" on load. The `board-item` panel and the `board` view are removed.

### Added

- Authenticated external clients on dedicated or account-bound headless listeners can opt into a fixed, content-free notification relay. Credentials, expiry and opaque tap resolution stay scoped to that device (ADR 0082).
- Headless startup resumes the existing session instead of creating another empty chat. Native window startup is unchanged.

- `ArkUi::account_pairing` lets a hosted workspace pair account-bound native clients and report
  its exact route id without granting those clients browser or generic RPC access.
- Client protocol v1.7 lists the ready models owned by an addressed runtime, binds an optional
  exact model to idempotent chat creation and changes an idle chat through a terminal mutation.
- Account-bound clients can authorize and disconnect Claude Code or Codex through each program's
  official browser flow. ARK never reads or stores the resulting provider credential.

## [0.25.3] - 2026-10-24

- Construct main, split and app conversations with one shared chat surface.
- Let app conversations supply real model and file controls in the shared composer.
- Capture file-picker destinations before opening and keep progress local to its conversation.
- Support app conversation actions in the panel tab menu.

## [0.25.2] - 2026-10-23

- Draw navigation and common controls with one original outline icon family.
- Preserve existing unsent text when appending plugin workflow requests.
- Label app plugin detail actions Open.

## [0.25.1] - 2026-10-23

### Changed

- Collapse advanced settings and secondary appearance choices. Keep header highlights inset.
- Show bundled plugin artwork and allow apps to register optional plugin setup in the marketplace. Preserve setup during catalog refreshes and clear controls when leaving Plugins.

## [0.25.0] - 2026-10-23

### Breaking

- `SessionSummary` and protocol `ChatSummary` add optional `participants` fields. Downstream
  Rust struct literals must set `participants: None` when participant history is unknown.
- HTTP-served Browser panels require `ArkBuilder::browser(true)` and Chromium on the runtime.
  There is no iframe fallback ([ADR 0052](docs/adr/0052-a-chat-runs-on-the-computer-the-person-picks.md)).
- `ContextReport` adds the serde-defaulted `memory` count. Downstream Rust struct literals
  without `..Default::default()` must initialize it. Stored reports remain readable.

### Added

- Client protocol v1.5 adds optional `ChatSummary.participants`. Missing or null means unknown;
  an empty list means known empty. Existing clients and stored records keep their compatibility.
- `ark.agentIdentity(fn)` supplies consumer-defined avatar identity keys for individual and
  group views. Consumers provide face assets; Core falls back to initials.
- Project memory stores reviewed corrections in the existing project store. Shared `/memory`
  commands review, replace and forget lessons; active memory is recalled under the context
  budget. Agents may suggest pending corrections through the approval gate ([Memory](docs/MEMORY.md)).
- `/context next message` previews task-specific recall without calling a model.
- Client protocol v1.4 adds account-bound runtime pairing and an optional stable route id.
  `ClientListener` exposes only typed phone routes against the same live `Host`; scoped phone
  credentials cannot authenticate the page, generic RPC, browser carrier or screen controls.
- Client protocol v1.3 adds `results.download` so native clients can list and fetch real project
  result files from a conversation. Downloads are chat-project scoped and capped at 50 MiB.
- Client protocol v1.2 adds `chat.create.idempotent` and an optional `requestId` so native clients
  can retry chat creation without creating a duplicate. Older v1 clients keep their prior behavior.
- `ark.projectSection` places an app's rows inside the current unfolded project, before chats,
  with cleanup before replacement ([ADR 0077](docs/adr/0077-an-app-can-add-rows-inside-the-current-project.md)).
- `ArkUi::start_hidden(true)` creates the window hidden for a launch nobody asked to see (a login
  item). The Dock icon, the menu bar item or opening the app again shows it.
- `ark.chatView(el, { submit, placeholder })` draws an app's conversation with the chat's own
  turns, work blocks, prose and composer, so it reads exactly as a chat. ARK Desktop's agent pane
  is the first user ([ADR 0076](docs/adr/0076-an-apps-conversation-uses-the-chats-own-view.md)).
- `ark.chatView` behaves as the chat too: turns take `streaming` (text being written) and
  `approvals` (questions answered in place), `call(key, id)` opens tool rows, and `stop` with
  `setComposer({ running })` gives the chat's Stop. `ark.approvals()` lists waiting questions.
  The host sends an agent's streamed text as `orch_text` (live only), `task` returns the task's
  `feed`, and `task_call {task, call}` returns one call's detail (ADR 0076).
- On macOS the window's File menu has New Chat (⌘N) and Commands… (⌘K), so both work while the
  Browser panel's view has the keyboard ([ADR 0044](docs/adr/0044-the-browser-panel-is-a-view-of-its-own-in-the-window.md)).
- The shared composer accepts reviewed voice dictation through an optional transcription
  provider at the chosen computer. The optional `ark-transcribe` crate runs Whisper locally
  ([ADR 0070](docs/adr/0070-dictation-is-client-capture-and-an-injected-transcriber.md)).
- `.ifc` opens as a read-only model: STEP header check, a 2 MiB limit before any snapshot copy,
  and read-only Source (file reads carry `source_available` and `read_only`). Consumers parse
  and draw it ([ADR 0071](docs/adr/0071-advanced-files-use-one-viewer-seam.md)).
- `api.confirm(label)` for file viewers: one local opening choice beside Cancel, no saved grant.
- `ArkUi::wasm_worker_asset(path, bytes)`: over HTTP (`--serve`), only that exact worker entry may
  compile WebAssembly, with `connect-src 'none'`. Other assets keep their policy and JavaScript
  eval stays forbidden. A native window keeps the app's own CSP.

### Changed

- Navigation uses smaller icons and spacing. Primary controls have 40px targets, and the
  shared icon family matches iPhone. Composer controls are grouped.
- Sidebar marks Working and Needs you, preserves keyboard focus on background updates, and
  keeps pending decisions visible through detached-window reconnects. File cards have larger
  targets and accessible open actions that remain correct after Restore.
- `ArkUi::accent` sets the accent of ARK's light palette and a lighter mix of it in the dark one;
  the classic palettes and a consumer's styles keep their own accents. Text on the accent
  (primary buttons) is chosen to reach 4.5:1 in every palette.
- A process start whose program is missing and installable asks Install first, then the start
  once ([ADR 0041](docs/adr/0041-project-processes-asked-seen-and-stopped.md)).
- While a file view has nothing to show yet, its opening state, choice or error sits in the
  middle of the pane instead of at the bottom edge.
- Code runs have a shared active-run limit and finite waiting queue. Each project runs one
  program at a time. CPU throttling stays off ([ADR 0072](docs/adr/0072-code-runs-have-bounded-admission-and-owned-cleanup.md)).
- The default agent instructions reserve state updates for ongoing or later work, avoiding
  a separate bookkeeping step just to repeat a completed result.
- Test builds use an unoptimized Cargo profile for faster feedback. Development and release
  builds keep their existing optimization settings.

### Fixed

- A recovered first event-stream connection reloads current work and approval state before reconnecting.
- Chat avatar initials use Unicode graphemes when supported, with a code-point fallback.
- File discovery hides Office lock files that begin with `~$`. Explicit file paths still work.
- Windows sharing and lock errors keep their original diagnostic and explain how to release the file.
- The data-analysis skill reads UTF-8 CSV with or without a BOM and writes Excel CSV with a BOM.
- HTTP-served Browser panels render on the chat's computer, including process pages opened
  through `--connect` or a loopback tunnel. They require Chromium there and show its error
  with Try again. The native app's local Browser view is unchanged (ADR 0052).
- A file upload adds its filename to the originating chat's saved draft, even after switching
  projects or closing a split pane. It preserves the current draft, focus and selection.
- A failed install of a program a process needs keeps its reason (exit code, end of its output)
  and a later start says it instead of asking to install again.
- The Files tab closes with its project, as the Browser tab does.
- A project panel's focus (Terminal, Changes) reaches the chat the window shows.
- The Plugins page keeps a gutter from the sidebar; its Connect buttons and search box fit.
- A text or CSV file saved in Windows-1252 keeps its accents when ARK edits it, and a CSV keeps
  its UTF-8 byte order mark.
- Plugins lists the Computer again with Turn on and Turn off ([ADR 0045](docs/adr/0045-a-capability-the-person-turns-on-mid-task.md)).
- At 760 px and below, what opens in the side pane shows (it was 0 wide) and closing it brings the
  chat back.
- A Browser tab closes when the window moves to another project, and the agent there is no longer
  told about the other project's page.
- The sign-in callback waits for the browser's whole request and is not held up by a connection
  the browser opened and never used. A window that loads its state while a question is asked no
  longer misses the question.
- Run native notification page setup only in the app's own main page. Detached windows and
  remote pages no longer make an automatic native permission query they cannot use.
- Settings › Devices no longer asks for a browser session in native windows. A failed or
  malformed session reply keeps the section, without a pairing code.
- Keep each chat's draft separate when changing chats or promoting a split pane. A new chat
  starts empty.
- Stop accepting dictation audio at the exact eight-minute limit, matching the page and speech
  provider, instead of accepting extra audio that would fail only after upload.
- Whisper and GGML no longer write model load and timing lines to the app's stderr. Speech
  errors still return through the normal result path.
- Code runs retain cleanup ownership after cancellation, stop ordinary background children
  on completion, and keep Restore copies outside the child's writable scratch. File capture
  enforces byte limits on opened files and compares contents with bounded buffers.
- Codex model and effort discovery no longer waits for optional usage-limit telemetry.
  Required model validation keeps its existing deadline; ordinary sessions still collect usage.
- The default approval instructions tell models to propose permitted actions through the
  existing approval gate instead of ending with a text-only permission request.
- Codex host-model sessions disable unused native commands, connectors and configured MCP
  servers without changing user settings. Unsupported isolation uses the existing isolated
  execution fallback; model discovery remains available.
- Benchmarks preserve managed-session cache writes, mark unavailable request metrics and
  reject managed recording, replay and fault injection that cannot intercept those calls.

## [0.24.0] - 2026-10-15

### Added

- Live file-viewer registration for maps and 3D models, with cancellable, route-bound immutable
  snapshots, bounded chunks and selection, and editable GeoJSON source (ADR 0071).
- Explicit trusted-frame asset registration for consumer renderers. Ordinary pages still
  refuse embedding.
- Interrupted map/model tabs restore one Retry after a page reload. The bookmark holds no
  file content or permission and is discarded on a different runtime, project or chat.

### Breaking

- `ark_files::Kind` adds `Map` and `Model`. Exhaustive matches must handle both. Map source is
  text; model descriptors are read-only.

### Changed

- Plugins is a global fixed-rail destination. Reviewed provider integrations are available by
  default and connect directly, without a separate local Add choice. Settings no longer duplicates
  them under Connections.

### Fixed

- Selecting an open chat no longer moves its tab to the end of the tab list.
- A failed plugin catalog request now shows a useful account state instead of an empty catalog.
- An empty chat assigned to another computer now uses that computer's subscriptions, API keys
  and Ollama catalog before its first message. Its chosen model is kept, setup runs there, and
  slash completion omits commands that cannot run for the remote chat.

## [0.23.6] - 2026-10-14

### Fixed

- A verified native update can now restart ARK from its notice. ARK first gives active work time
  to stop safely, then relaunches the installed app. Update failures and readiness are written to
  the normal application log.
- The Chat control in the fixed rail always opens the conversation instead of reopening the last
  project view.

## [0.23.5] - 2026-10-14

### Fixed

- Native macOS updates now confirm that the enclosing app location is writable before checking or
  downloading. An app opened from a read-only disk image stays unchanged and can be copied to
  Applications first.

## [0.23.4] - 2026-10-14

### Fixed

- The workspace restores one full-height chat when it finds an older incomplete spatial layout.
  The chat transcript scrolls in that surface again. The fixed rail has a distinct surface,
  workspace views live there, and Account and settings use the profile control at its bottom.

## [0.23.3] - 2026-10-14

### Fixed

- The release lockfile now records the same workspace version as the manifests. v0.23.2 remains
  tagged but is superseded by this reproducible release.

## [0.23.2] - 2026-10-14

### Added

- Native consumers can opt into a separate signed page update channel. It verifies exact native
  compatibility, monotonic sequence and every declared asset, then supports staged apply,
  page-only reload and automatic rollback without restarting the runtime.

- Settings › Plugins records a person's marketplace choices separately from account connection,
  account activation and per-action approval. Its provider-neutral catalog contract is documented
  in [ADR 0069](docs/adr/0069-plugins-are-reviewed-capabilities-from-independent-providers.md).

### Changed

- Open chat tabs can be dragged onto a pane edge to make nested horizontal or vertical layouts.
  Up to four visible chats keep independent live state, dividers resize with a pointer or keyboard,
  tabs reorder by drag, and the layout restores after a reload. In a native app, dropping a tab
  beyond the window opens that chat in a full ARK window with its own tabs, layout and Browser
  panel, without changing the original window's foreground (ADR 0068).

## [0.23.1] - 2026-10-14

### Fixed

- Open chat tabs and project view selectors share one top rail. The fixed destination rail no
  longer draws a detached partial divider.
- Chat tabs and Terminal, Browser, Files and artifact tabs share one compact size, spacing and
  active-state treatment. Split panes no longer repeat the selected chat title inside the pane.
  Side panes no longer collapse to zero width in WebKit.

## [0.23.0] - 2026-10-13

### Added

- Native consumers can opt into a compact menu-bar chat presentation that preserves the current
  page, conversation, runtime location and full-window frame.
- The Computer can remember only the foreground app for an ambient window, then read that app's
  window name and identifier through a separate approval without reading its contents or controls.

## [0.22.2] - 2026-10-13

### Fixed

- Projects keep their independent expanded state when another project becomes current. Any number
  of projects can remain expanded in the sidebar.

## [0.22.1] - 2026-10-13

### Changed

- Chat tabs now use the same compact visual model as artifact tabs. Split view hides the
  project view selector until split closes, and the composer controls share one baseline.

### Fixed

- Project New chat actions use a contained hover surface, and the destination rail uses familiar
  Home and Schedule symbols instead of abstract workspace glyphs.
- Chat search renders result timestamps instead of failing on an unavailable formatter.

## [0.22.0] - 2026-10-12

### Added

- Each chat remembers Plan, Manual or Auto execution mode. Plan cannot mutate state. Auto skips
  prompts only for explicitly classified, project-bound actions. `Shift+Tab` cycles the choice.
- A window can keep several chats in tabs and show two chats from the same project and computer
  side by side. Each pane keeps its own draft, scroll, model, mode, approvals and running work.
- Settings > Connections can browse the first curated built-in connection catalog without
  signing in or activating anything until Connect is chosen.
- OpenAI `gpt-5` and newer API models can generate a PNG through an approval-gated native action.
  The image is validated, saved as a project file, shown in its chat file card and opened in the
  existing image view beside the conversation (ADR 0066).

## [0.20.3] - 2026-10-12

### Added

- Spreadsheet files render embedded XLSX and XLSM charts beside the cell grid. Documents expose
  base line, paragraph and character spacing plus custom section margins, with a live page preview.
- Required app entry modules can register their complete import graph before the workspace starts.
- Search finds chats across projects without replacing the command palette.

### Fixed

- Release checks use available parallelism for builds and normal tests, serialize WebKit tests, reuse a stable fresh-checkout cache, install the locked browser-test dependency, and reject stale release metadata before the expensive gate.
- The destination rail divider begins below native titlebars. Light and dark modes retain their
  own palette choices, and Settings omits built-in capabilities that need no action.

## [0.20.2] - 2026-10-12

### Added
- A fixed Home and Schedules rail keeps project navigation available when the sidebar closes and
  becomes a bottom bar in compact windows. Home restores Chat, Agents or Board; Schedules shows
  every schedule in the project with complete loading, empty, offline and recovery states.

### Changed
- Development asset mode reloads browser pages when shared or app-specific interface files
  change on disk.

## [0.20.1] - 2026-10-11

### Added
- Project rows reveal a direct New chat button, so a person can start a chat in the project they
  are pointing at.

### Fixed
- Closing the sidebar now removes its full width instead of leaving a narrow strip.
- An identical failed read or observation runs at most twice per turn. Later attempts return
  immediately until a successful change may have repaired the dependency.

## [0.20.0] - 2026-10-11

### Changed
- Apps can offer Grok as an agent program through the project runtime. Grok keeps its own login
  in an isolated profile, and its file changes and commands still ask through ARK.
- A chatless project Terminal now opens in the existing Terminal pane. The duplicate project
  action and main-column Terminal view were removed.

## [0.19.1] - 2026-10-10

### Fixed
- Swift protocol generation now emits stable formatting and exactly one final newline, so a clean
  release checkout reproduces the checked-in client contract byte for byte.
- Program sign-in terminals now serialize typed input and show write failures inline. Fast typing
  can no longer send Return before the preceding text.

## [0.19.0] - 2026-10-10

### Added
- ADR 0060: a project Terminal can open in the shared web client without creating, selecting or
  reading a chat. A host-issued project route binds its project and computer, and one-shot
  sequenced writes fail closed.
- External client protocol v1.1 adds an authoritative project list, computer capabilities and
  device-bound Terminal open, read, write, resize, end and event payloads. Checked-in JSON Schema,
  golden fixtures and generated Swift share the Rust wire types.

### Changed
- Linked runtimes advertise project Terminal support. An unsupported, unavailable or revoked
  computer is refused before a project copy or shell starts, with no local fallback.
- Native Terminal input is bounded and ordered outside the durable chat mutation queue. Output is
  cursor-based, gap-aware, memory-only and filtered to the paired device that opened its route.

## [0.18.3] - 2026-10-09

### Added
- Native consumers can give their own release version to the page asset URL, so consumer-only
  interface changes cannot reuse files cached under an older app release.

## [0.18.2] - 2026-10-09

### Added
- Appearance settings now show mode, palette and macOS window-material previews before a person
  applies them.

### Fixed
- Native consumers load the web interface from an ARK-versioned asset path, so an update cannot
  reuse stale WebKit modules and hide new settings.

## [0.18.1] - 2026-10-09

### Added
- `ark.ready()` lets an app wait for the first applied chat resource location before its first
  project call.

### Fixed
- App summary listeners now run after the new summary is applied. App views no longer cache a
  missing resource location when they load beside the first host handshake.

## [0.18.0] - 2026-10-09

### Breaking
- `ark_computer::Element` literals add `identifier`, `description`, `focused` and `frame`;
  `Look` literals add `window_identifier`.
- `ark_tools::ActionOutput` and `ark_core::Invocation` literals add `effect: None`. Use
  `ActionOutput::json` where possible.
- `computer.type` no longer accepts or presses `submit`. Native messages use
  `computer.draft`, `computer.send` and `computer.cancel`.

### Added
- ADR 0056: native message sends prove the exact conversation, staged draft and new outgoing
  message. A durable global safety record blocks retries and other mutations when a draft or
  submission still needs attention.
- Computer activity has sequenced phases and target frames. The native window can show where
  ARK is acting, with Stop and Check again available in the window and menu.
- Trusted external effects can be confirmed or unconfirmed independently of model-visible tool
  output. An unresolved effect replaces an optimistic final answer before it is kept or shown.

### Changed
- Computer brings the approved app to the front and revalidates the conversation inside the
  dispatch lock immediately before posting Return. Stop, release and send share that lock.
- Project processes refuse common direct desktop automation commands and point the agent to
  Computer. This is a usability guard, not a sandbox boundary.

## [0.17.0] - 2026-10-09

### Breaking
- `ark_model::Backend` has `model_options`: a literal needs `model_options: vec![]`.

### Added
- ADR 0054: native apps can opt in to Tauri's signed background updater, with state exposed
  only to the app's own page and no forced restart.
- ADR 0055: Claude Code and Codex model specs can name effort as `model@effort`. Codex models
  and their supported efforts come from the signed-in CLI instead of a static Default entry.
- Settings › Appearance has Monokai, Dracula, GitHub and Xcode palettes for the shared UI,
  editor, charts and terminal.

## [0.16.0] - 2026-10-08

### Breaking
- ADR 0052 resource locality: `ArkUi::handler` is replaced by `project_handler` and
  `window_handler`. A project handler receives the project from the resource reference. A
  window handler has no project context and never follows a remote chat.

### Added
- ADR 0052 resource locality: `ResourceLocation` and `ResourceRef` bind Terminal, Files,
  editors, spreadsheets, documents, processes, artifacts, invocations, project panels and the
  Browser to the runtime, project replica and chat that opened them. The `resource` and
  `chat_resource` protocol validates that identity and refuses unknown routes instead of
  falling back to the window's computer.
- A Browser opened for a chat on another runtime is a rendered, interactive Chromium page on
  that runtime, with resize, pointer, wheel, keyboard, navigation, popup and reconnect state.
- Project terminals have a generation and bounded cursor replay. Two chats on one project
  replica can observe the same terminal and processes through their own resource references.

### Changed
- Project transfer parts resume by byte offset. Apply and settle receipts are bound to a
  monotonic replica epoch, reconciliations serialize per replica, and completed archives
  publish atomically with the exact packed-content manifest. A Bring interrupted after local
  apply resumes only while that content is still present; later edits become an ordinary
  conflict. `Bring to this Mac` remains the only reconciliation action.

## [0.15.0] - 2026-10-08

### Breaking
- `ark_interact::Effect` has `Open(session)`: a `match` on it needs an arm for it (or `_`).
- `ark_model::Backend` has `step`: a literal needs `step: None`.
- `When` has `date`, `cron` and `tz`: struct literals add them or `..Default::default()`.
  `EventKind::ScheduleChanged` is new: an exhaustive `match` adds it. `ScheduleRecord`,
  `TaskRecord` and `TaskSpec` have new fields (see Added) for struct literals; stored records
  read with defaults.

### Added
- ADR 0051: each conversation turn reads the project folder's `AGENTS.md` as the project's
  rules (sections within 1,500 tokens, the rest named, subfolders with their own listed).
  `ArkBuilder::project_instructions(names)` names other files, or none to turn it off;
  `rules::project_instructions` (sections chosen by the task) and `RuleSelection::with_project`
  are new.
- ADR 0052: a chat runs on the computer the person picks. A runtime holds chats for another
  through calls that name the chat (`chat_new`, `chat_send`, `chat_read`, `chat_approve`,
  `chat_model`, …) and never move its own windows; the other keeps a record per chat
  (`ark_interact::held`), passes the window's calls there, and numbers that computer's events
  into its own stream, a question's id becoming `<runtime id>:<id>`. `new_session {place}`,
  `sessions` rows with `place`, `places`, `/chats` and `/resume` of a held chat
  (`Effect::Open`). `Links::chat`, `chat_events`, `add`, `remove`, `state`, `runtime_id`.
- ADR 0052: the window's place chip beside the model in an empty chat, the line above the
  composer ("3 files changed on vps · Bring to this Mac", a choice per file changed on both
  sides, "vps is not answering · Try again"), marks in the sidebar and the header, and
  Settings › Computers: a host from `~/.ssh/config`, `user@host`, or an address and a code.
- ADR 0052: `ArkUi::computers(ComputerSetup { contract, build, secrets, ssh_config })` lets the
  person add computers over SSH (setup, a tunnel kept up, a link); `ArkUi::keep_computer` moves
  a server an app kept before. `ark_ui::ark_reach` re-exports the crate for the contract.
- ADR 0052: who answers on a computer is that computer's: the model menu lists its models;
  Install and Sign in run the program's own step there in a terminal sheet (`place_setup`,
  `Cli::install_line`, `Cli::sign_in_args`, catalog `Backend::step`); a key goes there only
  when asked (`place_key`, `ApiKeys::saved_key`) and is forgotten when the computer is removed.
- `scripts/linux-build.sh PACKAGE BIN`: a program's Linux build for a server (Debian 11).
- Examples: the writer serves on a computer with its own contract (`--version`,
  `--revoke-token`, `WRITER_SERVER_BUILD`).
- ADR 0052 step 2: `ark_ui::copy`, a project's copy on another computer. `select` (a git
  folder's `ls-files`, else all but build folders), a `Manifest` per copy (a `copy_manifest`
  record), `changes` against it, `plan_send` (never a file the other side changed), `pack` (a
  `tar` stream), `apply` and `apply_first` (refuse paths and links out of the folder, never write
  through a link, drop setuid and setgid, keep a version before each replaced file), and
  `both_changed`. `Engine::keep_before` keeps a project file as a version before (ADR 0034);
  `restore_file` uses it.
- Window: code in the file editor is coloured from the theme (keywords, strings, numbers,
  literals, comments) for 12 language families. Other files keep the plain editor.
- ADR 0052 step 0: `ArkUi::serve("unix:/path/to.sock")` serves on a Unix socket, with saved
  tokens only. The socket is 0600; its folder is made 0700, or refused when others can write to
  it. A socket left by a stopped process is replaced; a live one stops the second server
  ("already serving"). The file is removed when serving stops.
- `remote::Client::new("unix:/path/to.sock", token)` reaches a runtime on a Unix socket, for
  calls and events; errors name the socket as they name an address.
- `ark_os::fs::private_dir`: a folder only its owner can change (Unix 0700, owner checked).
- ADR 0052 step 3: new crate `ark-reach` sets up a computer over the system `ssh`. It covers
  `hosts` from `~/.ssh/config` (through `Include`, resolved by `ssh -G`), a checked `Target`,
  one `Session` per setup (connect, look, install by SHA-256, start as a `systemd --user`
  service or in the background, pair), `remove`, and a `Tunnel` between Unix sockets that
  comes back after a drop. The app describes its program with a `ServeContract`. Container
  tests run with `ARK_TEST_SSH=1`.
- Scheduled work (ADR 0053, [`ORCHESTRATION.md`](docs/ORCHESTRATION.md#schedules)):
  `When::{date, cron, tz}` (one run on a date, five-field calendars, the person's IANA zone
  with daylight saving), `Orchestrator::{schedule_with, pause_schedule, resume_schedule,
  change_schedule, run_schedule_now, schedule_runs, schedule_record, schedule_state,
  chat_tools_in_zone}`, `ScheduleChange`, `ScheduleState`, `IfMissed`; schedule policies
  `if_missed`, `overlap`, `retries`; a schedule pauses itself after 3 failed runs in a row and
  keeps its newest 50 runs. `TaskSpec::retry_after` and `TaskRecord::{slot, retry_delay_ms,
  retry_at_ms}`. `agents.schedule` takes `schedule` (change, `resume`, `run_now`), `date`, `cron`,
  `tz`, `if_missed`, `overlap`, and no `to` (the schedule gets its own agent, ended by
  `Orchestrator::stop_schedule` when nothing else uses it); its description says today's date. `agents.unschedule` takes `pause`.
- `ark_interact::orchestration::{schedules, schedule_view, schedule_runs}`,
  `Control::{PauseSchedule, ResumeSchedule, RunSchedule}`, `/schedules run|pause|resume|stop`,
  `Interaction::set_zone`, `Siblings::set_zone`.
- The window: a line per schedule of the open chat above the composer, and the schedule in the
  side pane (runs, results, files, Run now, Pause or Resume, Stop). Page methods `schedules`,
  `schedule`, `schedule_run`, `schedule_pause`, `schedule_resume`; `hello` takes `tz`.

### Changed
- ADR 0051: a project folder with an `AGENTS.md` changes every conversation turn's first
  message (its rules block). Apps that do not want it call `.project_instructions(Vec::<String>::new())`.
- The rules activity line reads "Following N rules (M more not shown)" and names the file or
  set the rules come from.
- ADR 0051: a turn whose model restates its full answer beside a second check of the files it
  changed ends on that answer; the check does not run.
- HTTPS uses rustls instead of the system's OpenSSL (`reqwest` without default features),
  with the system's certificates and Mozilla's built in. A Linux build needs only glibc, and a
  server without CA certificates still reaches HTTPS sites (ADR 0052).
- `agents.schedule` asks each time (`ask_each_time`): no "always" answer covers making or
  changing standing work. Its approval shows when and, in full, what each run is handed. Its
  larger schema costs a chat that orchestrates about 200 input tokens a turn: the simulated
  `board` workload goes from 14,899 to 16,075 tokens (+7.9%, success unchanged);
  `bench/baseline.json` regenerated.
- A task tries again only after a failure that may pass: out of credit, a missing project or
  action fail at once. A wait of 10 s or more to try again is kept on the task (`retry_at_ms`)
  and shown as `waiting_on: "trying again at …"`.

### Fixed
- A task's second attempt repeated the state-changing calls its failed first attempt made; it
  now continues it (`done_before`, its own calls only).
- A crash between starting a scheduled run and saving its schedule ran that time twice; a timer
  tick could undo a stop or change made while it ran; intervals drifted by up to a tick per run.

## [0.14.0] - 2026-10-07

### Breaking
- ADR 0049: `HarnessEvent::TextWithdrawn` is a new event; an exhaustive `match` adds it.
- ADR 0050: `Settings::context_budget` is `Option<u32>` (`None`: sized from each agent's model).
  `ark_model::Endpoint` has `context_window` (struct literals add `context_window: None`, or
  use `Endpoint::new(..).context_window(n)`). `ProviderError::Refused` and
  `AgentError::UnusableReply` are new variants, and `HarnessEvent::Retry` has `repair`: an
  exhaustive `match` adds them or `..`. `Unfinished::carry` takes the request budget.
  `Turn::{goal, ran_out}`, `HarnessOutcome::ran_out`, `Invocation::narration`,
  `ContextReport::ledger` and `Unfinished::{lines, goal, error, stopped}` are new fields for
  struct literals.
- New fields for ADR 0048: `Invocation::{work, pid_start}`, `session::Turn::pid_start`,
  `TaskSpec::work`, `TaskRecord::{work, pid_start}`, `ApprovalRequest::cut_short`,
  `RetryPolicy::offline`, `RunCtx::{work, continues}`, `TranscriptTurn::{interrupted, resume}`.
  Struct literals add them (`None`, `false`, `Duration::ZERO`, `Vec::new()`). `HarnessEvent`
  has `Interrupted`, and `HarnessOutcome` has `interrupted`: an exhaustive `match` adds an
  arm, a literal adds the field.
- `TranscriptTurn::unfinished` is now the whole sentence to show ("Interrupted before it
  finished.", "Did not finish: <error>"); a front-end that added "Did not finish: " drops it.
- `ark_model::session::Delta` has a `tools` field (every tool available now, for a backend that
  shapes its reply by them). Code that builds a `Delta` with a struct literal adds
  `tools: Vec::new()` or `..Default::default()`.

### Added
- `ark-os` (ADR 0022): what differs between operating systems, behind one API. Folders
  (`dirs::home`, `app_home`, `documents`), finding programs with `PATHEXT` and installers'
  folders (`find::program`, `find::app`), starting any program in its own group with no
  console window and stopping it with everything it started (`process::command`, `Tree`),
  opening links and files without a shell (`open::open`), `fs::replace` and `write_atomic`
  that retry while another program holds the file, `fs::name_problem`, `time::local_offset`,
  `shell::interactive`. Re-exported as `ark_sdk::prelude::ark_os`.
- The page tests run in Chromium too (`ARK_UI_BROWSER=chromium`), the engine of Windows' WebView2.
- The window reads the local way: Ctrl in shortcuts and their labels on Windows and Linux
  (`web/js/keys.js`, `data-os` on the app); the room for the Mac window buttons only on
  macOS. In the desktop window, no reload or print keys and no browser menu except on text.
- The desktop window: a second launch brings the open window forward (one runtime per store),
  and a window larger than the screen is fitted to it and centered.
- `ark_os::process::login_path` (a windowed app gets the terminal's `PATH` on macOS and Linux)
  and `attach_console` (on Windows, a windowed app started from a terminal prints there).
- `ark_connect::secrets::Keychain::lasting()`: whether saved secrets outlive a restart here.
- An agent never loses its task (ADR 0050). The first message of a turn (the task, the goal it
  continues, the carry-over) is pinned in the working set and never dropped; dropped steps leave
  a ledger, one line per call (action, file or query, result, `inv:`) and the model's last note.
  `WorkingSet::pin`, `ledger_tokens`; `ContextReport::ledger` ("Earlier steps").
- A turn after an unfinished one works on that one's goal with the new message added
  (`session::Goal`, `Turn::goal`, `Session::goal_for`, `begin_turn_with_goal`,
  `Harness::goal`): "continue" never becomes the goal, and a chain of any length keeps its first
  request and every later instruction. Rules, skills, preloaded tools and the trivial class read
  the goal. Messages sent while a turn runs stay in the working state and are stored at once
  (`Session::steered_now`), and kept when the turn fails.
- A turn that reached its step limit (`HarnessOutcome::ran_out`, `Turn::ran_out`) keeps its
  answer and is continued like an unfinished one: the next turn keeps its goal and does not make
  its changes again.
- The next turn after a stopped one is told why it stopped and the model's last note, kept on
  each call (`Invocation::narration`, `Engine::narrating`); it looks back over up to 20 stopped
  turns, read from the store.
- `Provider::context_window` (and `SessionBackend::context_window`): Claude models 200k, Codex
  272k, OpenAI by family, an endpoint when it declares one (`Endpoint::context_window`). Every
  wrapper passes it on. `budget::budget_for`, `Harness::request_budget`, `budget_or_auto`.
- A chat turn keeps its progress and continues where it stopped (ADR 0048). Its calls name the
  turn (`Engine::for_work`, `Invocation::work`); its trace is saved as it runs; a stopped turn
  shows each call done, failed, cut short or not run, "Interrupted before it finished." and,
  on the chat's last turn, one Continue. The next turn, whatever the person says, is told what
  the stopped turn did (`Session::unfinished`, `Unfinished::carry`), gets its changes as
  `done_before`, asks again about a change cut short (`Harness::cut_short`), and takes up a
  hand-off still under way (`Orchestrator::take_up`, `Adapter::continued`).
- `ark_runtime::process::{own_start, start_of, writer_alive}`: a record's writer is its pid and
  its process start, so a pid reused after a reboot is not taken for it.
- `ARK_MODEL_OFFLINE_S` (default 60): a model that cannot be reached is waited for that long
  (`RetryPolicy::should_retry_for`, `ProviderError::is_unreachable`).

### Changed
- The request budget is sized from the reasoning model's window: a quarter of it, 6,000 to
  48,000, at most half. A vendor session's window is its rotation limit (64k), so a Claude or
  Codex subscription lane gets 16,000. Unknown windows keep 6,000. `ARK_CTX_BUDGET` and
  `.context_budget(n)` still set it.
- A reply the model wrote that cannot be used (arguments that do not parse, a reply that is not
  structured) is not sent again unchanged: the model is told what was wrong and sends it again,
  at most 2 times in a row and 4 in a turn (`Retry { repair: true }`, "Redoing its last step").
  After that the turn fails with `AgentError::UnusableReply`, which both front-ends word as "The
  model's reply could not be used." A refused reply schema is `ProviderError::Refused`, retried
  as before.
- The model's note with its tool calls is kept in its round for the ledger and on each call
  (`Invocation::narration`), but not sent while the round is shown: live on qwen3:4b, sending it
  made the model keep calling tools after it had its answer.
- `code.run` says it is contained and points a project's commands to `process.start`;
  `process.start` says it runs tests and builds with the person's own programs.
  `Adapter::summary` (default none) puts a few words beside an adapter's actions in the tool
  index; `process` and `code` have one.
- A turn's goal says to do what the person's newest message asks when it asks for something
  else (after a Stop or the step limit, a new request is not folded into the old task). The
  follow-ups it shows shrink with the budget.
- The working state's `GOAL:` line is clipped to 300 characters (the full task is in the first
  message). Evidence lists an object's keys sorted.
- A stop by the app (SIGTERM, quit) leaves the chat's turn interrupted, not cancelled, and
  ends it with `HarnessEvent::Interrupted` (amends ADR 0038).
- `ARK_MODEL_RETRIES` defaults to 4 (was 2).
- Codex gets a reply schema built from the tools of the call (ADR 0049): each tool is a closed
  variant whose `arguments` is the tool's own schema in OpenAI's strict form, so arguments
  arrive as an object the grammar checked, not as JSON written inside a string. What strict mode
  cannot express travels as JSON in a string for that part only; nothing is repaired. A schema
  Codex refuses switches that model to the older string form and the call is retried.
  `ark_model::cli::codex_reply_schema`, `strict_problems`.
- A model call that fails with a temporary error is retried even after some of its text was
  shown. That text is withdrawn first (a new event, `HarnessEvent::TextWithdrawn`) and the retry streams its
  own: the window takes it back, the turn record drops it, text mode ends the line. Before, any
  shown text made the failure end the turn.
- `files.edit` describes each of its edits as a closed shape, and `files.write` the cells of a
  row.

### Fixed
- Windows: Claude Code, Codex, `npx` and tools are found (`PATHEXT`, npm's `.cmd`
  launchers run their target directly, not through `cmd.exe`); a cancelled call stops what it
  started; Connect's sign-in link opens whole; schedules run at local time; a live process
  counts as alive; data folders no longer depend on `HOME`.
- Every program ARK starts (vendor CLIs, MCP servers, the browser) runs in its own process
  group, so a cancelled call or a closed browser stops its children too, on macOS as well.
- Files ARK creates must have a name every system accepts (no `:`, `?`, `CON`, ...).
- A fresh browser starts in a new profile folder each time.
- Text files keep how they are stored when the agent or the person edits them: CRLF lines stay
  CRLF, UTF-16 stays UTF-16 (and now reads as text). Skills saved with CRLF read cleanly.
- Paths ARK shows or compares no longer carry Windows' `\\?\` prefix.
- An agent on Codex no longer forgets its task part of the way through: the task left the
  working set after two file reads, and a vendor session that rotated started without it. A
  follow-up "continue" no longer becomes the goal (ADR 0050).
- After a crash and a reboot, a reused pid no longer keeps a dead turn, call or task "running";
  the next turn no longer overwrites the stopped one.
- A chat whose first turn was cut short is listed (with its title) as soon as the store opens.
- A turn stored in full just before the process stopped is no longer shown unfinished.
- `Store::put_blob` flushes the bytes and the folder before naming an object, and rewrites an
  object of the wrong size.
- An agent on Codex no longer stops with "arguments for files.edit are not JSON" on a long edit
  (an unescaped quote in JSON inside a string).
- Two Codex models running `codex exec` at once in one process no longer write and delete the
  same schema file.
- A vendor session that failed is discarded (its files removed unless kept), not left behind.

## [0.13.0] - 2026-10-07

### Breaking
- `ark_orchestrate::TaskRecord` has `decisions` and `ark_orchestrate::Usage` has
  `cost_micro_usd` and `asked` (ADR 0043 step 2): code that builds either with a struct
  literal adds the fields (`decisions: Vec::new()`, `..Default::default()` for `Usage`). The
  next tag is 0.13.0.
- `ark_connect::State` has a new variant, `Off` (the Computer while the person has not turned
  it on): an exhaustive `match` adds an arm. `ark_interact::capabilities::Parts` has a
  `computer` field; build it with `Parts::of`.

### Added
- The Computer is a capability the person turns on (ADR 0045). Off, a turn carries one line
  saying the agent can ask for it, and no computer schema. An agent that needs an app calls
  `acquire_capability`; the person sees "Allow ARK to use the apps on this computer" with Allow and Not now;
  Allow asks for macOS's permission, turns it on for good (the store's `computer.json`) and the
  tools join the running turn. Settings › Capabilities and `/connect computer`,
  `/disconnect computer` turn it on and off; off takes the screen back at once.
  `ComputerService::switched`, `is_on`, `set_on`; `ark_computer::TurnOn`,
  `names_the_computer`; `PerAgent::acquisition`; `AcquisitionProvider::asks_a_person`;
  `Ark::acquisition_for`; `State::Off` in the capability list; the page's `capability_turn`.
- The Browser panel shows any page in the window (ADR 0044): it is a webview of its own over the
  pane, so pages that refuse frames (`X-Frame-Options`, `frame-ancestors`: most sites, and dev
  servers with security headers) show instead of a white panel. It gets no IPC and never loads
  the app's own page, and steps aside while ARK's menus, palette or dialogs cover it; an app's
  own overlays carry `data-ark-overlay`. In a plain browser the panel stays a frame and says
  when a page refuses (`frame_check`). `ark-ui` now needs Tauri's `unstable` feature (`~2.12`).
- `ark_tools::web::public_client()`: a client that only connects to public addresses.
- An agent's browser opens the pages a running process of its project serves itself (a dev
  server it started), in the fresh browser; a page an action lands on is checked too (ADR 0046).
  `Processes::serving`, `BrowserService::serve_local_pages`; `web::local_host`, `private_ip`.
- The Browser view says when an address does not answer ("localhost:3000 can't be reached",
  Try again) instead of staying white, shows a loading line in the bar until the page
  finishes, and shows the pane's colour, not a white block, until the page arrives
  (`ark_browser_reach`, ADR 0044).
- An agent can do its tasks on another agent program installed here, Claude Code or Codex,
  with that program's own tools (ADR 0043 step 2): its model is `agent:claude-code` or
  `agent:codex` (`agent:claude-code:sonnet` names the model), when the app turns it on
  (`ArkBuilder::workers`). The task stays ARK's. The program starts with a clean environment,
  without the person's or the project's own settings, in the mode that asks; what it wants to
  change or run is an ARK question that names the file or the command ("Always in this
  project" covers only that), kept on the task and answered from any client. What it changed
  is found in the project folder and kept as the task's outputs, with versions before. After a
  restart it loads its own session, and an answer given in an earlier run is not asked again.
  New crate `ark-acp` (the Agent Client Protocol client and the catalog of programs);
  `ark_runtime::worker` (`Worker`, `Workers`), `ark_runtime::folder` (what work changed in a
  folder, shared with Run code), `Engine::keep_produced`, `TaskRecord::decisions`,
  `Usage::cost_micro_usd` and `Usage::asked`. Measured against ARK's own agent:
  `bench/RESULTS.md`. ARK's agent stays the default. `ark_exec::written_since` is now
  `ark_runtime::folder::written_since`, re-exported.
- What waits for you reaches your phone (ADR 0043 step 3, ADR 0047): Web Push sent by the
  runtime itself, encrypted to the device, with no ARK service in between. Settings › Devices:
  Notifications on this device, a code to sign in another device, the devices that get
  notifications. Something waiting (a question, a failure, a result nobody saw, a chat's own
  question) reaches each device once, a minute after it appeared, if it still waits and that
  device's page is not in view; a tap opens the page on it (`#item=`). A device signs in with an
  8-character code from a signed-in one (`POST /pair`, `Tokens::pair_code`,
  `Tokens::redeem_as`) for 90 days, named under the device that made the code
  (`laptop › Phone Safari`): revoking that one signs it out too, and Settings › Devices signs it
  out on its own. Its notifications end with its session. The page has a manifest (the app's name, accent and logo)
  and a service worker (`sw.js`); a browser with no session on such a runtime sees only the code
  field. Host methods `push_key`, `push_add`, `push_remove`, `push_devices`, `push_here`,
  `devices_signed_in`, `device_sign_out`; `Tokens::info`;
  `ark_ui::push`, `ark_interact::attention::{Notice, notice}`.
- What waits on another runtime of yours shows here too (ADR 0043 step 4): an app links one with
  a name, an address and a token (`ArkUi::link`, `ark_interact::links::Links`), and its
  questions, failures and results join this runtime's list, named ("My machine · novel-b"),
  each answered, cleared or opened on its own runtime (`attention_all`, `attention_answer`,
  `attention_go` (the app's own window only), and `runtime` on `attention_open` and
  `attention_clear`; `/waiting` in the window's command line, and in a terminal connected to
  it). A link is followed in the background, so a slow or sleeping one never
  holds up the list; while it does not answer, its items stay, marked, and cannot be answered;
  one that refused the token says to pair again. The token stays in the app's process. An app's
  own calls change the links with `HandlerCtx::links()` (a person pairs or forgets a server).
  `ark_ui::remote::visit_item` opens another runtime's page on an item; a page signed in with a
  token keeps `#item=`. The writer example: `--link NAME=URL` with `WRITER_LINK_TOKEN`.
- Settings fit a phone: the sections are a row above the one shown, and a row's controls go
  under its words.
- What waits for you, in every project (ADR 0043 step 1, `ark_interact::attention`): a question
  an agent's task keeps, work you started that failed, and a result posted into a chat while
  nobody was in it. One list in both front-ends: `/waiting` in the terminal (numbers answer the
  list you saw: `/waiting 2 once`), and rows in the window's tray above the questions (open goes
  to the chat; a failure with no chat shows why under its row; x or Delete clears). Opening a
  chat, or a project on it, clears what was posted there. An agent's question from another
  project names that project on its card (approvals carry `project`). Clearing is the only new record (`attention_cleared`) and
  survives a restart. Host methods `attention`, `attention_open`, `attention_clear`; event
  `attention`. `OrchestratorSet::subscribe` (every project's events) and `answer` (a kept
  question in any project); `ark_orchestrate::all_tasks`.
- Project processes (ADR 0041, `ark-proc`, `ArkBuilder::processes`): agents start, watch and
  stop long-running commands in the project (`process.start`, `list`, `stop`): a dev server, a
  watcher, a worker, with the person's own shell and tools. Not contained, so every start asks,
  showing the command and the folder, and "Always in this project" covers only that command in
  that folder. Ready is decided by code (a local address in the output that answers, or a
  `port`). The page has a Processes panel (live output, Stop) that opens on a start, and opens
  the process's page (`open`) in the Browser panel once ready. `/processes` lists and stops
  them in both front-ends. Processes stop when the runtime stops; a crash leaves a record that
  the next start sweeps. macOS and Linux.
- A program a process needs and does not find (Node.js, pnpm, Yarn, Bun, Deno, uv, Rust) is
  installed through `acquire_capability` after the person allows it ("Install Node.js", with
  the exact command); the install runs as a process they can watch.
- `ark_runtime::Sources`: several acquisition sources behind a profile's one slot (accounts to
  connect, programs to install); `AcquisitionProvider::knows` says which need goes where. An
  `acquire_capability` question's yes button is the first word of its line ("Connect",
  "Install").
- The Computer sees and does more (ADR 0042): `computer.menu` lists and chooses any app's
  menu items, with their shortcuts; `computer.scroll` scrolls a window or one part of it without
  moving the pointer; `computer.click` takes `double` (open a file, a chat) and `right` (its
  menu), and clicks with the pointer when a control takes no press. A look lists rows and list
  items (Finder's files, a table's rows) and what an app made pressable, and only what is
  scrolled into sight; names lose invisible marks, and a phone number read out digit by digit
  comes back whole. Electron apps are asked to build their accessibility tree.
- Pictures for apps that show little to accessibility (ADR 0042): `computer.see` takes a picture
  of one app's front window (never the whole screen) and `computer.point` clicks a spot in it.
  The picture goes to the model with the result: `ark_tools::ActionOutput::pictures`
  (`with_image`), `ark_model::Message::pictures`, `Provider::reads_pictures`. Sent by the
  Anthropic and OpenAI APIs, Ollama, Claude Code and Codex's app server; a provider that reads
  none gets a line instead. Pictures stay in memory, only the newest stays in context, and each
  counts `PICTURE_TOKENS` in the budget. Taking one needs macOS's Screen Recording permission.
- `ActionDescriptor::grant_per(group, fields)` (`ark_core::GrantKey`): one session or project
  answer covers the calls with the same values of some input fields. Its buttons name what they
  cover: "Allow WhatsApp for this session", "Always allow this command"
  (`ark_interact::grant_scope`).
- A question to click a spot in a picture (`computer.point`) shows the picture with a ring on the
  spot, so the person judges the spot, not the agent's words for it. A click is refused once a
  newer picture of that app was taken. A step that took a picture shows it, small, under the step
  (click to enlarge) while the runtime keeps it (the last 12). Host calls `computer_picture` and
  `picture`; `ComputerService::picture`, `Engine::picture`.

### Changed
- `ArkBuilder::computer(true)` starts with the Computer off until the person turns it on, asked
  the first time a task needs it (writer users allow it once). `computer_with` is as the service
  says: on unless it has a switch.
- No grant covers `acquire_capability`: each request asks (ADR 0045), and one for a capability
  that `asks_a_person` asks also when the agent may change things without asking.
- An answer given in a task carries into the run that continues it after the process stopped
  (`TaskRecord::decisions`): a refusal, or leave to change a file, is not asked again; leave to
  run a command is, since it may have run already. A pause, a retry or a new task asks again.
  `Usage::asked` counts the questions of every task.
- On macOS, `remote::visit` and `run_window` refuse a runtime elsewhere by name over plain
  http (use https); IP addresses, names without a dot and `.local` still open over http. The
  token is no longer sent in clear there.
- The terminal keeps an agent's question open when the turn that showed it ends, instead of
  refusing it: the task keeps waiting, `/waiting` answers it, and the next turn asks again. A
  question answered meanwhile is not asked again (`PendingApproval::is_closed`). A chat's own
  question is still refused when its turn ends. Several questions in one turn are asked one
  after another (a second one used to replace the first, which was refused), and closing the
  terminal refuses none: the tasks keep them for the next process.
- `present` says what `locator` is for each view: the address for the browser (this machine's
  too) and the command for the terminal. An agent asked to show a page on `localhost` now opens
  it in the person's Browser view instead of giving up.
- `browser.open` refusing an address on this machine says to show the page in the person's
  browser view instead.
- The approval card has no caption under its buttons: what "for this session" covers is on the
  button itself when it is narrower than the action.
- `computer.type` types as keys (the field focused, its text selected, then replaced), so apps
  that ignore a text set from outside (WhatsApp's Send button) see the change. A field that
  takes no focus still gets its text set.

### Fixed
- `find_capability {need: "computer"}` no longer answers "Computer is not connected": account
  sign-ins resolve only capabilities that need an account.
- The Browser's address bar opens `localhost:3000` (and `127.0.0.1`, `[::1]`, `*.localhost`
  addresses) over http instead of searching for it.
- The board's "Needs you" lights for a task waiting on your answer: the host's `board` response
  carries each task's `question`.

## [0.12.1] - 2026-10-07

ARK in any browser and on a phone: files in without drag and drop; Run code on Linux.

### Added
- The page: Upload a folder… (the sidebar's add menu, where there is no folder picker) makes a
  new project from a folder on this device, through the upload calls (ADR 0030), and opens it.
  A browser on a runtime elsewhere has nothing else; a browser on the runtime's computer keeps
  Choose a folder… (a typed path) too.
- The page: Add files (the composer's +) puts chosen files in the project, as a drop does (ADR
  0035). A phone has no drag and drop.

### Fixed
- Run code on Linux: Python failed to start in the sandbox when uv reached the interpreter
  through its `cpython-3.12-…` link (every uv 0.8+ install). A folder a run reads through a
  link is now mounted at both paths. First run of `ark-exec`'s tests on Linux: all pass with
  `ARK_TEST_PYTHON=1` (bubblewrap 0.8, uv 0.12.23, Debian bookworm).

## [0.12.0] - 2026-10-06

A browser comes in through a one-time link and keeps a session in a cookie (ADR 0040).

### Breaking
- A page served by `ArkUi::serve` runs only scripts it serves: an inline `<script>` or a script
  from another origin is blocked by its Content-Security-Policy. Serve it as a file
  (`ArkUi::asset` and `ArkUi::script`).
- `TokenInfo` has `expires_ms` (None for a saved token): code that builds a `TokenInfo` sets it.

### Added
- A browser comes in through a one-time link and keeps a session in a cookie (ADR 0040):
  `Tokens::link`, `Tokens::redeem`, `Tokens::end`, `TokenInfo::expires_ms`, `ArkUi::entry`, and
  `GET/POST/DELETE /session` on a served runtime. The page trades `#code=` for an HttpOnly,
  `SameSite=Strict` session cookie, goes to the entry when it has no session, and stops
  reconnecting sooner with an entry ([`docs/REMOTE.md`](docs/REMOTE.md)).

### Changed
- A served page has a Content-Security-Policy (only its own scripts, no framing),
  `Referrer-Policy: no-referrer` and `nosniff` on every answer. An inline script or one from
  elsewhere no longer runs there.
- A request carried by the session cookie that changes something must come from the page
  (`Origin`); an event stream ends when its token or session is revoked or over.
- `access.json` changes hold a lock (`access.json.lock`).

### Fixed
- The page's "Disconnected" toast in a plain browser no longer shows "nullnull".

## [0.11.0] - 2026-10-05

Work survives a restart and a stop, and what it waits for is the runtime's (ADR 0036, 0037,
0038).

### Added
- A question an orchestrated agent asks is kept on its task (`TaskRecord::question`, `Question`):
  the task is `Waiting` on `WAITING_PERSON` and gives its capacity back; events `Asked` and
  `Answered`. `Orchestrator::questions()` lists them; `Orchestrator::answer(task, decision)`
  answers from any client, also after a restart. The window's `hello` lists kept questions
  (their `id` is a string) and `approve` takes that id; the terminal has
  `/task answer <task> once|session|always|deny`. `ApprovalGate::remember` keeps what an
  answer grants.
- A restart continues open work: pending and queued tasks run, started ones continue from their
  working state, a task with an open question waits for the answer, a suspended one stays
  suspended. A task whose state-changing call was cut short fails with that call named
  (`retry` runs it again) and reports to its chat. Apps open every project with open work or
  schedules when they start (`projects_with_work`).
- `Harness::done_before(invocations)`: a run that continues an interrupted one (a restart, a
  resume) does not repeat a state-changing call an earlier run made; the brief lists them.
  `ark_runtime::engine::INTERRUPTED_CALL` names a call a stopped process left running.
- A task the chat hands off (`agents.delegate`) reports to that chat (`report_to`), so its
  result arrives when the turn did not wait for it (`wait: false`), was stopped, or the process
  restarted. `TaskRecord::reported` makes it once: the waiting turn's answer, or a post. A
  restart posts a result that had not arrived; `Post::work` names the task a post is about and
  `ark_runtime::session::posted` finds it.
- A graceful stop: `Engine::stop_soon()` and `Engine::runs_ended()`, watched by every turn and
  task (`Harness::stopping`). Runs stop at their next safe point; a batch with a state-changing
  call finishes first. An orchestrated task stopped this way is saved to continue in the next
  process, not failed. `ArkUi::serve` stops this way on SIGTERM as well as ctrl+c
  (`Host::stop(grace)`, `ARK_STOP_GRACE_SECS`, default 25), the window when the app quits, and
  the terminal when the person leaves. `RESTARTED` is exported.
- What an agent does now: `AgentNode::step` (its current call), worded once by
  `ark_interact::orchestration::doing`; `/agents` has a "doing" column and says how to answer a
  waiting task; the window's `graph` adds `doing` to each agent.

### Changed
- The board's "Needs you" reads questions from the tasks, not from approval events.
- `agents.delegate` with `wait: false` in a chat says the result will be posted there.

### Breaking
- `TaskRecord`, `TaskNode`, `AgentNode` and `orchestrate::Brief` have new fields (`question`,
  `reported`, `step`, `done`): code that builds them adds them (`None`, `false`, `&[]`).
  `session::Post` has `work` (`Post::new` sets it to `None`).
- `EventKind` has `Asked` and `Answered`: an exhaustive `match` adds them.
- `ark_interact::orchestration::graph_report(g)` is `graph_report(g, labels)`: pass the app's
  `Labels` (`ix.labels()`), or `Labels::new(vec![])`.
- `INTERRUPTED` is now the start of a failed task's error, not all of it (the call cut short
  follows).
- `SurfaceKind::Terminal` and `SurfaceKind::DiffViewer` are gone from `ark-core` (ADR 0036):
  they are a front-end's panels, not core kinds. Use `SurfaceKind::Other("terminal")` or
  `Other("diff_viewer")`; the tag a page sends (`kind_tag`) is unchanged.

### Fixed
- A delegated task's outputs no longer include the versions before that its calls kept for
  Restore (ADR 0034). Before, a task that edited `notes.md` handed its delegator two
  `notes.md` outputs, the new one and the old one.

## [0.10.0] - 2026-10-05

ARK works without a window and on other machines: several live chats, schedules that post
their results into the chat that asked, a runtime other machines and the terminal connect to,
the window visiting a runtime elsewhere, and folders sent there as projects. Agents get the
browser, the Computer, Files edited in place, Run code contained on macOS, Linux and Windows,
outputs opened by kind, data work, and the project's board. Optional ARK Accounts. A file a
call changes keeps its version before, and files dropped on the chat go into the project.

### Added
- The version before (ADR 0034): a tool that changes or removes a file of the project keeps the
  file as it was, `ProducedArtifact::before(kind, path, bytes)`. `code.run` copies the
  project's files before a run (clones on APFS, btrfs and XFS; up to 256 MiB a file, 512 MiB a
  run) and keeps the copy of each file it changed or removed; its output lists `removed` and
  `no_copy`. `files.write` and `files.edit` keep the file they save over.
  `HarnessEvent::ToolResult` and `Activity` carry `before: [FileBefore {path, artifact}]`.
  `Engine::restore_file(project, artifact)` puts a file back and keeps what it replaced
  (`Restored {path, undo}`); the window's `file_restore`. A turn's file cards have Restore and
  Undo, and a card for each file the turn removed.
- Files dropped on the chat go into the open project's folder (ADR 0035): `upload_add
  {upload}` after `upload_parts`, names in use get a number. The window takes files and folders
  dropped on the conversation, shows the progress with Stop, and puts `Added to the project:
  ...` in the composer. Event `files_changed {project, paths}` after a restore or a drop; open
  file views and the Files panel read the files again.
- ARK Accounts (ADR 0026): the new crate `ark-account`, optional. `Account::sign_in` (the
  browser, PKCE, loopback), `refresh`, `access_token`, `sign_out` (revokes this computer's
  token), `status`, and `can("cloud.agents")` for ARK Cloud features. Tokens stay in the OS
  keychain and in memory ([`EXTENSION.md`](docs/EXTENSION.md#an-ark-account)).
  `Account::set_computer_name` names this computer's sign-in on the person's account page
  (ADR 0031).
- `ark_connect::oauth::SignIn::landing(url)`: once the browser is back, send it to the
  provider's own page instead of ARK's plain one.
- Window: a `person` icon, and palette actions honor `when` (an action is offered only when
  `when({})` is true).
- A folder sent to a runtime elsewhere becomes a project there (ADR 0030):
  `ark_ui::remote::send_folder(client, &Folder::read(dir)?, name, go_on)` sends it in parts
  (`upload_parts`, `upload_project`, `upload_cancel`); the project appears only when every file
  arrived. `ark.action({ where: "project" })` adds an app's item to a project's menu.
- The window opens a runtime elsewhere and comes back (ADR 0029): `ark_ui::remote::visit(url,
  token)` from an app's handler loads that runtime's page in place of the app's own, and
  `ark.openLocal()` on that page goes back. `ark.sidebar({ id, render })` adds a row above the
  projects. The window's commands answer only the app's own page.
- Secrets in a file for servers (ADR 0028): `ark_connect::FileSecrets::in_store(root)` keeps
  account tokens and saved API keys in `<store>/secrets.enc` (AES-256-GCM, mode 0600), with the
  key from `ARK_SECRETS_KEY` or `<store>/secrets.key`; `ArkBuilder::secrets(..)` uses it instead
  of the OS keychain. `writing-agent --serve --tokens` uses it, so saved keys survive a restart
  ([`REMOTE.md`](docs/REMOTE.md#saved-keys-and-connections)).
- Named OpenAI-compatible endpoints (ADR 0027): `ark_model::endpoints::register(Endpoint::new(name,
  url))` or `ARK_ENDPOINTS=name=url`; `name:model` reaches it with its own key (`<NAME>_API_KEY`
  or the app's key store) and its models from `GET /models` in `catalog()`
  (`BackendKind::Endpoint`). Built-in provider names are refused, so `router:claude` is never
  Claude Code ([`OPERATIONS.md`](docs/OPERATIONS.md#named-endpoints)).
- Out of credit (ADR 0027): an HTTP 402 from a provider is `ProviderError::OutOfCredit`, not
  retried; the turn stops with `AgentError::OutOfCredit` and the provider's words;
  `TurnEnd::out_of_credit()` and `turn_finished.out_of_credit` give the hint both front-ends show.
- `ark-bench` workload `files-edit`: a computed column and a total row in a real spreadsheet,
  checked on the saved file.
- The Browser (ADR 0015): the new crate `ark-browser` drives the installed Chrome, Edge or Brave
  over the DevTools protocol; `browser.open`, `read`, `back`, `click`, `type`; a fresh context
  per agent, and a signed-in browser one agent uses at a time. `ArkBuilder::browser(true)` or
  `browser_with(service)` ([`EXTENSION.md`](docs/EXTENSION.md#the-browser)).
- `agents.create` takes `capabilities` (`["web", "browser"]`): the agent gets only those tool
  namespaces; its description lists them (`Orchestrator::capabilities`).
- `ark_runtime::per_agent::{PerAgent, Owner}`: tools each agent gets its own of (the web on its
  model, the browser). `Ark::per_agent`, `Ark::agent_tools`; `ark_runtime::web::Web`.
- `examples/writing-agent` turns the browser and the computer on.
- Work that runs without the window (ADR 0017):
  - **Several live chats**: `Interaction::siblings()` opens another live conversation of the same
    app. In the window, moving to another chat while a turn runs leaves it working. Its questions
    wait in the tray with the chat's name, and the sidebar marks working chats.
  - **Protocol, additive**: turn events and approvals carry `session` (approvals also `chat`);
    new `working` method and event; `steer`, `cancel` and `transcript` take an optional `session`.
  - **Lists while a turn runs**: `ark_interact::interaction::{list_projects, list_sessions,
    project_sessions, transcript}` read the store without the interaction, so `sessions`,
    `projects` and `transcript` answer while turns run.
- Schedules (ADR 0017):
  - **API**: `Orchestrator::schedule(agent, TaskSpec, When)`, `schedules`, `unschedule`,
    `tick_schedules`, `spawn_schedule_timer`.
  - **When**: every N minutes, or at a local time on given days, or once.
  - **Runs**: each run is an ordinary task (`TaskRecord::schedule`). `Graph::schedules`,
    `EventKind::{Scheduled, Unscheduled}`, `ark_orchestrate::scheduled_projects`.
  - **Asked in words and on the command line**: the chat's `agents.schedule` and
    `agents.unschedule`; `/schedules` and `/schedules stop <id>`; `/agents` lists them;
    `Control::Unschedule` ([`ORCHESTRATION.md`](docs/ORCHESTRATION.md#schedules)).
- The Computer (ADR 0018): the new crate `ark-computer`. Agents use the apps on this computer
  through macOS's accessibility interface: `computer.apps`, `look`, `open`, `click`, `type`,
  `keys`. One agent holds the screen at a time, every action but `apps` asks, actions wait for
  the person to pause, and the person can take the screen back. `ArkBuilder::computer(true)` or
  `computer_with(service)`; `Ark::computer()`. Window: "‹who› is using your computer · Stop"
  (`computer` event, `computer_stop`). A "Computer" capability in the catalog.
- `impl Clone for Ark` (a handle on the same agent); `Ark::follow_current_model`.
- `ActionDescriptor::ask_each_time()`: every call asks, Allow once or Deny; no grant covers it
  and no answer is remembered (`ApprovalRequest::ask_each_time`). The Computer's actions use it.
- Window: Settings › Appearance (Light, Dark, System), kept per window; `ArkUi::theme(Theme)` sets
  the default. Dark is `:root[data-theme="dark"]` now, not a media query
  ([`UI.md`](docs/UI.md#what-the-workspace-shows)).
- Window: `ark.modelPicker({ label, render })` lets an app draw the composer's model menu and
  ask for a model before the first message; `ark.onSubmit(fn)` sees each message first and
  can take it; `ark.setting({ advanced: true })` lists a section under Advanced.
- A runtime other machines connect to (ADR 0016): `ArkUi::access(Access::Tokens(..))` serves
  with saved access tokens (`ark_ui::access::Tokens`: named, hashed in `<store>/access.json`,
  revocable without a restart) and accepts any `Host`, for a TLS proxy in front.
  `ark_ui::remote::Client` calls a served runtime; `remote::run_window` opens a native window
  on one. `GET /health` answers without a token ([`REMOTE.md`](docs/REMOTE.md)).
- Window: `ark.isLocal()` and `<html data-runtime="local|remote">`: whether the runtime runs on
  the computer showing the page, so apps offer machine-bound actions only there.

- Files (ADR 0019): the new crate `ark-files`. The project folder's files as text, spreadsheets
  (`.xlsx`, `.xlsm`, `.csv`, `.tsv`) and documents (`.docx`) that agents and people read and
  change in place, keeping what an edit does not touch (styles, formulas, other sheets, a
  paragraph's look). Tools `files.list`, `read`, `search`, `write`, `edit` with `ArkBuilder::files(true)`;
  one `Edit` list for the agent and the window; a `version` that refuses an edit based on an old
  read; formulas computed after each edit. `Format` is the seam for another format
  ([`EXTENSION.md`](docs/EXTENSION.md#files)).
- Window: a file opens in a tab of its own: a spreadsheet as a grid (formula bar, sheets,
  keyboard, copy and paste), a document as a page (headings, lists, tables, bold and italic,
  Markdown shortcuts), text in the editor. Changes save themselves, and the tab follows changes
  the agent or another app makes. A turn that wrote files ends with a card per file. "Open in its
  app" when the runtime is local. Protocol: `file_read` answers the file's kind and shape,
  `file_edit`, `file_version`, `file_open`; `file_write` takes `base`; `hello` carries
  `file_kinds` ([`UI.md`](docs/UI.md#files)).
- `HarnessEvent::ToolResult.files` and `Activity.files`: the project files a call wrote.
  `ProducedArtifact::at(path)` marks an artifact as a snapshot of a project file
  (`Artifact.meta.path`, `ArtifactSummary.path`).
- `examples/writing-agent` turns Files on: chapters that arrive as Word files.
- Run code (ADR 0020): the new crate `ark-exec`. `code.run {code, runtime?, timeout?}` runs a
  program in the project folder inside a sandbox: it reads the system, its environment and the
  project, writes only the project (not `.git` and other tool folders), and has no network.
  Python 3.12 with pandas, numpy, matplotlib and openpyxl first, kept with `uv` under the store.
  Every file a run writes comes back as an artifact with its path. Contained on macOS
  (`sandbox-exec`), Linux (bubblewrap) and Windows (an AppContainer; the program calls
  `ark_exec::entry()` first in `main`), ADR 0032; offered nowhere else. `ArkBuilder::code(true)`
  or `code_with(Exec)`; a `Runtime` trait for other environments; a "Run code" capability
  ([`EXTENSION.md`](docs/EXTENSION.md#run-code)).
- Kinds (ADR 0021): `ark_files::Kind` gains `markdown`, `pdf` and `image`, each from a format.
  PDFs read as their text, a heading per page (read only); images read as their type and size.
  `ark_files::Kinds`, a sniffer the SDK registers, gives a stored copy of a file the same kind;
  `artifact_kind`, `shown()` and `media()` are the rest of the one decision.
- Window: images and PDFs open as themselves, Markdown as a page that shows the project's images
  it links to (Edit for the text). A stored copy of a project file opens as the file. Protocol:
  `file_media {path}` (a PDF or an image as base64); `hello` carries `kind_nouns`.
- `ark_tools::subprocess::{Spec, run_spec, timeout_note}`: a process with its folder, its own
  environment, a timeout and a bounded tail of its output.
- `examples/writing-agent` turns Run code on.
- Run code's Python has the data tools an analyst's work needs: duckdb (SQL over CSV, Parquet,
  data frames, and `.xlsx` through its `excel` extension, installed at setup since a run has no
  network), python-calamine (`pd.read_excel(engine="calamine")`: fast, and reads legacy `.xls`,
  `.xlsb` and `.ods`), xlsxwriter and pyarrow. The first setup downloads about 100 MB more.
- Files reads large spreadsheets in part: a read keeps the first `ark_files::READ_CELLS` cells
  of each sheet and counts the rest (`Sheet.unread`); the agent's listing says which rows were
  not read and that a program reads all of them. An edit still sees every row. A workbook read
  without a sheet shows the start of every sheet. A 300,000-row workbook reads in 200 MB instead
  of 1.3 GB.
- Skills that come with a tool (ADR 0033): `Runtime::skills`, `Exec::write_skills`,
  `Engine::add_skills`, `SkillScope::Builtin`, found after the project's and the store's skills.
  Run code's Python comes with `data-analysis`: how to inspect sources, check joins, keep
  originals, reconcile totals and answer in plain words ([`DATA.md`](docs/DATA.md)).
- `ark-bench` workload `workbooks`: two workbooks and a CSV (54,000 rows, a title row, total
  rows, duplicates, amounts as text, messy IDs), a summary workbook, a chart and three findings,
  checked on the saved files; the sources must not change.
- `code.run` takes an optional `purpose`, one sentence in the person's words. The approval and
  the activity row lead with it; the program follows in the approval.
- Window: a sheet longer or wider than the grid shows says so under the grid ("Showing the first
  5,000 of 300,001 rows"), and has no empty rows to type into past the part shown, which would
  have been the file's own rows.

- The project's board (ADR 0023): work items the person and the agents share, kept per project
  across chats and restarts. `Orchestrator::{board, work_item, add_work, change_work,
  remove_work}`; `WorkItem`, `WorkState`, `WorkChange`; `TaskSpec::item` links a task, and the
  item follows it (In progress with its agent as owner, Done when it finishes, blocked when it
  fails). Two agents never take one item. The chat plans with `Orchestrator::board_tools`
  (`board.list`, `board.add`, `board.update`) and links a hand-off with `agents.delegate {item}`;
  a worker's brief carries its item. `/board` (`add`, `done`, `move`, `give`, `remove`); window
  methods `board`, `board_add`, `board_change`, `board_remove`, `board_give`; a Board tab beside
  Chat in every app that runs agents ([`ORCHESTRATION.md`](docs/ORCHESTRATION.md#the-board)).
- The terminal on a runtime elsewhere (ADR 0024): `app --connect URL` with `--token` or
  `ARK_TOKEN` opens the shell (or a `-p` run) on the same app served with saved tokens. It
  follows a turn already running there, asks the runtime's questions in its menu and closes
  them when a window answers ([`CLI.md`](docs/CLI.md#on-another-machine)).
- `ark_interact::remote::Client` (moved from `ark-ui`, which re-exports it) has `events()`: the
  runtime's numbered events as a channel. `ark_interact::inspect::recap` builds the "where the
  chat left off" report from a `SessionSummary` and transcript turns.

- Native window: `ArkUi::keep_running(true)`: closing the window hides it and the app keeps
  running, with Open and Quit in the menu bar (the tray on Windows and Linux); the Dock icon
  opens it again. A question that waits while the window is not in front shows a system
  notification (`tauri-plugin-notification`, part of the `desktop` feature).

- API keys in ARK's secret store, so apps stop keeping their own: `ark_connect::ApiKeys`
  (`Connections::api_keys`) checks a key with the provider, keeps it in the OS keychain and
  lists which providers have one in `<store>/api-keys.json` (names only). `ark_model::keys`
  reads the environment first, then the saved key (`set_source`, installed by `ArkBuilder` with
  connections on). Window methods `api_keys`, `api_key_save {provider, key}`,
  `api_key_forget {provider}`; the model menu offers a key field for an API without one.

- `ArkUi::serve` with saved tokens refuses an app that lets agents use the computer: a runtime
  other machines connect to never offers this machine's screen.

- Benchmark: the `board` workload (planning on the board across a restart and a new chat);
  `Workload::chat` runs a team's turns through the person's conversation, and
  `TurnSpec::new_chat_after_restart` starts a new chat ([`bench/RESULTS.md`](bench/RESULTS.md)).
- Work reports into the chat that asked for it (ADR 0025): a scheduled run's result is posted in
  that chat (`ark_runtime::session::{post, posts, Post}`), shown under its last turn (live in
  the window, `post` event; in the terminal's recap) and carried by the chat's next turn (the
  newest 3, clipped). `TaskSpec::report_to`, `TaskRecord::report_to`,
  `Orchestrator::chat_tools_for(session)`, `EventKind::Posted`, `TranscriptTurn::posts`
  ([`ORCHESTRATION.md`](docs/ORCHESTRATION.md#schedules)).

- Benchmark: the `analysis` workload (a chart and a report from a CSV with Run code, checked on
  the saved files; simulated with a stand-in program) ([`bench/RESULTS.md`](bench/RESULTS.md)).

### Changed
- A state-changing call that already ran twice in a task with the same input is not run, or asked
  about, a third time; the model is told to change the input (`harness::MAX_IDENTICAL_CHANGES`).
  On `analysis`, qwen3:4b: same success, 35% fewer tokens.
- Runtime: an answer that ends by announcing work it has not done ("I will now call
  files.edit...") while tools are offered is sent back once, saying nothing ran. On qwen3:4b
  `files-edit` no run stops after reading any more; seven other workloads 20/21 to 21/21 at the
  same cost per success (`bench/RESULTS.md`).
- Preloading actions counts a file the task names (`ventas.xlsx`) and the file open in the
  window: actions whose summary names that extension load first, whatever the task's language.
- Window: the Files panel opens a file in its own tab instead of in the panel.
- Window: an approval that shows what the call would write hides the action's general summary.
- With `App::orchestrate`, the orchestrators are shared by all of an app's conversations.
  Each one's approval gate keeps "Always in this project" grants in its own project; before,
  one gate followed whichever project the chat had open. When the app opens, projects with
  schedules get their orchestrator.
- Window: `new_session`, `open_session`, `switch_project`, `open_project` and `add_project` no
  longer refuse while a turn runs: the running chat goes on in the background.
- Approval lines for ARK's own tools are in words ("Scheduling digest to … every day at 18:00",
  "Clicking “Send” in Mail") rather than the call's preview.
- The HTTP server takes the token from `Authorization: Bearer` as well, and drops a client
  that takes over 30 s to send its request.
- Window: Settings lists Skills and Tool servers under Advanced; shorter copy in Capabilities,
  Permissions, Skills and Tool servers. Welcome suggestions go through the same checks as a
  typed message.
- Window: the send button stays at the right of the composer when the context meter is hidden.
- Window: an approval shows its sentence, then what it would write in a separate block; the
  card carries `data-action`. A finished work block reads "Reading notes and 2 more steps"
  instead of "Used 3 tools". Capabilities that cannot be used say "Not available yet" (why, on
  hover) instead of an error. "Choose a folder…" and "New project…" in the sidebar's + menu.
- Protocol: `send` takes `ask` (default true). With `false` the turn's state-changing actions are
  refused instead of asked, as in a local `-p` run.

### Fixed
- `claude:` models: a tool call's arguments are a JSON object in Claude Code's reply schema
  (`CLAUDE_REPLY_SCHEMA`), not a JSON string. Haiku could not escape a program inside a string
  inside JSON, and every Run code call failed (`error_max_structured_output_retries`). Codex
  keeps the string (`REPLY_SCHEMA`), which OpenAI's structured outputs need. A Claude Code
  error with no text names its subtype.
- `ark_connect::oauth::revoke` sends the `client_id` (RFC 7009): providers that require it for a
  public client revoked nothing.
- A saved OpenAI or Anthropic key is checked where the model calls go: `OPENAI_BASE_URL` or
  `ANTHROPIC_BASE_URL` when set, not always the vendor's API.
- `ConnectError::Secrets` reads "secret store: ..." instead of "keychain: ...", since the store
  may be a file.
- An app whose model is an OpenAI-compatible model called `claude` no longer gives its agents
  Claude Code sessions: the orchestrator decides "subscription" from the provider, not the
  model id.
- Files: `files.list` on a file shows that file, and on a missing path says nothing has that
  name (it said "(empty folder)", and a small model concluded the file did not exist);
  `files.search` also matches file and folder names. Benchmark: `files-edit`, `bench/RESULTS.md`.
- Window: a question still waiting after a reload keeps all its answers ("Always in this
  project" was missing).
- `subprocess::run_timeout` no longer hangs until its timeout when a tool prints more than a
  pipe holds (about 64 KB): output is read while the tool runs.
- The `present` tool no longer offers views the window cannot show (`diff`, `structured`,
  `split`).
- An answer that says a file was saved when no call of the turn wrote it is no longer taken as
  the final answer: the model is told once which files were written, and saves the file or
  corrects the answer. A claim is a file name in a sentence that says it was saved, written or
  created (English only); a file counts as written when a call wrote it or it changed in the
  project folder during the turn. On the new `claimed-files` workload, qwen3:4b said a report was
  saved that its run never wrote in 5 of 5 runs, and in 0 of 5 with the check.
- `-p` without `--yes` denies questions that still reach it (an agent's, a connection's)
  instead of allowing each once.

### Breaking
- `ProducedArtifact` has a new field, `before`; build it with `text`, `bytes` or `before`
  instead of a struct literal.
- `HarnessEvent::ToolResult` and `ark_interact::Activity` have a new field, `before`: a struct
  literal of either needs `before: Vec::new()` (a pattern with `..` needs nothing).
- `SkillScope` has a new variant, `Builtin` (a skill that comes with a tool): a `match` on it
  needs an arm.
- `ConnectError` has a new variant, `Refused`: a 4xx answer from a token endpoint (an expired
  or revoked grant). A `match` on `ConnectError` needs an arm for it.
- `ProviderError::OutOfCredit` and `AgentError::OutOfCredit` are new variants: an exhaustive
  `match` adds an arm. `BackendKind::Endpoint` likewise. `OpenAi::describe` uses its name
  (`openai` unless `.named(..)`).
- `HarnessEvent::ToolResult` has a new field, `files`, and `ProducedArtifact` one, `path`: a
  struct literal needs `files: Vec::new()` / `path: None` (or `ProducedArtifact::text`/`bytes`).
  `Activity` and `ArtifactSummary` have one more field each.
- `ark_sdk::offered_tools(engine, per_agent)` takes the per-agent sources
  (`Ark::per_agent()`) instead of the web adapter. `Ark::web_adapter` and `Ark::web_tools` are
  gone: use `Ark::per_agent` and `Ark::agent_tools(&Owner { name, model })`.
- Window: an app stylesheet that set dark colours inside `@media (prefers-color-scheme: dark)`
  now loses to ARK's `:root[data-theme="dark"]`. Put them under `:root[data-theme="dark"]`, and
  give light overrides `:root, :root[data-theme]` so they win in both themes.
- `ActionDescriptor` and `ApprovalRequest` have a new public field, `ask_each_time`: a struct
  literal needs `ask_each_time: false` (or build the descriptor with `ActionDescriptor::new`).
- `ark_orchestrate::EventKind` has two new variants (`Scheduled`, `Unscheduled`): an exhaustive
  `match` needs an arm or `_`. `Graph` and `TaskNode` have a new field each (`schedules`,
  `schedule`): add it where you build them; deserializing fills a default.
- `ark_orchestrate::EventKind` has two more variants (`Work`, `WorkRemoved`), and `TaskSpec`,
  `TaskRecord` and `Brief` a new field each (`item`): a struct literal needs `item: None`, or
  build with `TaskSpec::new`. `Control` and `ControlOutcome` in `ark-interact` have new variants.
- `ark_cli::ArkArgs` has `connect` and `token`, and `ark_cli::Welcome` has `runtime`: a struct
  literal needs them (`..Default::default()` for `ArkArgs`).
- `TaskSpec`, `TaskRecord`, `SessionRecord` and `TranscriptTurn` have one more field each
  (`report_to`, `report_to`, `posts_read`, `posts`), and `EventKind` the variant `Posted`: a
  struct literal or an exhaustive match needs it.

## [0.9.0] - 2026-10-04

Claude Code and Codex are first-class: their CLI keeps running per session and the answer
streams; cancel drops the vendor session; usage limits say when they reset, and the usage the
CLIs report is available to apps. Agents follow the session's model. Capabilities that need
an account (Mail, Calendar on Google), asked for mid-task, and approvals that last in a
project.

### Added
- Claude Code and Codex sessions keep their CLI running between calls and stream the answer
  while it is written (ADR 0012): Claude Code over streaming JSON, Codex as `codex app-server`
  (`codex exec` when the app server cannot start). Live on `claude:haiku`: time to first token
  -59%, p95 turn time -52%; a 4-call Codex task 98 s to 39 s (`bench/RESULTS.md`).
- `SessionBackend::open_streaming` and `resume_streaming` (default: the whole text at the
  end); `ManagedSession` and `CliModel` stream through `Provider::complete_streaming`.
- Subscription usage: `ark_model::subscription_usage()` and `usage_of(account)` return what
  Claude Code and Codex last reported about the account's limits (`SubscriptionUsage`: plan,
  windows with whole-percent use and reset time, `limited`). Claude Code reports it with each
  reply, Codex when its app server starts and during turns. `CapacitySnapshot::usage` carries
  it, so the orchestration graph's `accounts` show it; the window protocol's method
  `subscription_usage` returns the list.
- `CurrentModel` (`ark_runtime::router`), `Ark::current_model`, `ModelsBuilder::follow`,
  `ModelResolver::default_version`: the session's model as a shared handle (ADR 0014).
- Capabilities that need an account, owned by ARK (ADR 0011): the new crate `ark-connect`
  (`Catalog`, `Capability`, `Provider`, `Connections`, `Account`, `CapabilityStatus`,
  `Secrets`, `Keychain`, `MemorySecrets`, `oauth`), on with `ArkBuilder::connections(true)` or
  `connections_with(..)`. First capabilities: Mail (send) and Calendar (see and add events) on
  a Google account; sign-in in the person's browser (OAuth with PKCE), tokens in the OS
  keychain, revoked on disconnect ([`EXTENSION.md`](docs/EXTENSION.md#capabilities-and-accounts),
  [`GOOGLE.md`](docs/GOOGLE.md)).
- `/connect [capability]` and `/disconnect <capability>` in both front-ends
  (`ark_interact::capabilities`), and Settings › Capabilities in the window (methods
  `capabilities`, `capability_connect`, `capability_disconnect`).
- `ark_tools::ToolSource`, `Engine::add_source`, `Engine::has_sources`: tools that come and
  go while ARK runs; MCP plugins are one.
- `Ark::tools()` and `ark_sdk::offered_tools`: every action a turn would be offered.
- An agent asks for a capability mid-task (ADR 0013): with connections on, the first message
  lists what can be added, `acquire_capability {need}` asks the person ("ARK needs this to
  finish: Connect Google…", Connect or Not now), the sign-in runs in their browser, and the
  capability's tools join the running turn. `AcquisitionProvider::active` and `offer`,
  `AcquisitionResult::tools` and `with_tools`, `Connections::capability_for`, `connectable`,
  `tools_of`, `ark_interact::capabilities::Connector`, `App::sign_in`.
- `ark_interact::approval_choices` (and `Choice`): the answers both front-ends offer for an
  approval; the window's `approval` event carries them as `choices`.
- "Always in this project": `ApprovalDecision::AllowAlways`, kept per project in the store
  (`ApprovalGate::keep_in`, `ark_runtime::{lasting_grants, remove_lasting_grant,
  LastingGrant}`); `/grants` in both front-ends, Settings › Permissions in the window
  (methods `grants`, `grant_remove`) ([`EXTENSION.md`](docs/EXTENSION.md#approvals-that-last)).

### Changed
- `acquire_capability` takes `need`, as the runtime always read it (its schema said `id`).
- An approval's headline is "ARK wants to:" or "<agent> wants to:" (was "The agent wants to
  run:", with the task id).
- Each acquisition is its own approval class (`acquire_capability:<need>`).
- A cancelled call on a managed vendor session drops that session (`OpenReason::Cancelled`):
  the next call opens a new one instead of resuming a reply cut off halfway.
- A subscription's usage limit fails the turn at once and says when it resets; it was
  retried like an overloaded service.

### Breaking
- `OpenReason` has a new variant, `Cancelled`; a `match` over it needs an arm.
- `AcquisitionResult` has a new field, `tools`; build it with `info`, `changed` or
  `with_tools` instead of a struct literal.
- `ApprovalDecision` has a new variant, `AllowAlways`; a `match` over it needs an arm.
- `CapacitySnapshot` has a new field, `usage`; a struct literal of it needs `usage: None`.

### Fixed
- `/tools` and the window's `tools` list the web's actions.
- A script added under `ark-ui/web/js/` is embedded in the next build; before, the build
  script missed it and the page that imports it stayed blank.
- An empty command line (`command` in the window protocol) no longer starts an empty turn.
- An agent without a model of its own runs on the session's model as it is now, not as it was
  when the orchestrator was built (ADR 0014). Before, a person who switched the conversation
  to a local model still got new agents on the first model (for example Claude Sonnet). An
  agent created before the switch moves to the new model from its next task.

## [0.8.1] - 2026-10-04

A patch from v0.8.0 only (branch `release/0.8.1`), for ARK Desktop 0.1.0. The same fixes are in
v0.9.0.

### Changed
- The approval headline says who asks, not which task: "writer wants to:" ("ARK wants to:"
  for the conversation). The line under it says what (an app's `ToolLabeler::approval`).

### Fixed
- The window's markdown no longer throws on a table that is still streaming in.
- The Files panel no longer prints `null` under a folder's list.

## [0.8.0] - 2026-10-03

Capabilities an app turns on without code of its own: MCP servers added while ARK runs,
skills read on demand, and web search and fetch on every model with no key. The public API is
trimmed of items no caller used.

### Added
- MCP plugins change while the engine runs: `Engine::plugins()` (`ark_runtime::Plugins`:
  `list`, `remove`, `restart`), `Engine::add_plugin(PluginSpec)`, `PluginStatus`. A change
  applies from the next turn or task ([`EXTENSION.md`](docs/EXTENSION.md#mcp-plugins)).
- `/plugin` in both front-ends (list, add, remove, restart; `add` takes words or a pasted
  `mcpServers` snippet), `ark_interact::plugins`, and Settings › Tool servers in the window
  (methods `plugins`, `plugin_add`, `plugin_remove`, `plugin_restart`).
- `Engine::tools()` (the registry plus the plugins connected now) and `Engine::for_turn()`.
- `McpAdapter::connect_within`, `McpClient::connect_within`, `McpAdapter::running`.
- Skills (Agent Skills format) from the project folder's `.agents/skills` and the store's
  `skills`: a one-line-per-skill catalog in the first message (reported as `skills` in
  `ContextReport`), `skills.read` and `skills.file` on demand (`ark_runtime::skills`,
  `Harness::skills`, [ADR 0009](docs/adr/0009-skills-load-on-demand.md)). The conversation
  reads all of them (`ArkBuilder::skills`, `Ark::skills`, `Ark::skill_names`); an agent reads
  the ones `AgentSpec::skills` names; `agents.create` takes `skills`.
- `/skills` in both front-ends (`ark_interact::skills`), Settings › Skills in the window (method
  `skills`; Add skills opens the Terminal with `npx skills add` typed).
- `ark-bench`: the `skill` workload. Live on qwen3:4b it passes 3 of 3 in 2 calls
  (`bench/RESULTS.md`).
- The web: `web.search` and `web.fetch` (`ark_tools::web`: `WebAdapter`, `SearchBackend`,
  `ResultPage`, `Wikipedia`, `distill`), on with `ArkBuilder::web(true)` or
  `ArkBuilder::web_with(adapter)`, offered to orchestrated agents whose `tools` allow them.
  Search uses the model's own search first, then keyless sources; no key
  ([`EXTENSION.md`](docs/EXTENSION.md#the-web), [ADR 0010](docs/adr/0010-web-search-without-a-key.md)).
- `Provider::web_search` and `SessionBackend::web_search` (default: none), with `WebHit`;
  implemented by `Anthropic` (the `web_search` server tool) and `CliModel` (Claude Code
  `WebSearch`, Codex `--search`); `ManagedSession` and `Limited` forward it.
- `ark_runtime::web` (`ModelSearch`, `on_model`, `distiller`), `Ark::web_adapter`,
  `Ark::web_tools`.
- `ark-bench`: the `web` workload (a loopback page and a fixed search engine); the naive loop
  is offered the web too when the app turns it on.
- `examples/writing-agent` turns the web on.

### Changed
- An MCP server has 20 s to answer `initialize` and `tools/list` (`mcp::HANDSHAKE_TIMEOUT`);
  a server whose connection is dropped is stopped.
- A plugin that fails to start at open stays listed with its error instead of being skipped.

### Breaking
- `Engine::registry` no longer holds MCP plugins. Code that read or ran plugin actions
  through it uses `Engine::tools()`; `Engine::run_action` and the SDK's turns already do.
- `AgentError` has a new variant, `Plugin(String)`; a `match` over it needs an arm.
- Removed public items no caller used. Use instead: `Interaction::ark_mut` (none; configure
  through `App` before open), `Harness::budget_tokens` (the budget given to
  `Harness::budget`), `budget::WorkingSet::round_count` (none), `Registry::from_adapters`
  (`Registry::new()` plus `with`/`register`), `PendingApproval::is_closed`
  (`PendingApproval::closed().await`), `Ark::ask_simple` (`Ark::ask`, or `ark_runtime::Agent`
  for the loop without a context budget).
- `ContextReport` and `AgentSpec` have a new field, `skills`; a struct literal without
  `..Default::default()` (or `AgentSpec::new`) needs it.

## [0.7.0] - 2026-10-03

The measured runtime, phases P0 to P2, and the window that apps build on: projects as folders,
a top bar with tabs, a Settings page, Terminal, Browser and Files, and a chat that creates
agents and hands them tasks. New runtime defaults: action preloading, the ready-to-call list,
small arrays shown whole, and the planner off. They were measured live on qwen3:4b
(`bench/RESULTS.md`, P2). They were not re-measured on Claude Haiku for this release; only
preloading has a partial Haiku run (P1). On qwen3:4b, `parallel` and `team` still cost about
1.4 times the naive loop per success.

### Added
- `/agent` and `/task` in both front-ends: add, pause, resume, end and message agents, hand
  out, cancel and retry tasks. `ark_interact::orchestration::{Control, ControlOutcome,
  control, parse_agent, parse_task}`; the window's methods run the same `control`.
- `ark-bench`: the naive baseline loop (`--harness naive`, `ark_bench::naive`), orchestrated
  workloads (`Workload::team`, `suite::TeamSpec`, the `team` workload), fault injection
  (`--faults`, `--seed`, `ark_bench::faults`), record and replay (`--record`, `--replay`,
  `ark_bench::cassette`), per-run traces (`--traces`). `RunRecord.faults_injected` and
  `.replay_diverged`. See `docs/BENCH.md`.
- Action preloading, off by default: `Harness::preload(n)` (`ARK_PRELOAD_ACTIONS=n`) loads up
  to `n` actions whose name or summary matches the task's words before the first step
  (`ark_runtime::catalog::matching_actions`), saving the `load_action` round trips. On by
  default only if live runs pay for it (ROADMAP, P2).
- `ark-bench` reports record runtime settings read from the environment (`env.*`).
- Window: projects are folders. The sidebar lists projects with their chats beneath, folds
  the ones not current, and renames a project or changes its folder from its menu.
  `Interaction::{open_project, add_project, rename_project, set_project_folder,
  project_sessions}`; page methods `open_project`, `add_project`, `rename_project`,
  `project_folder`, `sessions {project}`.
- Window: a top bar with tabs for app views and buttons for app panels marked `nav`, and a
  Settings page whose sections apps register with `ark.setting` (⌘,).
- The chat creates agents and hands them tasks: in an orchestrating app each turn gets
  `Orchestrator::chat_tools()` (`agents.create`, `agents.delegate`, `agents.wait`), so a
  person asks in words instead of filling a form. `TurnOptions::tools` and `TurnTools` add
  tools to one turn, offered directly; `Ark::context_preview_with` previews them. See
  `docs/ORCHESTRATION.md`, "From the chat", and ADR 0007.
- Window: `ark.compose(text)` puts text in the composer, unsent.
- Window: Terminal, Browser and Files in every app, opened from a + menu in the top bar
  (⌃`, ⌘T, ⌘P) or by the agent's `present` (`terminal`, `browser`, `file`). The terminal is
  the project's shell in its folder; Files browses, edits and saves files inside the folder.
  Page methods `term_open`, `term_write`, `term_resize`, `term_close`, `files`, `file_read`,
  `file_write`; event `term`. A `present` the window cannot show is a toast instead of nothing.
- Whole small results, off by default: `DistillerSet::whole_below(tokens)`
  (`ARK_WHOLE_RESULT_TOKENS`) passes a result no distiller recognizes whole when it is that
  small, instead of a summary the model may have to open with `get_evidence`.

### Changed
- Switching or opening a project returns to its most recent session instead of starting a
  new one (`Interaction::set_project`).
- Window: `nav` on `ark.view` and `ark.panel` puts the view in a top-bar tab and the panel
  in the top bar's + menu, not in the sidebar. "New session" is "New chat".
- **Action preloading is on by default** (2 actions; `ARK_PRELOAD_ACTIONS=0` turns it off).
  Measured live on qwen3:4b and Claude Haiku (`bench/RESULTS.md`, P1).
- Preloading drops a match from another adapter that scores below the best match minus 1
  (one coincidental word no longer brings in a distractor), and keeps an adapter's weaker
  matches next to its strong one (find, then list).
- **The first message names the loaded actions** under `== READY TO CALL ==`, one line each
  with its summary, so a model calls them instead of loading others from the index.
  `ARK_READY_LIST=0` turns it off. Counted under the capability index in `ContextReport`.
- **The generic summary shows a small array whole** (up to 400 characters of JSON) instead
  of its count, and says how to read the rows of an array it counts (`get_evidence` with
  `match`). `ARK_INLINE_ROWS=0` restores the count only. Results with a distiller are
  unchanged. Measured live on qwen3:4b (`bench/RESULTS.md`, P2).
- **The planner is off by default** (`Harness`, `ArkBuilder`, `Orchestrator` agents,
  `BenchSettings`). Its steps cost calls on small tasks and helped none: on qwen3:4b, 42/42
  without it against 41/42, 0.0181 against 0.0189 per success (`bench/RESULTS.md`, P2
  overhead; ADR 0008). `.planner(true)` or `AgentSpec::planner(true)` turns it back on;
  `ark-bench --planner` measures it.
- `ark-bench`'s simulated model reads raw JSON results as it reads ARK's cards, and finds
  the task in a plain transcript. ARK's simulated numbers do not move.
- `bench/baseline.json` has the `team` workload (14 workloads); `bench/baseline-naive.json`
  is the naive loop on the same suite.

### Breaking
- `ark_bench::BenchSettings` has `harness`, `faults`, `cassette` and `traces`: struct
  literals add them, or end with `..Default::default()`.

### Fixed
- A task waiting on a paused agent ends as soon as it is cancelled (it noticed within 250 ms).
- A Settings section an app registers while Settings is open joins its list.

## [0.6.0] - 2026-10-03

Several agents as compositions of a few primitives, run on subscriptions first.
Guide: `docs/ORCHESTRATION.md`. Example: `examples/agent-team`.

### Added
- **`ark-orchestrate`**: agents (`AgentSpec`: identity, instructions, model, allowed tools,
  delegation permissions, parent, budget), tasks (`TaskSpec`/`TaskRecord`: objective, state,
  owner, dependencies, artifacts, budget, attempts), delegation (`agents.delegate`,
  `agents.wait`), messages (`agents.message`), lifecycle (`spawn`, `run`, `suspend`,
  `resume`, `cancel`, `terminate`, `retry`), a scheduler that respects each account's
  capacity, budgets (steps, tokens, model calls, time, delegations), crash recovery, and an
  observable `Graph` with a stored event stream (`subscribe`, `events`, `task_trace`,
  `Graph::to_mermaid`). Each agent works in its own child project; a delegated agent gets a
  brief, never the delegator's conversation.
- **Managed vendor sessions** (`ark_model::session`): `SubscriptionRuntime` gives each lane
  (agent) its own `ManagedSession`, a `Provider` that resumes the vendor session with only
  what is new, monitors its context, rotates before `max_context_tokens`, rehydrates from
  ARK's budgeted request, recovers after a crash (`SessionLedger`), and releases idle
  sessions. `CliModel` implements `SessionBackend` (Claude `--session-id`/`--resume`, Codex
  `exec`/`exec resume`). Settings: `ARK_SESSION_REUSE`, `ARK_SESSION_MAX_CONTEXT`,
  `ARK_SESSION_MAX_TURNS`, `ARK_SESSION_IDLE_S`.
- **Capacity** (`ark_model::capacity`): `Capacity`, `Limiter` and `Limited` queue calls per
  account (default 2 at a time for `claude` and `codex`, 4 otherwise;
  `ARK_<ACCOUNT>_CONCURRENCY`) and cool down after a rate or usage limit.
- **Rule sets**: `ark_core::{RuleSet, Rule, RuleBinding, RuleScope, RuleRef}`, stored and
  versioned with `ark_runtime::RuleBook` (`Ark::rule_book`), bound to a project, agent or task,
  selected per task by `ark_runtime::rules::select`, looked up with the `rules` tool
  (`RulesTool`), and traced (`HarnessEvent::Rules`, `TaskRecord.rules`). Project bindings
  apply to single-agent turns too.
- **Diagrams**: `ark_tools::diagram` (`Diagram`, `DiagramKind`, `validate`; not in `ark-core`, which names no file format) and the opt-in
  `ark_tools::diagram::Diagrams` tool (`diagram.create`, `diagram.read`) store validated
  Mermaid diagrams as `diagram` artifacts, with versions.
- `Registry::filtered` and `ark_tools::action_matches`: a per-agent view of the tools.
  `Engine::scoped`: an engine over the same store with another registry.
- `Store` typed records (`put_record`, `get_record`, `list_records`, `delete_record`) and
  event streams (`append_event`, `list_events`, `last_event`).
- `Project.parent`; front-ends list only top-level projects.
- `ark_model::Message` and `ToolDef` derive `Serialize` and `Deserialize`.
- `ark_interact::orchestration` and `App::orchestrator`: `/agents` and `/agents <task>` in
  both front-ends. Workspace protocol methods `graph` and `task_trace`, events
  `{kind: "orch"}`.
- `examples/agent-team`: a coordinator and two readers on different subscriptions.
- Orchestration from a window: `App::orchestrate(f)` builds one orchestrator per project, the
  first time the interaction works there, with an approval gate that reaches the front-end.
  Workspace protocol methods `agents`, `spawn_agent`, `submit_task`, `cancel_task`,
  `retry_task`, `suspend_agent`, `resume_agent`, `terminate_agent`, `message_agent`, `task`
  (record and timeline), `orch_events` (stored events) and `tools`. They answer while a
  conversation turn runs. `orch` events carry the timeline `line` and, for an agent's runtime
  event, the `activity` the conversation would show. See `docs/UI.md`.
- `ApprovalRequest.agent` and `.task`: an orchestrated agent's question says who asks. The
  window shows it in a tray outside the conversation, and a turn's end no longer closes it.
- `ark.view({ id, title, icon, nav, render })`: an app view in the main column, in place of
  the conversation, listed in the sidebar (`ark.openView`, `ark.showConversation`).
- Labels for ARK's own tools: "Delegating to reader-a: …", "Messaging lead", "Drawing …".
- `Ark::session_router`, `Ark::subscriptions`, `ArkBuilder::subscriptions`: the runtime
  behind single-agent managed sessions (see Changed); its state is in the store
  (`ark_runtime::StoreLedger`). An orchestrator shares the `Ark`'s runtime and capacity.
- When ARK lets a vendor session go it deletes the vendor's file for that id
  (`SessionBackend::discard`; `ARK_SESSION_KEEP_FILES=1` keeps them).
- `SubscriptionRuntime::stored` and `ModelResolver::stored_session`: the graph shows an
  agent's stored session before it runs again after a restart.
- `examples/writing-agent`: `/review <n>`, an editor and two readers per manuscript project.
- Named profiles: `OrchestratorBuilder::profile(name, summary, profile)`,
  `Orchestrator::profiles`, `AgentSpec::profile_name` (stored, unlike `AgentSpec::profile`,
  so it survives a restart and a front-end can choose it), `AgentNode.profile`. Workspace
  protocol method `profiles`; `/agents` shows an agent's profile next to its model.
- The project folder in ARK: `Engine::set_workspace`, `Interaction::workspace` and
  `::set_workspace`, `/folder [path]` in both front-ends, workspace protocol method
  `workspace` (`{path}` sets it), `ProjectSummary.workspace`.
- Connection events reach app scripts in a browser: `ark:reconnecting`, `ark:disconnected`
  (with `retry()`), `ark:connected`.
- `ark.pickFolder({ title })`: the window's own folder picker (`undefined` in a browser,
  where the page cannot see the runtime's disk).
- `ark_interact::approval_title`: the approval headline both front-ends show. The terminal
  now names the agent and task that ask ("reader-a (task t-1a2b3c4d) wants to run:"); the
  window's `approval` events carry it as `title`.

### Changed
- **Single-agent turns on a subscription keep a vendor session.** With a `claude:` or
  `codex:` model, `Ark::ask_session` resumes one managed vendor session per conversation and
  sends only what is new (median uncached input 59.3k to 37.8k in `bench/RESULTS.md`).
  `ARK_SESSION_REUSE=0` restores stateless calls.
- A CLI rate or usage limit is `ProviderError::Overloaded` (was `Api`), so the harness
  retries it after the account's cool-down. Apps that matched `Api` for it match `Overloaded`.
- Headless `-p "/command"` runs the slash command and prints its report, instead of sending
  the text to the model.
- `ark-interact` depends on `ark-orchestrate` and re-exports it (`ark_interact::ark_orchestrate`).
- An orchestrated agent's project has no folder of its own: it works in its top-level
  project's folder, read when it runs, so changing the folder moves existing agents too.
- Claude Code is told its only tool is `StructuredOutput`. With the earlier wording Sonnet
  first tried to call a host tool by name and failed: one delegation took 4 internal turns
  and 3,049 input tokens, now 2 turns and 1,384 (measured with `claude -p`, 2 runs each).
- `ContextReport.rules` and a `Rules` row in `/context`.
- Results of `rules.*` and `diagram.*` reach the model in full instead of a generic summary.
- Claude Code gets ARK's tools as bullets ("use them only inside StructuredOutput"), not
  Markdown headings. With headings Haiku gave up a one-tool task 2 of 2 times; with bullets
  it made the right call in the minimum 2 turns. Sonnet is unchanged. Probes: `bench/protocol/`.
- A delegated result clipped in the delegator's evidence card says how to read the rest.
- Claude Code: a reply that took more than 2 internal turns and asked for no tool, while
  tools were offered, means the model gave up after refused native calls; ARK asks once more
  with a one-line correction, in the same vendor session. Seen once in 9 live runs with a Haiku reader.

### Fixed
- Agents created before the project folder was chosen kept working in the old folder.
- The window opens artifacts an orchestrated agent produced (they live in its child project).
- `ark.h` sets CSS custom properties given in `style` (`{ "--hue": 200 }`).

### Breaking
- `Engine.store` is an `Arc<Store>`. Method calls are unchanged; code that moved the store
  out of an engine takes a clone of the `Arc`.
- `HarnessEvent::Rules` is a new variant: add an arm where you match the enum exhaustively.
- `ContextReport` has a `rules` field and `Project` a `parent` field: struct literals add
  them (or use `..Default::default()` / `Project::new`).
- `ark_interact::trace::EntryKind::Rules` is a new variant.
- `ApprovalRequest` has `agent` and `task` fields: struct literals add `agent: None, task: None`.
- `ProjectSummary` has a `workspace` field: struct literals add `workspace: None`.
- `ark_sdk::prelude` exports `Rule`, `RuleSet`, `RuleBinding`, `RuleScope`, `RuleBook`,
  `RuleSelection`, `Diagram` and `DiagramKind`; a glob import of another module with the same
  names becomes ambiguous.

## [0.5.0] - 2026-10-01

### Added
- Subscription models through the vendor's official CLI: providers `claude` (Claude Code,
  Claude subscription) and `codex` (Codex, ChatGPT plan), e.g. `--model claude:sonnet`. ARK
  runs the tools; the CLI's own tools are off. See `docs/OPERATIONS.md#subscriptions`.
- `ark_model::catalog()`: the backends usable on this machine (signed-in subscriptions,
  Ollama models, APIs with a key) and the command that fixes one that is not ready.
- Workspace: the model menu lists those backends and switches with one click. New protocol
  method `models`. `/model` with no argument lists them too.

### Changed
- The model chip and `Summary.model` name the model only (`ModelRouter::label`), without
  "(single tier)". `/model` still shows the routing.
- Documentation reorganized for maintainers: `AGENTS.md` (rules and change lifecycle; `CLAUDE.md`
  imports it), `ROADMAP.md` at the root (state, limits, next), `docs/RELEASING.md` (release,
  app upgrade, rollback; replaces `docs/VERSIONING.md`), diagrams in `docs/ARCHITECTURE.md`,
  provider and development environment variables in `docs/OPERATIONS.md`.
  `docs/EXTRACTION_MAP.md` is folded into `docs/ARCHITECTURE.md` (Origin).
- Comments that described the extraction history now describe the code. No library change.

## [0.4.1] - 2026-10-01

### Fixed
- `scripts/ci.sh` ran the benchmark from `./target/release` even when `CARGO_TARGET_DIR`
  pointed elsewhere, so `scripts/verify-release.sh` (which honors `CARGO_TARGET_DIR`) failed
  at its last step. Found by verifying v0.4.0 from a fresh clone. No library change.

## [0.4.0] - 2026-10-01

Production hardening, measurement, and a cheaper harness. No new front-end surface.
Before/after numbers are in `bench/RESULTS.md`; the benchmark harness is in `docs/BENCH.md`
and running ARK in production in `docs/OPERATIONS.md`.

### Added
- **`ark-bench`**: a benchmark and eval harness for any ARK application. Workloads, a metered
  provider that records every request (size by part, measured usage, latency, first token,
  prefix shared with recent requests), a simulated model whose policy reacts to what each
  request contains, JSON reports and comparisons with regression gating, and a generic suite
  of 13 workloads. `bench/at-commit.sh` builds the current bench against an earlier commit.
- Provider resilience: `ProviderError::{Status, Overloaded, Malformed}` and
  `is_transient()`; `HttpConfig` (connect, idle and request timeouts, output cap);
  `RetryPolicy` (`ARK_MODEL_RETRIES`, default 2) used by the harness; `HarnessEvent::Retry`;
  `ModelCall.retries`, `Metrics.provider_retries`.
- `Reuse { Auto, Stable, Volatile }` on `ActionDescriptor` (`.reusable()`, `.volatile()`).
- `get_evidence` takes `match` and `offset`; `ark_runtime::evidence`.
- Context reports for every model call: `ContextReport.role`, `model_output`,
  `action_schemas`; the planner, critic and forced answer emit one.
- `Session::begin_turn` / `fail_turn`, `Turn.{incomplete, error, pid}`,
  `Engine::recover_interrupted`, `Invocation.pid`, `session::INTERRUPTED`.
- `ark_interact::logging` (`ARK_LOG`, file or stderr), `TraceMode` (`ARK_TRACE`),
  `TRACES_KEPT`; `Store::{project_stats, session_text_chars, prune_turn_traces,
  list_running_invocations}`.
- `TurnOptions::present`, `Harness::presentation`, `Interaction::set_presentation`,
  `Ark::context_preview_for`.
- `Usage::cache_write_tokens`, `Usage::uncached()`, `Metrics.cache_write_tokens`.
- Events: `HarnessEvent::Stall`, `ModelCall.first_token_ms`, `ToolResult.raw_tokens`.
- `scripts/ci.sh`, `scripts/check-version.sh`, `scripts/verify-release.sh`,
  `.github/workflows/ci.yml`.

### Breaking
- `ActionDescriptor::reusable: bool` is replaced by `reuse: Reuse`. `.reusable()` still
  marks an action `Stable`.
- `Selection` keeps `text` and `line`; `address`, `symbol` and `function` become named
  `marks` (flattened in JSON, so `{"address": "0x1000"}` still parses). Use
  `Selection::mark(name)`.
- The runtime tools offered by default are `load_action`, `get_evidence`, `search_evidence`
  and `record_state`. `list_actions` and `record_note` are no longer offered (still handled);
  `present` is offered only when the front-end can present.
- Request layout: the working state is the last message of each request instead of part of
  the system prompt; the system prompt is fixed for a turn and ordered instructions, index,
  project; loaded tools keep their load order; artifacts are listed as `art:<12 hex>`, at
  most 12. Default prompt text changed accordingly (a MINOR behavior change by our policy;
  in 0.x it ships with the breaking release).
- Anthropic requests carry `cache_control` breakpoints and merge consecutive messages of
  one role; the default output cap is 8192 (was 2048). Ollama sends `num_predict` (4096).
- New fields on `HarnessEvent::ModelCall` and `ToolResult`, new variants `Retry` and `Stall`:
  exhaustive matches need the new arms.
- The default activity labeler no longer treats `process`, `function` or `symbol` arguments
  as the subject.
- A tool call whose arguments are not valid JSON is `ProviderError::Malformed`, not `{}`.

### Fixed
- The stall guard counted every retrieval as progress, so a model repeating one search ran
  to the step limit.
- A read after a write in the same turn could be served the stale first result.
- A short artifact id and the full id were different calls to the dedup check.
- `get_evidence` could not reach rows past the first 40 of a large output.
- With no output cap and Ollama's context shifting, one degenerate reply ran for over 20
  minutes; there was no request or idle timeout on any provider.
- The common distiller summarized any `*.read` / `*.write` / `*.list` action as a file
  operation and dropped its fields (`notes.read` became "read  (0 lines)").
- The working-state digest showed the oldest six items of each section, not the newest.
- After every turn the workspace loaded the whole transcript and every stored tool output to
  count them; memory and turn time grew with each turn.
- A turn killed mid-run, or ending in an error, vanished from the transcript; a tool call
  killed mid-run left no record.
- The browser event stream reconnected every few seconds forever, and a reconnect during a
  turn could lose or repeat events.
- The HTTP server spun when `accept` kept failing.
- Warnings (for example a plugin that failed to load) went nowhere: no logger was installed.
- A reply that writes a tool call as text (`record_state({...})`) is no longer taken as the
  final answer: the model is told once that nothing ran and asked again. With the working
  state as the last message, qwen3:4b did this in 4 of 39 live runs.

## [0.3.0] - 2026-09-30

An interaction layer both front-ends share, and a graphical workspace on it.

### Added
- **`ark-interact`**: the layer between the runtime and any front-end. `App` (an app described
  once), `Interaction` (project, session, approvals, turns, views), `Command` / `Reply` /
  `Effect`, structured `Report`s (`Block`, `Table`, `Tone`, ...), `Labels` / `ToolLabeler` /
  `ActivityLabels`, `Activity`, `trace` (`TurnRecord`, `TurnRecorder`, `interpret`), `inspect`
  (context, usage with optional `Pricing` / `ARK_PRICE`, working state, sessions) and
  `ChannelApprover`. Generic commands gain `/rename` and `/project`.
- **`ark-ui`**: the graphical workspace. `ArkUi` builder (accent, logo, welcome, suggestions,
  assets, scripts, stylesheets, handlers), `Host` with a `call` protocol and an event stream,
  a Tauri window (feature `desktop`, default) and a loopback HTTP server with a per-run token.
  The page's extension API (`window.ark`): panels, artifact viewers, tool renderers, actions,
  status lines, events. See `docs/UI.md`.
- Steering: `Steering`, `TurnOptions::steer`, `Harness::steering`. A message sent while the
  agent works reaches the model at the next step; one that arrives too late is returned in
  `HarnessOutcome::steered` for the next turn. `HarnessEvent::Steered`, `Turn::steered`.
- `Usage::cached_tokens` (Anthropic cache reads, OpenAI `cached_tokens`), summed in `Metrics`
  and `SessionUsage`.
- `HarnessEvent::ToolResult::context_tokens` and `ContextReport::retrieved`: what a result
  added to the context, and evidence fetched on demand shown apart from tool results.
- Sessions: `Session::set_title`, `rename`, `transcript_page`; a `turn_traces` store table
  (`put_turn_trace`, `get_turn_trace`), so a stored turn replays as it ran.
- `Ark::shared_engine()`: read-only store access while a turn runs.
- `HarnessEvent` is `Deserialize`.
- Page tests (`crates/ark-ui/tests/page.rs`): the real page in WebKit, opt-in with
  `ARK_UI_PAGE_TESTS=1`. A neutrality test covering the runtime's code as well as the
  front-end layers.

### Breaking
- `ark-cli` renders `ark-interact` and holds no command logic. `ArkCli::new(app)` replaces
  `ArkCli::builder()`; the agent, commands, labels and status move to `App`. `Command::run`
  takes `&mut Interaction` and returns `Reply`; `CommandContext` and `CommandOutcome` are gone.
  `ToolRenderer` is now `ark_interact::ToolLabeler`.
- `ark-cli` keys: while the agent works, enter steers and tab queues (enter used to queue).
- New `HarnessEvent` variant `Steered`; `ToolResult` gains `context_tokens`;
  `HarnessOutcome` gains `steered`. Exhaustive matches need the new arm.
- `Ark` holds its `Engine` in an `Arc`.

### Fixed
- A failed result is no longer reused. Dedup served a failed call's card back as "reused
  prior evidence", so a retry after a timeout or a missing tool never ran again. Only a
  successful result is reused; a failure runs again, and repeating the same failure counts as
  no progress for the stall guard.
- Cancelling a tool call kills its whole process group. Before, a shell's children (for
  example the `sleep` in `sh -c "sleep 30"`) outlived the cancelled call.
- An `artifact` argument given as a short id (`art:dc3b0c93c72c`), a prefix or a name is
  resolved to the full id before the adapter sees it. The model is shown short ids, so its
  calls used to fail with "artifact not found".
- `-p` printed the answer twice after the model narrated before a tool call (the final
  answer was compared with all streamed text, narration included).
- Default activity labels no longer carry domain verbs; "Showing show …" and "1 model calls"
  wording.

## [0.2.0] - 2026-09-30

The interactive shell, and what the runtime needed to support it.

### Added
- **`ark-cli`**: the interactive terminal shell every ARK app opens into. Streaming output,
  semantic activity lines, an approval menu, esc/ctrl+c to stop, input history and multiline
  editing (reedline), sessions and `--resume`, generic slash commands (`/context`, `/usage`,
  `/trace`, `/state`, `/compact`, ...), consumer commands, labels, themes and status sections,
  and a headless `-p` / `--json` / `--events` mode. See `docs/CLI.md`.
- `Provider::complete_streaming` with native streaming for Anthropic, OpenAI and Ollama. The
  default implementation emits the full text once, so every provider works.
- `ApprovalGate`, `Approver`, `ApprovalRequest`, `ApprovalDecision`, `FixedApprover`, and
  `AgentProfile::approval_classifier`: ask a human before `Mutate` actions and remember
  "allow for this session" per approval class.
- `CancelToken` and `Harness::cancel`: cooperative cancellation; `HarnessOutcome::cancelled`.
- `ContextReport`, per-request `HarnessEvent::Context`, and `Harness::preview_context`.
- `Session` (with `CarryPolicy`, `Turn`, `SessionRecord`, `SessionUsage`, `CompactReport`):
  stored conversations with a bounded carry-over, `Session::compact`, and store tables
  `sessions` / `session_turns`. `ResearchState::compact`.
- SDK: `Ark::start_session`, `open_session`, `latest_session`, `ask_session`,
  `context_preview`, `harness`, `router`, `set_router`, `settings`, `find_or_create_project`,
  `ArkBuilder::engine`, `TurnOptions`.
- `ActionDescriptor::reusable`: results that stay valid across turns.
- `ARK_PROVIDER=mock` with `ARK_MOCK_SCRIPT` (and `ARK_MOCK_DELAY_MS`) replays a scripted model
  for end-to-end tests of front-ends. `MockProvider::with_fallback`, `with_chunk_delay`.

### Breaking
- `HarnessEvent` is owned (`String`/`Value` fields instead of borrows), `Clone` and
  `Serialize`, and has new variants: `Step`, `Context`, `TextDelta`, `ModelCall`,
  `ApprovalRequested`, `ApprovalResolved`, `Cancelled`. `ToolCall` gains `id`; `ToolResult`
  gains `id`, `invocation`, `duration_ms`, `error`; `Answer` gains `streamed`. Match arms that
  bind fields need `..`.
- `HarnessOutcome` gains `cancelled`.
- `ArkBuilder` reads `ARK_CTX_BUDGET` for its default budget, as `Harness::new` already did.

### Fixed
- Consumer distillers now run before ARK's common distiller, as `docs/EXTENSION.md` always
  said. Before, a domain `list` or `read` summary was shadowed by the generic one.
- Evidence is only reused across turns for inputs that cannot change (a content-addressed
  `artifact`, or a `reusable` action). A workspace file read in an earlier session is no
  longer served stale. Within a turn, identical reads are still reused. `Mutate` calls are
  never deduplicated.

## [0.1.3] - 2026-09-30

### Added
- `HarnessOutcome::grounded()`: true when the answer cites at least one piece of evidence.
  A convenience for consumers that gate on grounding.

## [0.1.2] - 2026-09-30

### Added
- `ingest_bytes` now also indexes an `ArtifactKind::Other(_)` artifact for full-text search
  when its bytes are valid UTF-8 (previously only `is_textual()` kinds were indexed). Lets a
  consumer's text-bearing domain format (a plist, a JSON trace, an outline) be searchable
  without ARK knowing the format. Binary `Other` bytes fail the UTF-8 guard and are skipped.

### Breaking
- `AcquisitionProvider` is now an **async** trait (`find`/`propose`/`acquire` are `async fn`),
  since acquiring a provider is inherently I/O (probe, install, connect). Refines the seam
  introduced in 0.1.1 before it ships in a released consumer.

## [0.1.1] - 2026-09-30

### Added
- **Capability-acquisition seam** (async `AcquisitionProvider` trait, `AcquisitionResult`), injected
  via `AgentProfile::acquisition`. When a profile supplies one, the runtime enables the
  `find_capability` / `propose_capability` / `acquire_capability` meta-tools and dispatches to
  it (acquisition gated by the same approval as a `Mutate` action). Previously these meta-tools
  were stubbed as "not enabled". Mirrors the existing `KnowledgeProvider` seam and stays
  domain-agnostic (a security agent installs a disassembler; a writing agent could wire a
  thesaurus). Discovered while migrating the security workbench onto ARK.
- **`HarnessEvent::Capability { action, detail }`**: emitted when an acquisition meta-tool
  runs, so a UI can surface it. This is additive; match arms should already carry a `_ =>`.

## [0.1.0] - 2026-09-30

### Added
- Initial extraction of a domain-agnostic agent runtime from a security-research workstation.
- Crates: `ark-core`, `ark-model`, `ark-store`, `ark-tools`, `ark-runtime`, `ark-sdk`.
- Two agent loops (`Agent`, `Harness`) with a managed context budget, model routing,
  deterministic distillation, progressive tool disclosure, a persistent working state +
  investigation graph, a self-check + critic, an approval gate, and full metrics.
- Model providers: Anthropic, OpenAI(-compatible), Ollama, and a scriptable Mock.
- Out-of-process tools via an MCP plugin bridge.
- `AgentProfile` as the single injection point for domain persona, capabilities, distillers,
  and knowledge.
- Example agents: `minimal-agent`, `writing-agent`.
- Docs: README, architecture, extension guide, versioning, roadmap, extraction map.

The security-specific vocabularies of the source (a fixed capability enum, binary/RE artifact
kinds, typed RE/network evidence families, the security persona and distillers) were removed
from the core and made consumer-supplied.
