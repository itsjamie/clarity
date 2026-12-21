#!/usr/bin/env bash
# The operator keeps the printed record separately from the archive.
set -euo pipefail
umask 077
checker="$(dirname "$0")/check-loaded-image.py"
case "${1:-}" in
  save)
    [[ $# == 3 ]] || { echo 'Expected save IMAGE_ID NEW_ARCHIVE' >&2; exit 2; }
    archive=$3
    expected=$2
    [[ $expected =~ ^sha256:[0-9a-f]{64}$ ]]
    # Never replace the active version tag on import.
    tag="clarity-voice:archive-$(openssl rand -hex 16)"
    stage=$(mktemp -- "$archive.XXXXXXXX")
    trap 'rm -f -- "$stage"' EXIT
    docker tag "$expected" "$tag"
    trap 'rm -f -- "$stage"; docker image rm "$tag" >/dev/null' EXIT
    docker save "$tag" | gzip -n > "$stage"
    python3 "$checker" --require-oci "$stage" "$tag" "$expected" >/dev/null
    digest=$(sha256sum < "$stage")
    ln -T -- "$stage" "$archive"
    printf '%s %s %s\n' "${digest%% *}" "$expected" "$tag"
    ;;
  load)
    [[ $# == 3 ]] || { echo 'Expected load ARCHIVE "TRUSTED_RECORD"' >&2; exit 2; }
    [[ $3 =~ ^([0-9a-f]{64})\ (sha256:[0-9a-f]{64})\ (clarity-voice:archive-[0-9a-f]{32})$ ]] ||
      { echo 'Invalid voice archive record' >&2; exit 1; }
    digest=${BASH_REMATCH[1]}
    expected=${BASH_REMATCH[2]}
    tag=${BASH_REMATCH[3]}
    # Check a private copy, then load those same bytes.
    stage=$(mktemp)
    trap 'rm -f -- "$stage"' EXIT
    cp -- "$2" "$stage"
    actual=$(sha256sum < "$stage")
    [[ ${actual%% *} == "$digest" ]] || { echo 'Voice archive checksum mismatch' >&2; exit 1; }
    docker load -i "$stage" >&2
    python3 "$checker" --require-oci "$stage" "$tag" "$expected"
    ;;
  *) echo 'Expected save or load' >&2; exit 2 ;;
esac
