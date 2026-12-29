#!/bin/sh
# The checks a release must pass, in order. CI runs this; so can you.
# Every step runs even when an earlier one fails; the end lists each failed step and exits 1.
#
#   scripts/ci.sh            # fmt, clippy, tests, release build, version, simulated bench
#   ARK_UI_PAGE_TESTS=1 scripts/ci.sh   # also the WebKit page tests (needs Node + Playwright)
set -eu
cd "$(dirname "$0")/.."

# Each step reports how long the one before it took, so the slow one is named by every run.
ci_started=$(date +%s)
step_name=
step_started=$ci_started
step_end() {
  [ -z "$step_name" ] || printf '   %s: %ss\n' "$step_name" "$(( $(date +%s) - step_started ))"
}
step() {
  step_end
  step_name=$*
  step_started=$(date +%s)
  printf '\n== %s\n' "$*"
}
rm -f "${CARGO_TARGET_DIR:-target}/ci-passed-tree"
# The gate reads no symbols and builds once. Without them its target directory stays small, and
# macOS, which scans every new program before its first start, has less to read.
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_STRIP=symbols
# The tests bring their own agent programs. The ones installed on this computer take seconds to
# answer, longer than ARK waits for them.
export ARK_CLAUDE_BIN=/no-claude ARK_CODEX_BIN=/no-codex ARK_OPENCODE_BIN=/no-opencode
# No test fetches a browser from the internet (ADR 0177). The live fetch test is run by hand.
export ARK_BROWSER_GET=off
failed=
run() {
  "$@" || failed="$failed
   $step_name"
}

step "format"
run cargo fmt --all --check

step "generated protocol contract"
run scripts/protocol.sh

step "docs match the code"
run node scripts/docs-crates.mjs --check

step "hygiene"
run sh scripts/hygiene.sh

step "version and release state"
run scripts/check-version.sh

if [ "$(uname -s)" = Darwin ]; then
  step "macOS 11 consumer deployment target"
  # In a directory of its own: the variable makes cargo rebuild what the next steps share.
  run env MACOSX_DEPLOYMENT_TARGET=11.0 CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/macos-11" \
    cargo check -p ark-computer --locked
fi

step "clippy (warnings are errors)"
run cargo clippy --workspace --all-targets --locked -- -D warnings

page_tests=${ARK_UI_PAGE_TESTS:-}
unset ARK_UI_PAGE_TESTS
# Each page test opens its own WebKit against its own port, so they run side by side.
page_jobs=${ARK_PAGE_TEST_JOBS:-4}
# cargo-nextest runs the tests of every crate side by side (.config/nextest.toml); cargo test runs
# one test program after another.
if cargo nextest --version >/dev/null 2>&1; then
  step "tests"
  run cargo nextest run --workspace --locked ${RUST_TEST_THREADS:+--test-threads "$RUST_TEST_THREADS"}
  step "doc tests"
  run cargo test --workspace --locked --doc
  # --workspace: the same programs the step above built, not a second build with other features.
  page_scenarios() {
    cargo nextest run --workspace --locked --test-threads "$page_jobs" \
      -E 'package(ark-ui) & (binary(page) | (kind(lib) & test(desktop_notification)))'
  }
else
  step "tests"
  run cargo test --workspace --locked ${RUST_TEST_THREADS:+-- --test-threads "$RUST_TEST_THREADS"}
  page_scenarios() {
    status=0
    cargo test -p ark-ui --test page --locked -- --test-threads 1 || status=$?
    cargo test -p ark-ui --lib --locked desktop_notification || status=$?
    return "$status"
  }
fi

# The release build has its own lock and the page tests leave most cores idle: both run at once.
release_log=$(mktemp)
cargo build --workspace --release --locked --jobs "${ARK_RELEASE_JOBS:-10}" >"$release_log" 2>&1 &
release_build=$!
killtree() {
  for child in $(pgrep -P "$1" 2>/dev/null); do killtree "$child"; done
  kill "$1" 2>/dev/null || :
}
trap '[ -z "$release_build" ] || killtree "$release_build"; rm -f "$release_log"' EXIT
trap 'exit 130' INT TERM

if [ -n "$page_tests" ]; then
  step "WebKit page tests"
  run node --experimental-vm-modules --test crates/ark-ui/tests/web/browser-route.test.mjs crates/ark-ui/tests/web/kept.test.mjs crates/ark-ui/tests/web/term-write.test.mjs crates/ark-ui/tests/web/transport-wake.test.mjs crates/ark-ui/tests/web/avatar-initial.test.mjs crates/ark-ui/tests/web/face-eyes.test.mjs crates/ark-ui/tests/web/transport-reconnect.test.mjs crates/ark-ui/tests/web/chat-words.test.mjs crates/ark-ui/tests/web/text.test.mjs crates/ark-ui/tests/web/computers-account-hub.test.mjs crates/ark-ui/tests/web/ports.test.mjs crates/ark-ui/tests/web/state.test.mjs crates/ark-ui/tests/web/section-values.test.mjs crates/ark-ui/tests/web/section-store.test.mjs
  run node --test --test-concurrency="$page_jobs" crates/ark-ui/tests/web/computer-recovery.test.mjs crates/ark-ui/tests/web/project-work.test.mjs crates/ark-ui/tests/web/agent-sidebar.test.mjs crates/ark-ui/tests/web/upload-drafts.test.mjs crates/ark-ui/tests/web/work-state.test.mjs crates/ark-ui/tests/web/context-menu.test.mjs crates/ark-ui/tests/web/controls.test.mjs crates/ark-ui/tests/web/beside.test.mjs crates/ark-ui/tests/web/plan-store.test.mjs crates/ark-ui/tests/web/quick-add.test.mjs crates/ark-ui/tests/web/calendar-data.test.mjs crates/ark-ui/tests/web/calendar.test.mjs crates/ark-ui/tests/web/composer-layout.test.mjs crates/ark-ui/tests/web/md-inline.test.mjs crates/ark-ui/tests/web/palette.test.mjs crates/ark-ui/tests/web/links.test.mjs crates/ark-ui/tests/web/post-message.test.mjs crates/ark-ui/tests/web/thread-scroll.test.mjs crates/ark-ui/tests/web/image-attach.test.mjs crates/ark-ui/tests/web/exchange.test.mjs crates/ark-ui/tests/web/chat-view-images.test.mjs crates/ark-ui/tests/web/agent-chat-files.test.mjs crates/ark-ui/tests/web/work-lines.test.mjs crates/ark-ui/tests/web/dogfood-fixes.test.mjs crates/ark-ui/tests/web/live-audit.test.mjs crates/ark-ui/tests/web/approval-card.test.mjs crates/ark-ui/tests/web/failure.test.mjs crates/ark-ui/tests/web/chat-reader.test.mjs crates/ark-ui/tests/web/unattended.test.mjs crates/ark-ui/tests/web/empty-states.test.mjs crates/ark-ui/tests/web/fit.test.mjs crates/ark-ui/tests/web/term-local.test.mjs crates/ark-ui/tests/web/plugin-wall.test.mjs crates/ark-ui/tests/web/plugin-screen.test.mjs crates/ark-ui/tests/web/plugin-live.test.mjs crates/ark-ui/tests/web/tailnet.test.mjs crates/ark-ui/tests/web/icons-family.test.mjs
  export ARK_UI_PAGE_TESTS="$page_tests"
  run page_scenarios
  unset ARK_UI_PAGE_TESTS
fi

step "release build"
finish_release_build() {
  status=0
  wait "$release_build" || status=$?
  release_build=
  cat "$release_log"
  return "$status"
}
run finish_release_build

step "simulated benchmark against the committed baseline"
bench_compare() {
  out=$(mktemp -d) || return 1
  bench="${CARGO_TARGET_DIR:-target}/release/ark-bench"
  status=0
  "$bench" run --label candidate --out "$out/candidate.json" >/dev/null 2>&1 &&
    "$bench" compare bench/baseline.json "$out/candidate.json" --md || status=$?
  rm -rf "$out"
  return "$status"
}
case "$failed" in
  *"release build"*) echo "skipped: the release build failed" ;;
  *) run bench_compare ;;
esac

step_end
if [ -n "$failed" ]; then
  printf '\nfailed after %ss:%s\n' "$(( $(date +%s) - ci_started ))" "$failed"
  exit 1
fi
# scripts/verify-release.sh --quick reads this: the tree these checks passed on, page tests included.
if [ -n "$page_tests" ] && [ -z "$(git status --porcelain 2>/dev/null)" ]; then
  git rev-parse 'HEAD^{tree}' > "${CARGO_TARGET_DIR:-target}/ci-passed-tree" 2>/dev/null || :
fi
printf '\nall checks passed in %ss\n' "$(( $(date +%s) - ci_started ))"
