#!/bin/sh
# The update tests stop every stand-in program they start. Runs them, with the stand-ins told not
# to end by themselves, and fails if a process still lives under their temporary folders.
#   scripts/test-leftovers.sh [test name filter]
cd "$(dirname "$0")/.." || exit 1
t=$(mktemp -d /tmp/ark-reach.XXXXXX) || exit 1
status=0
ARK_KEEP_STANDINS=1 TMPDIR=$t cargo test -j 4 -p ark-reach --lib --locked "${1:-swap_tests::}" || status=$?
left=$(ps -axo pid=,command= | grep -F "$t/" | grep -v grep)
echo "processes left by the tests: $(printf '%s' "$left" | grep -c .)"
if [ -n "$left" ]; then
  printf '%s\n' "$left" | head -n 5
  printf '%s\n' "$left" | while read -r p _; do kill -9 "$p" 2>/dev/null; done
  status=1
fi
rm -rf "$t"
exit "$status"
