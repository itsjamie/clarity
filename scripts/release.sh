#!/usr/bin/env bash
# Run from the checkout root. No publishing or signing keys in CI.
set -euo pipefail

candidate=target/candidate
case "${1:-}" in
  verify|sign)
    cd "${2:?supply the extracted candidate directory}"
    sha256sum --check --strict SHA256SUMS
    if [[ $1 == sign ]]; then
      gpg --local-user "${3:?supply a signing fingerprint}" --armor --detach-sign SHA256SUMS
    fi
    if [[ -f SHA256SUMS.asc ]]; then
      gpg --verify SHA256SUMS.asc SHA256SUMS
    fi
    exit 0
    ;;
  image|save|package) ;;
  *) echo 'Expected image, save, package, sign or verify' >&2; exit 2 ;;
esac

sha=$(git rev-parse HEAD)
[[ $sha == "${GITHUB_SHA:-$sha}" ]]
git diff --exit-code HEAD -- .
version=$(awk -F'"' '/^version = "/ {print $2; exit}' Cargo.toml)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
release="v$version-$sha"
image="clarity-share:$release"
archive="clarity-server-$release-linux-amd64.tar.gz"

case "$1" in
  image)
    docker build --pull -f deploy/Dockerfile -t "$image" \
      --label "org.opencontainers.image.version=$version" \
      --label "org.opencontainers.image.revision=$sha" .
    container=$(docker run -d --read-only --cap-drop ALL --security-opt no-new-privileges \
      -e APP_ENV=production -e APP_BIND_ADDRESS=0.0.0.0:8080 \
      -e PUBLIC_BASE_URL=https://smoke.invalid \
      -e ROOM_TOKEN_HMAC_KEY="$(openssl rand -hex 32)" \
      -e RESUME_TOKEN_HMAC_KEY="$(openssl rand -hex 32)" \
      -e TURN_SHARED_SECRET="$(openssl rand -hex 32)" "$image")
    trap 'docker rm -f "$container" >/dev/null' EXIT
    for path in readyz healthz ''; do
      docker exec "$container" curl -fsS --retry 8 --retry-connrefused --retry-delay 1 \
        --max-time 5 "http://127.0.0.1:8080/$path" -o /dev/null
    done
    if [[ -n ${GITHUB_OUTPUT:-} ]]; then echo "image=$image" >> "$GITHUB_OUTPUT"; fi
    ;;
  save)
    mkdir -p "$candidate"
    docker image inspect "$image" --format '{{.Id}}' > "$candidate/IMAGE_ID"
    docker save "$image" | gzip -n > "$candidate/$archive"
    ;;
  package)
    test -s "$candidate/$archive"
    gzip -t "$candidate/$archive"
    grep -Eq '^sha256:[0-9a-f]{64}$' "$candidate/IMAGE_ID"
    cargo build --release --locked -p clarity-desktop -p clarity-client --bins
    target/release/clarity --help >/dev/null
    linux="clarity-clients-$release-linux-amd64.tar.gz"
    tar --sort=name --mtime="@$(git show -s --format=%ct HEAD)" --owner=0 --group=0 --numeric-owner \
      -cf - LICENSE README.md -C target/release clarity clarity-gui | gzip -n > "$candidate/$linux"
    echo "$sha" > "$candidate/COMMIT"
    echo "$image" > "$candidate/IMAGE"
    cd "$candidate"
    sha256sum "$archive" "$linux" IMAGE IMAGE_ID COMMIT > SHA256SUMS
    sha256sum --check --strict SHA256SUMS
    ;;
esac
