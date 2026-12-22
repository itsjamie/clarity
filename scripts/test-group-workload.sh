#!/usr/bin/env bash
# Run on Linux with a trusted, locally built presence test binary and local image.
set -euo pipefail
binary=$(realpath "${1:?Expected the presence test executable}")
image=${2:?Expected a local scratch-based image}
test -x "$binary"
# The test runs as an unprivileged user. Only its loader and linked shared
# libraries are needed from the host. Keep the app and all data unmounted.
mounts=(--mount "type=bind,src=$binary,dst=/presence,readonly")
libraries=$(ldd "$binary")
while read -r library; do
  case "$library" in
    /lib/*|/lib64/*|/usr/lib/*) ;;
    *) echo 'Unexpected runtime library path' >&2; exit 1 ;;
  esac
  mounts+=(--mount "type=bind,src=$(realpath "$library"),dst=$library,readonly")
done < <(awk '$2 == "=>" {print $3} $1 ~ /^\// {print $1}' <<<"$libraries")

case "${3:-disk}" in
  disk)
    test_name=groups::attachments::live_writes_recover_after_enospc
    scratch=/clarity-drill
    ;;
  240|600)
    test_name=groups::group_load::sustained_shared_address
    scratch=/tmp
    mounts+=(--env "CLARITY_TEST_GROUP_RATE=$3")
    ;;
  *) echo 'Expected disk, 240 or 600' >&2; exit 1 ;;
esac
output=$(docker run --rm --pull=never --network=none --read-only --cap-drop=ALL \
  --security-opt=no-new-privileges --user 10001:10001 --memory=128m --pids-limit=32 --cpus=1 \
  --tmpfs "$scratch":rw,noexec,nosuid,nodev,size=8m,mode=0700,uid=10001 \
  "${mounts[@]}" --entrypoint /presence "$image" --ignored --exact "$test_name" --nocapture)
printf '%s\n' "$output"
grep -Fq 'test result: ok. 1 passed;' <<<"$output"
