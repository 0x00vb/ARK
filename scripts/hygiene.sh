#!/bin/sh
# Locks the rules the cleanup set. Each rule is a search that must find nothing outside its home.
# A violation prints one line: file:line: the rule. Runs in a few seconds; scripts/ci.sh runs it.
#
#   scripts/hygiene.sh
#
# Rule text for agents: the "Code rules" table in AGENTS.md.
set -eu
cd "$(dirname "$0")/.."
export LC_ALL=C

# Allowlists. One entry per line: "path|text on the line|reason". An empty text allows the file.
# An entry with "debt" in its reason is a known miss to fix, not a home. Delete it with the fix.

# Rule 3: helpers defined outside ark_os::time and ark_os::text.
ALLOW_HELPERS='
crates/ark-orchestrate/src/brief.rs||clip trims, then calls ark_os::text::cut
crates/ark-model/src/cli.rs||clip fixes the width at 300, then calls ark_os::text::cut
crates/ark-runtime/src/approval.rs||clip flattens newlines to a return mark
crates/ark-runtime/src/budget.rs||clip collapses whitespace
crates/ark-runtime/src/skills.rs||clip keeps the ellipsis inside the length
crates/ark-runtime/src/evidence.rs||clip appends a truncation note for the model
crates/ark-interact/src/groups.rs||clip ends with three dots
crates/ark-browser/src/accounts.rs||now_ms is the clock seam of a trait, faked in tests
crates/ark-ui/src/host/placed.rs||debt: same meaning as ark_os::time::now_ms
crates/ark-orchestrate/tests/chat_mode.rs||debt: same body as ark_os::time::now_ms
crates/ark-ui/tests/attention.rs||debt: same body as ark_os::time::now_ms
'

# Rule 4: state words in the page outside js/state.js.
ALLOW_PAGE='
crates/ark-ui/web/js/processes.js|p.state === "running"|a process of the Processes list, not a task, agent or schedule
crates/ark-ui/web/js/conversation.js|row.dataset.status === "running"|a tool call row in a chat, not a task
crates/ark-ui/web/js/conversation.js|c.status !== "running"|a tool call in a chat, not a task
crates/ark-ui/web/js/recent.js|row.mark === "asking"|mark is the attention word of a row, not a state
crates/ark-ui/web/js/app.js|item.mark === "asking"|mark is the attention word of a row, not a state
crates/ark-ui/web/js/sidebar.js|mark === "asking"|mark is the attention word of a row, not a state
crates/ark-ui/web/js/sidebar.js|this.mark(entry) === "asking"|mark is the attention word of a row, not a state
crates/ark-ui/web/js/now.js|c.mark !== "asking"|mark is the attention word of a row, not a state
crates/ark-ui/web/js/destination.js|c.mark === "asking"|mark is the attention word of a row, not a state
crates/ark-ui/web/js/board.js|t.state === "running"|debt: a task state word, send it from state_view.rs
'

# Rule 8: functions over 200 lines today, "path|name|lines". Only lower a number or delete a line.
ALLOW_LONG='
crates/ark-bench/src/workload.rs|run|211
crates/ark-computer/src/lib.rs|run|295
crates/ark-files/src/formula.rs|call|297
crates/ark-interact/src/team.rs|check|397
crates/ark-interact/src/team.rs|apply|212
crates/ark-interact/src/trace.rs|entry|235
crates/ark-interact/src/work.rs|view|203
crates/ark-orchestrate/src/conversation_tests.rs|work_contexts_isolate_state_and_explicit_files_and_survive_reopen_and_compaction|219
crates/ark-orchestrate/src/orchestrator.rs|load|273
crates/ark-orchestrate/src/orchestrator.rs|spawn_record_of|222
crates/ark-orchestrate/src/orchestrator.rs|attempt|797
crates/ark-orchestrate/src/orchestrator/admission.rs|try_admit_work_context|444
crates/ark-orchestrate/src/tools.rs|run|469
crates/ark-runtime/src/harness.rs|ask_inner|1247
crates/ark-runtime/src/harness.rs|handle_meta|237
crates/ark-store/src/lib.rs|compare_put_records_impl|393
crates/ark-ui/src/desktop.rs|run|211
crates/ark-ui/src/host.rs|apply_client_mutation|353
crates/ark-ui/src/host.rs|resource_basics|590
crates/ark-ui/src/host.rs|resource_work|385
crates/ark-ui/src/host.rs|resource_more|515
crates/ark-ui/src/host.rs|own_call|1208
crates/ark-ui/src/host.rs|chat_call|364
crates/ark-ui/src/host/copying.rs|copy_call|275
crates/ark-ui/src/host/copying.rs|place_bring|267
crates/ark-ui/src/host/held.rs|held_route|550
crates/ark-ui/src/native_push.rs|http_registration_surface|250
crates/ark-ui/src/serve.rs|handle|2326
'

# Rule 9: classes of web/app.css that no file names whole, "class|reason". "x-*" allows a prefix.
ALLOW_CSS='
status-*|built as status-${c.status} in js/conversation.js
tone-*|built as tone-${tone} in js/conversation.js
tk-*|built as tk-${cls} in js/highlight.js
market-state|used by ark-desktop ui (blender.js, games.js, design/plugin.mjs)
settings-add|used by ark-desktop ui/models.js
game-plugin-actions|used by ark-desktop ui (games.js, blender.js, kits.js)
game-plugin-connect|used by ark-desktop ui/games.js
auto-icon|sized with the icon buttons; the controls tests of ARK and ark-desktop measure it
work-questions|the docked box of questions pane.js takes from a view; project-work.test.mjs builds it
'

fails=0
report() {
  if [ -n "$1" ]; then
    printf '%s\n' "$1"
    fails=$(( fails + $(printf '%s\n' "$1" | wc -l) ))
  fi
}

# scan RULE REGEX ALLOW FILE...: print file:line: RULE for each matching line not allowed.
# In a Rust file, SKIP_TESTS=1 stops at a #[cfg(test)] block (not at `#[cfg(test)] mod x;`).
scan() {
  rule=$1 re=$2 allow=$3
  shift 3
  printf '%s\n' "$@" | tr '\n' '\0' | RE="$re" RULE="$rule" ALLOW="$allow" SKIP_TESTS="${SKIP_TESTS:-}" xargs -0 awk '
    BEGIN {
      re = ENVIRON["RE"]; n = split(ENVIRON["ALLOW"], lines, "\n"); m = 0
      for (i = 1; i <= n; i++) if (lines[i] != "") { split(lines[i], p, "|"); m++; apath[m] = p[1]; atext[m] = p[2] }
    }
    FNR == 1 { skip = 0; pending = 0 }
    ENVIRON["SKIP_TESTS"] != "" {
      if (pending) { pending = 0; if ($0 !~ /^(pub(\([a-z]+\))? )?mod [a-z_0-9]+;/) skip = 1 }
      if ($0 ~ /^#\[cfg\(test\)\]/) pending = 1
      if (skip) next
    }
    $0 ~ /^[[:space:]]*\/\// { next }
    $0 ~ re {
      for (i = 1; i <= m; i++) if (apath[i] == FILENAME && (atext[i] == "" || index($0, atext[i]))) next
      printf "%s:%d: %s\n", FILENAME, FNR, ENVIRON["RULE"]
    }' | sort -u
}

rust_src=$(find crates examples -name '*.rs' -not -path '*/target/*' -not -path '*/tests/*' -not -path '*/benches/*' -not -name '*_tests.rs' 2>/dev/null)
rust_all=$(find crates examples -name '*.rs' -not -path '*/target/*' 2>/dev/null)

# 1. A task changes state only through TaskRecord::apply (record.rs).
# shellcheck disable=SC2086
report "$(SKIP_TESTS=1 scan "task state is written outside crates/ark-orchestrate/src/record.rs: use TaskRecord::apply" \
  '(\.state[[:space:]]*=[[:space:]]*TaskState::|state:[[:space:]]*TaskState::|task\.record\.state[[:space:]]*=[^=])' \
  'crates/ark-orchestrate/src/record.rs|' $rust_src)"

# 2. A work item changes column only through WorkItem::apply (board.rs).
# shellcheck disable=SC2086
report "$(SKIP_TESTS=1 scan "work item state is written outside board.rs: send a WorkEvent to WorkItem::apply" \
  '(\.state[[:space:]]*=[[:space:]]*WorkState::|state:[[:space:]]*WorkState::)' \
  'crates/ark-orchestrate/src/board.rs|' $rust_src)"
report "$(awk '
  /^#\[cfg\(test\)\]/ { exit }
  /^[[:space:]]*(pub(\([a-z]+\))? )?fn [a-z_0-9]+/ { name = $0; sub(/.*fn /, "", name); sub(/[^a-z_0-9].*/, "", name) }
  /^[[:space:]]*\/\// { next }
  /\.state[[:space:]]*=[^=]/ && !/= Some\(/ && name != "apply" {
    printf "%s:%d: work item state is written outside WorkItem::apply\n", FILENAME, FNR
  }' crates/ark-orchestrate/src/board.rs)"

# 2b. A stored turn's end (cancelled, incomplete, error, pid, pid_start, ran_out) is written only
# in Turn::begin and Turn::apply (session.rs). The fields are private, so no other file can.
report "$(awk '
  /^#\[cfg\(test\)\]/ { exit }
  /^[[:space:]]*(pub(\([a-z]+\))? )?fn [a-z_0-9]+/ { name = $0; sub(/.*fn /, "", name); sub(/[^a-z_0-9].*/, "", name) }
  /^[[:space:]]*\/\// { next }
  (/\.(cancelled|incomplete|ran_out|pid|pid_start|error)[[:space:]]*=[^=]/ || /^[[:space:]]*(cancelled|incomplete|ran_out|pid|pid_start):[[:space:]]*(true|false|None|Some\()/) && name != "apply" && name != "begin" {
    printf "%s:%d: a turn end is written outside Turn::apply: use OutcomeEvent\n", FILENAME, FNR
  }' crates/ark-runtime/src/session.rs)"

# 2c. A chat's running slot is filled only in Host::start_turn_with and freed only in
# host/turn.rs `end`: the turn's state moves by TurnEvent there.
# The check is a heuristic on the guard names it matches, not a proof.
# shellcheck disable=SC2046
report "$(awk '
  FNR == 1 { name = "" }
  /^[[:space:]]*(pub(\([a-z]+\))?[[:space:]]+)?(async[[:space:]]+)?fn[[:space:]]+[a-z_0-9]+/ { name = $0; sub(/.*fn[[:space:]]+/, "", name); sub(/[^a-z_0-9].*/, "", name) }
  /^[[:space:]]*\/\// { next }
  (/\*[A-Za-z_.()]*running[A-Za-z_.()]*[[:space:]]*=[^=]/ || /Some\(Running[[:space:]]*\{/ || /running[A-Za-z_.()]*\.(take|replace)\(/) && name != "start_turn_with" {
    printf "%s:%d: a chat slot is written outside start_turn_with and host/turn.rs: use TurnEvent\n", FILENAME, FNR
  }' crates/ark-ui/src/host.rs $(find crates/ark-ui/src/host -name '*.rs' -not -name turn.rs))"

# 3. One home for now_ms and clip: ark_os::time and ark_os::text.
# shellcheck disable=SC2086
report "$(scan "now_ms or clip defined again: call ark_os::time::now_ms or ark_os::text::clip" \
  'fn[[:space:]]+(now_ms|clip)[[:space:]]*[(<]' \
  "$ALLOW_HELPERS
crates/ark-os/src/time.rs|
crates/ark-os/src/text.rs|" $rust_all)"

# 3b. One home for HTTP clients: a plain reqwest client reads every certificate of the computer
# again, about 100 ms each time.
# shellcheck disable=SC2086
report "$(scan "a reqwest client made outside ark-os: start from ark_os::http::builder or client" \
  'reqwest::Client::(new|builder)\(' \
  'crates/ark-os/src/http.rs|' $rust_src)"

# 3c. One home for a test's browser: tests/web/browser.mjs starts it, and again when it hangs.
# shellcheck disable=SC2046
report "$(scan "a test browser started outside browser.mjs: import webkit or engine from it" \
  'playwright-core' \
  'crates/ark-ui/tests/web/browser.mjs|' $(git ls-files 'crates/ark-ui/tests/web/*.mjs'))"

# 4. The page keeps no state tables: the runtime sends the state view (state_view.rs, js/state.js).
page=$(find crates/ark-ui/web/js -name '*.js' -not -name state.js)
# shellcheck disable=SC2086
report "$(scan "state words in the page: use viewOf from js/state.js, the runtime sends the words" \
  '(\[("(done|failed|cancelled|running|waiting|asking|queued|pending|suspended)",? ?)+\]|(===|!==)[[:space:]]*"(running|asking)"|"(running|asking)"[[:space:]]*(===|!==))' \
  "$ALLOW_PAGE" $page)"

# 5. Writing rule: no em or en dashes in the docs.
# shellcheck disable=SC2046
report "$(grep -nE '—|–' AGENTS.md $(find docs -name '*.md') 2>/dev/null |
  awk -F: '{ printf "%s:%s: em or en dash in a doc: use a period, comma, colon or parentheses\n", $1, $2 }')"

# 6. A link's state is written only by Followed::apply (links.rs), and a tunnel's only by apply
# (tunnel.rs). The search is a heuristic: a write through a guard binding (`let mut g = ...; *g = ...`)
# is not seen.
report "$(awk '
  /^#\[cfg\(test\)\]/ { exit }
  /^[[:space:]]*(pub(\([a-z]+\))? )?(async )?fn [a-z_0-9]+/ { name = $0; sub(/.*fn /, "", name); sub(/[^a-z_0-9].*/, "", name) }
  /^[[:space:]]*\/\// { next }
  /&mut \*[a-z_.]*state\.lock\(\)|\*[a-z_.]*state\.lock\(\)(\.unwrap\(\))?[[:space:]]*=[^=]/ && name != "apply" {
    printf "%s:%d: a link state is written outside Followed::apply: send an Event\n", FILENAME, FNR
  }' crates/ark-interact/src/links.rs)"
report "$(awk '
  /^#\[cfg\(test\)\]/ { exit }
  /^[[:space:]]*(pub(\([a-z]+\))? )?(async )?fn [a-z_0-9]+/ { name = $0; sub(/.*fn /, "", name); sub(/[^a-z_0-9].*/, "", name) }
  /^[[:space:]]*\/\// { next }
  /send_replace\(|send_modify\(|send_if_modified\(|tx\.send\(/ && name != "apply" {
    printf "%s:%d: a tunnel state is written outside apply: send a TunnelEvent\n", FILENAME, FNR
  }' crates/ark-reach/src/tunnel.rs)"

# 7. The words of an ark-client error are read in one place: Failure::said in ark-client's lib.rs.
# Everywhere else asks the kind (`downcast_ref::<Failure>()`), never the text.
# shellcheck disable=SC2086
report "$(SKIP_TESTS=1 scan "ark-client error words matched outside crates/ark-client/src/lib.rs: use ark_client::Failure" \
  '(contains|starts_with|ends_with|strip_prefix)\([^)]*"[^"]*(the ARK runtime at|cannot reach the ARK runtime|answered HTTP|closed the event stream|refused the access token|unknown method|cannot drive ARK)' \
  'crates/ark-client/src/lib.rs|' $rust_src)"
# shellcheck disable=SC2086
report "$(SKIP_TESTS=1 scan "a link's read timing out is the TimedOut type (links.rs): ask the kind, never the text" \
  '(contains|starts_with|ends_with|strip_prefix)\([^)]*"timed out|==[[:space:]]*"timed out"' \
  '' $rust_src)"

# Rule: the page's text sizes and corners come from one scale, whole pixels only.
report "$(scan 'a text size or a corner off the scale' \
  'font-size:[[:space:]]*([0-9]*\.[0-9]+|[0-9]|10|18|19|2[1-35-9]|[3-9][0-9])px|border-radius:[[:space:]]*([013579]|1[135789]|2[013-9]|[3-9][0-9])px' \
  '' crates/ark-ui/web/app.css)"

# 8. A function over 200 lines does not grow, and no new one appears. The end of a function is
# the first closing brace at its own indent, which holds for rustfmt output.
long_functions() {
  ALLOW="$ALLOW_LONG" node - <<'JS'
const fs = require("fs");
const allow = {};
for (const line of process.env.ALLOW.split("\n").filter(Boolean)) {
  const [path, name, lines] = line.split("|");
  (allow[`${path}|${name}`] ||= []).push(Number(lines));
}
const found = {};
for (const crate of fs.readdirSync("crates")) {
  const src = `crates/${crate}/src`;
  if (!fs.existsSync(src)) continue;
  for (const file of fs.readdirSync(src, { recursive: true })) {
    if (!file.endsWith(".rs")) continue;
    const path = `${src}/${file.replaceAll("\\", "/")}`;
    const text = fs.readFileSync(path, "utf8").split(/\r?\n/);
    for (let i = 0; i < text.length; i++) {
      const start = /^(\s*)(?:pub(?:\([^)]*\))? )?(?:(?:const|async|unsafe|extern "[^"]*") )*fn (\w+)/.exec(text[i]);
      if (!start) continue;
      let open = i;
      while (open < text.length - 1 && !/[{;}]\s*(\/\/.*)?$/.test(text[open])) open++;
      if (!/\{\s*(\/\/.*)?$/.test(text[open])) continue;
      let end = open + 1;
      while (end < text.length && text[end] !== `${start[1]}}`) end++;
      const lines = end - i + 1;
      if (lines > 200) (found[`${path}|${start[2]}`] ||= []).push({ lines, at: `${path}:${i + 1}` });
    }
  }
}
for (const key of new Set([...Object.keys(allow), ...Object.keys(found)])) {
  const [path, name] = key.split("|");
  const listed = (allow[key] || []).sort((a, b) => b - a);
  const now = (found[key] || []).sort((a, b) => b.lines - a.lines);
  for (let i = 0; i < Math.max(listed.length, now.length); i++) {
    const was = listed[i], is = now[i];
    if (!is) console.log(`${path}: ${name} is not over 200 lines any more: delete its line from ALLOW_LONG`);
    else if (!was) console.log(`${is.at}: ${name} has ${is.lines} lines, over 200: split it`);
    else if (is.lines > was) console.log(`${is.at}: ${name} grew from ${was} to ${is.lines} lines: a long function may not grow`);
    else if (is.lines < was) console.log(`${is.at}: ${name} is down to ${is.lines} lines: lower its ${was} in ALLOW_LONG`);
  }
}
JS
}
found=$(long_functions)
report "$found"

# 9. Every class web/app.css styles is named by some page, script or Rust source. A name in a
# test does not count.
unnamed_classes() {
  ALLOW="$ALLOW_CSS" node - <<'JS'
const fs = require("fs");
const sheet = "crates/ark-ui/web/app.css";
const allow = process.env.ALLOW.split("\n").filter(Boolean).map((l) => l.split("|")[0]);
const named = new Set();
for (const file of fs.readdirSync("crates", { recursive: true })) {
  const path = file.replaceAll("\\", "/");
  if (!/\.(js|mjs|html|rs)$/.test(path) || /(^|\/)(tests|target|node_modules)\//.test(path)) continue;
  for (const word of fs.readFileSync(`crates/${path}`, "utf8").match(/[\w-]+/g) || []) named.add(word);
}
// Comments, strings and url() hold dots that are not classes; the line count stays.
const blank = (m) => m.replace(/[^\n]/g, " ");
const css = fs.readFileSync(sheet, "utf8").replace(/\/\*[\s\S]*?\*\/|url\([^)]*\)|"[^"\n]*"|'[^'\n]*'/g, blank);
const seen = new Set();
for (const selector of css.matchAll(/[^{};]+(?=\{)/g)) {
  for (const found of selector[0].matchAll(/\.(-?[A-Za-z_][\w-]*)/g)) {
    const name = found[1];
    if (seen.has(name) || named.has(name)) continue;
    seen.add(name);
    if (allow.some((a) => (a.endsWith("*") ? name.startsWith(a.slice(0, -1)) : name === a))) continue;
    const line = css.slice(0, selector.index + found.index).split("\n").length;
    console.log(`${sheet}:${line}: no file names the class .${name}: delete it or add it to ALLOW_CSS`);
  }
}
JS
}
found=$(unnamed_classes)
report "$found"

if [ "$fails" -gt 0 ]; then
  printf 'hygiene: %s violation(s). The rules are in AGENTS.md, "Code rules".\n' "$fails"
  exit 1
fi
echo "hygiene: ok"
