#!/usr/bin/env bash
# Two local images with no executables, network or running containers.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
project="clarity-pin-$(openssl rand -hex 8)"
tag="$project:latest"
compose=(docker compose --project-name "$project" --env-file /dev/null
  -f "$work/base.yaml" -f "$PWD/deploy/release.yaml")
cleanup() {
  local status=$?
  CLARITY_IMAGE="${first:-$tag}" "${compose[@]}" down --volumes || status=1
  docker image rm "$tag" "$project:first" "$project:second" >/dev/null || status=1
  rm -rf -- "$work"
  exit "$status"
}
trap cleanup EXIT
cat > "$work/base.yaml" <<'EOF'
services:
  app:
    build: .
    network_mode: none
    command: ["/never-start"]
EOF
for version in first second; do
  echo "$project-$version" > "$work/version"
  tar -C "$work" -cf - version | docker import - "$project:$version" >/dev/null
done
first=$(docker image inspect --format '{{.Id}}' "$project:first")
second=$(docker image inspect --format '{{.Id}}' "$project:second")
test "$first" != "$second"
unset CLARITY_IMAGE
if "${compose[@]}" config >/dev/null 2>&1; then
  echo "Missing image ID accepted" >&2
  exit 1
fi
for version in first second first; do
  docker tag "$project:$version" "$tag"
  expected=$(docker image inspect --format '{{.Id}}' "$tag")
  docker save "$tag" | gzip -n > "$work/image.tar.gz"
  docker image rm "$tag" >/dev/null
  docker load -i "$work/image.tar.gz" >/dev/null
  CLARITY_IMAGE=$(python3 scripts/check-loaded-image.py --require-oci "$work/image.tar.gz" "$tag" "$expected")
  export CLARITY_IMAGE
  test "$CLARITY_IMAGE" = "$expected"
  docker compose --project-name "$project" --env-file .env.example \
    -f deploy/compose.yaml -f deploy/release.yaml config --format json |
    python3 -c '
import json, os, sys
app = json.load(sys.stdin)["services"]["app"]
if "build" in app or app.get("pull_policy") != "never" or app["image"] != os.environ["CLARITY_IMAGE"]:
    sys.exit("Release overlay did not pin the local image")
'
  if [[ $version == first ]]; then docker tag "$second" "$tag"; else docker tag "$first" "$tag"; fi
  test "$(docker image inspect --format '{{.Id}}' "$tag")" != "$expected"
  "${compose[@]}" create --no-build app
  container=$("${compose[@]}" ps --all --quiet app)
  test "$(docker inspect --format '{{.Image}}' "$container")" = "$expected"
  echo "Verified $version image after tag replacement"
done
