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
#include <stdio.h>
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
    if (!strcmp(argv[1], "heap")) {
        const char *check = getenv("MALLOC_CHECK_");
        if (!check || strcmp(check, "3")) return 4;
        FILE *maps = fopen("/proc/self/maps", "r");
        if (!maps) return 5;
        char line[1024];
        while (fgets(line, sizeof line, maps))
            if (strstr(line, "/libc_malloc_debug.so")) return 0;
        return 6;
    }
    if (!strcmp(argv[1], "wait")) media_wait();
    media_abort("private_argument_marker");
    return 3;
}
C

bash "$runner" "$binary" 'pass filter'
bash "$runner" --check-heap "$binary" heap
if bash "$runner" --check-heap /bin/true; then
  echo 'Heap check silently bypassed the debugger' >&2
  exit 1
fi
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

# Only the loopback suite defaults to one test at a time. An explicit
# thread count still lets developers reproduce a parallel run.
loopback=$tmp/loopback-0123456789abcdef
other=$tmp/other-0123456789abcdef
ln -s "$(command -v bash)" "$loopback"
ln -s "$(command -v bash)" "$other"
probe='echo "${RUST_TEST_THREADS-unset}"'
test "$(env -u RUST_TEST_THREADS bash "$runner" "$loopback" -c "$probe")" = 1
test "$(RUST_TEST_THREADS=4 bash "$runner" "$loopback" -c "$probe")" = 4
test "$(env -u RUST_TEST_THREADS bash "$runner" "$other" -c "$probe")" = unset
echo 'Linux media runner checks passed'
