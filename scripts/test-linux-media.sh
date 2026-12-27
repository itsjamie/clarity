#!/usr/bin/env bash
# Cargo target runner for the Linux workspace test step. Only instrument
# clarity-media's unit binary. Integration tests have their own binary names.
set -euo pipefail
heap=()
if [[ ${1:-} == --check-heap ]]; then
  shift
  # Fail closed if this host lacks glibc's debug allocator. The loader
  # otherwise warns and continues with the ordinary allocator.
  test -r /usr/lib/x86_64-linux-gnu/libc_malloc_debug.so.0
  heap=(-ex 'set startup-with-shell off'
        -ex 'set environment LD_PRELOAD=/usr/lib/x86_64-linux-gnu/libc_malloc_debug.so.0'
        -ex 'set environment MALLOC_CHECK_=3')
fi
if [[ ! ${1##*/} =~ ^clarity_media-[0-9a-f]{16}$ ]]; then
  if (( ${#heap[@]} )); then
    echo 'Expected the hashed Linux media unit test binary' >&2
    exit 1
  fi
  # Each VP8 encoder uses four threads. Running multiple loopback tests
  # together on a small runner can starve the first idle video frame.
  if [[ ${1##*/} =~ ^loopback-[0-9a-f]{16}$ ]]; then
    export RUST_TEST_THREADS=${RUST_TEST_THREADS:-1}
  fi
  exec "$@"
fi

# Keep ASLR and the normal test thread count. On a fatal signal GDB stops
# before process exit, leaving the crashing thread and its peers available.
# Never save cores or dump arguments, locals or the process environment.
ulimit -c 0
# Interrupt GDB first so a stuck unit binary also leaves thread stacks.
exec timeout --foreground --signal=INT --kill-after=20s "${CLARITY_MEDIA_TEST_TIMEOUT:-5m}" \
  gdb --batch --nx --return-child-result \
  -iex 'set auto-load off' \
  -iex 'set debuginfod enabled off' \
  -ex 'set disable-randomization off' \
  -ex 'set print thread-events off' \
  -ex 'set print frame-arguments none' \
  -ex 'set print entry-values no' \
  "${heap[@]}" \
  -ex 'run' \
  -ex 'thread apply all bt 24' \
  --args "$@"
