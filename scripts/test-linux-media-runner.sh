#!/usr/bin/env bash
# Validate debugger and exit-code behavior independently of the Rust build.
set -euo pipefail
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
runner=$(dirname "$0")/test-linux-media.sh
binary=$tmp/clarity_media-0123456789abcdef
cc -g -O0 -x c -o "$binary" - <<'C'
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
static void media_wait(void) {
    for (;;) pause();
}
static void media_abort(const char *detail) {
    if (*detail) abort();
}
int main(int argc, char **argv) {
    if (argc != 2) return 2;
    if (!strcmp(argv[1], "pass filter")) return 0;
    if (!strcmp(argv[1], "fail")) return 101;
    if (!strcmp(argv[1], "wait")) media_wait();
    media_abort("private_argument_marker");
    return 3;
}
C

bash "$runner" "$binary" 'pass filter'
status=0
bash "$runner" "$binary" fail || status=$?
test "$status" -eq 101
if bash "$runner" "$binary" abort >"$tmp/trace" 2>&1; then
  echo 'Debugger masked a native crash' >&2
  exit 1
fi
grep -q SIGABRT "$tmp/trace"
grep -Eq '^#[0-9]+ .*media_abort' "$tmp/trace"
if grep -q private_argument_marker "$tmp/trace"; then
  echo 'Backtrace contained argument values' >&2
  exit 1
fi
status=0
CLARITY_MEDIA_TEST_TIMEOUT=3s bash "$runner" "$binary" wait >"$tmp/stall" 2>&1 || status=$?
test "$status" -eq 124
grep -Eq '^#[0-9]+ .*media_wait' "$tmp/stall"
bash "$runner" /bin/echo 'pass filter' >"$tmp/plain"
test "$(cat "$tmp/plain")" = 'pass filter'
echo 'Linux media runner checks passed'
