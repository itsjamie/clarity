#!/usr/bin/env bash
# Two local images with no executables, network or running containers.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
project="clarity-pin-$(openssl rand -hex 8)"
tag="$project:latest"
export CLARITY_GROUPS_VOLUME="$project-restored"
stack=(--project-name "$project" --env-file /dev/null
  -f "$work/base.yaml" -f "$PWD/deploy/release.yaml")
compose=(docker compose "${stack[@]}")
cleanup() {
  local status=$?
  if [[ -f $work/legacy.yaml ]]; then
    CLARITY_IMAGE="${first:-$tag}" docker compose "${legacy[@]}" -f "$work/legacy.yaml" down || status=1
    docker volume rm "$project-adopted" >/dev/null || status=1
  fi
  CLARITY_IMAGE="${first:-$tag}" "${compose[@]}" down --volumes || status=1
  docker volume rm "$project-restored" >/dev/null || status=1
  docker image rm "$tag" "$project:first" "$project:second" >/dev/null || status=1
  rm -rf -- "$work"
  exit "$status"
}
legacy=(--project-name "$project-legacy" --env-file /dev/null)
trap cleanup EXIT
cat > "$work/base.yaml" <<'EOF'
services:
  app:
    build: .
    network_mode: none
    command: ["/never-start"]
    environment:
      GROUPS_DB_PATH: /data/groups.sqlite3
      GROUPS_HISTORY_LIMIT: "${GROUPS_HISTORY_LIMIT:-3000}"
      GROUPS_MEDIA_MB: "${GROUPS_MEDIA_MB:-1024}"
    volumes:
      - groups_data:/data
EOF
export GROUPS_HISTORY_LIMIT=3000
unset CLARITY_CONFIRM_HISTORY_REDUCTION
cat > "$work/wrong-path.yaml" <<'EOF'
services:
  app:
    environment:
      GROUPS_DB_PATH: /data/empty.sqlite3
EOF
cat > "$work/stale.yaml" <<EOF
volumes:
  groups_data:
    name: $project-stale
EOF
docker volume create "$CLARITY_GROUPS_VOLUME" >/dev/null
for version in first second; do
  echo "$project-$version" > "$work/version"
  tar -C "$work" -cf - version | docker import - "$project:$version" >/dev/null
done
first=$(docker image inspect --format '{{.Id}}' "$project:first")
second=$(docker image inspect --format '{{.Id}}' "$project:second")
test "$first" != "$second"
if CLARITY_IMAGE="$first" CLARITY_GROUPS_VOLUME='' "${compose[@]}" config >/dev/null 2>&1; then
  echo "Missing data volume accepted" >&2
  exit 1
fi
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
  base=(--project-name "$project" --env-file .env.example -f deploy/compose.yaml -f deploy/release.yaml)
  offline=("${base[@]}" -f deploy/recovery.yaml)
  guard=(bash scripts/check-release-volume.sh --restore "$project-restored" 3000)
  if [[ -z $("${compose[@]}" ps --all --quiet app) ]]; then
    "${guard[@]}" "${offline[@]}"
    if "${guard[@]}" "${base[@]}" ||
       CLARITY_GROUPS_VOLUME="$project-other" "${guard[@]}" "${offline[@]}" ||
       GROUPS_HISTORY_LIMIT=4000 "${guard[@]}" "${offline[@]}" ||
       GROUPS_HISTORY_LIMIT=1000 CLARITY_CONFIRM_HISTORY_REDUCTION=3000:1000 \
         "${guard[@]}" "${offline[@]}" ||
       "${guard[@]}" "${offline[@]}" -f "$work/wrong-path.yaml"; then
      echo "Unsafe recovery settings accepted" >&2
      exit 1
    fi
  fi
  APP_BIND_ADDRESS=127.0.0.1:3000 docker compose --project-name "$project" --env-file .env.example \
    -f deploy/compose.yaml -f deploy/release.yaml config --format json |
    python3 -c '
import json, os, sys
app = json.load(sys.stdin)["services"]["app"]
if "build" in app or app.get("pull_policy") != "never" or app["image"] != os.environ["CLARITY_IMAGE"]:
    sys.exit("Release overlay did not pin the local image")
if app["environment"]["APP_BIND_ADDRESS"] != "0.0.0.0:8080":
    sys.exit("Compose bind no longer matches the reverse proxy")
'
  if [[ $version == first ]]; then docker tag "$second" "$tag"; else docker tag "$first" "$tag"; fi
  test "$(docker image inspect --format '{{.Id}}' "$tag")" != "$expected"
  "${compose[@]}" create --no-build app
  if "${guard[@]}" "${offline[@]}"; then
    echo "Recovery accepted an existing app container" >&2
    exit 1
  fi
  container=$("${compose[@]}" ps --all --quiet app)
  test "$(docker inspect --format '{{.Image}}' "$container")" = "$expected"
  bash scripts/check-release-volume.sh "${stack[@]}"
  GROUPS_HISTORY_LIMIT=4000 bash scripts/check-release-volume.sh "${stack[@]}"
  for limit in 1000 0 10001 invalid; do
    if GROUPS_HISTORY_LIMIT="$limit" bash scripts/check-release-volume.sh "${stack[@]}"; then
      echo "Unsafe history limit accepted" >&2
      exit 1
    fi
  done
  GROUPS_MEDIA_MB=0 bash scripts/check-release-volume.sh "${stack[@]}"
  for megabytes in 16385 -1 invalid; do
    if GROUPS_MEDIA_MB="$megabytes" bash scripts/check-release-volume.sh "${stack[@]}"; then
      echo "Invalid space for media accepted" >&2
      exit 1
    fi
  done
  for confirmation in 2000:1000 3000:2000; do
    if CLARITY_CONFIRM_HISTORY_REDUCTION="$confirmation" GROUPS_HISTORY_LIMIT=1000 \
      bash scripts/check-release-volume.sh "${stack[@]}"; then
      echo "Stale history reduction confirmation accepted" >&2
      exit 1
    fi
  done
  CLARITY_CONFIRM_HISTORY_REDUCTION=3000:1000 GROUPS_HISTORY_LIMIT=1000 \
    bash scripts/check-release-volume.sh "${stack[@]}"
  if bash scripts/check-release-volume.sh "${stack[@]}" -f "$work/wrong-path.yaml"; then
    echo "Database path change accepted" >&2
    exit 1
  fi
  if CLARITY_GROUPS_VOLUME="$project-stale" bash scripts/check-release-volume.sh "${stack[@]}"; then
    echo "Wrong data volume accepted" >&2
    exit 1
  fi
  if bash scripts/check-release-volume.sh "${stack[@]}" -f "$work/stale.yaml"; then
    echo "Conflicting volume override accepted" >&2
    exit 1
  fi
  echo "Verified $version image after tag replacement"
done

# A release from before groups has no data mount or database path.
docker volume create "$project-adopted" >/dev/null
cat > "$work/legacy.yaml" <<'EOF'
services:
  app:
    image: ${CLARITY_IMAGE}
    pull_policy: never
    network_mode: none
    command: ["/never-start"]
EOF
docker compose "${legacy[@]}" -f "$work/legacy.yaml" create app
export CLARITY_GROUPS_VOLUME="$project-adopted"
next=("${legacy[@]}" -f "$work/base.yaml" -f "$PWD/deploy/release.yaml")
adopt=(bash scripts/check-release-volume.sh --adopt "$project-adopted")
if bash scripts/check-release-volume.sh "${next[@]}"; then
  echo "Upgrade without a data volume accepted silently" >&2
  exit 1
fi
"${adopt[@]}" "${next[@]}"
docker volume create --label "com.docker.compose.project=$project-legacy" \
  --label com.docker.compose.volume=groups_data "$project-earlier" >/dev/null
earlier=0
"${adopt[@]}" "${next[@]}" || earlier=$?
docker volume rm "$project-earlier" >/dev/null
if [[ $earlier == 0 ]]; then
  echo "Adoption ignored an earlier group data volume" >&2
  exit 1
fi
if CLARITY_GROUPS_VOLUME="$project-restored" "${adopt[@]}" "${next[@]}" ||
   CLARITY_GROUPS_VOLUME="$project-missing" \
     bash scripts/check-release-volume.sh --adopt "$project-missing" "${next[@]}" ||
   "${adopt[@]}" "${next[@]}" -f "$work/wrong-path.yaml" ||
   "${adopt[@]}" "${stack[@]}"; then
  echo "Unsafe adoption accepted" >&2
  exit 1
fi
probe=$(docker create --network none \
  --mount "type=volume,src=$project-adopted,dst=/data" "$CLARITY_IMAGE" /never-start)
docker cp "$work/version" "$probe:/data/groups.sqlite3"
docker rm "$probe" >/dev/null
if "${adopt[@]}" "${next[@]}"; then
  echo "Adoption accepted a volume with existing data" >&2
  exit 1
fi
docker compose "${next[@]}" create --no-build app
bash scripts/check-release-volume.sh "${next[@]}"
if "${adopt[@]}" "${next[@]}"; then
  echo "Adoption accepted a host that already has a data volume" >&2
  exit 1
fi
echo "Verified first upgrade from a release without groups"
