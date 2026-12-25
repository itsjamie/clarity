#!/usr/bin/env bash
# Run from the checkout root. No publishing or signing keys in CI.
set -euo pipefail

candidate=target/candidate

check_bundle() {
  local tag release file
  tag=$(cat IMAGE)
  [[ $tag =~ ^clarity-share:v[0-9]+\.[0-9]+\.[0-9]+-([0-9a-f]{40})$ ]]
  [[ $(cat COMMIT) == "${BASH_REMATCH[1]}" ]]
  [[ $(cat IMAGE_ID) =~ ^sha256:[0-9a-f]{64}$ ]]
  release=${tag#clarity-share:}
  local files=("clarity-server-$release-linux-amd64.tar.gz"
               "clarity-clients-$release-linux-amd64.tar.gz" IMAGE IMAGE_ID COMMIT)
  for file in "${files[@]}" SHA256SUMS; do
    [[ -f $file && ! -L $file && -s $file ]]
  done
  # Require exactly the files we consume. Never follow manifest-supplied paths.
  sha256sum "${files[@]}" | cmp - SHA256SUMS
}

verify_signature() {
  [[ -s SHA256SUMS.asc && ! -L SHA256SUMS.asc ]]
  gpg --batch --assert-signer "$fingerprint" --verify SHA256SUMS.asc SHA256SUMS
}

case "${1:-}" in
  check-candidate)
    cd "${2:?supply the extracted candidate directory}"
    check_bundle
    exit 0
    ;;
  verify|sign)
    fingerprint=${3:?supply the trusted publisher fingerprint}
    [[ $fingerprint =~ ^([[:xdigit:]]{40}|[[:xdigit:]]{64})$ ]] || {
      echo 'Expected a full publisher fingerprint' >&2
      exit 2
    }
    cd "${2:?supply the extracted candidate directory}"
    if [[ $1 == sign ]]; then
      check_bundle
      gpg --local-user "$fingerprint" --armor --detach-sign SHA256SUMS
      verify_signature
    else
      verify_signature
      check_bundle
    fi
    exit 0
    ;;
  image|save|package) ;;
  *) echo 'Expected image, save, package, check-candidate, sign or verify' >&2; exit 2 ;;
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
    # A clean diff still permits untracked files under web/ and crates/.
    git archive --format=tar "$sha" -- Cargo.toml Cargo.lock crates web deploy/Dockerfile .dockerignore |
      docker build --pull --load -f deploy/Dockerfile -t "$image" \
        --label "org.opencontainers.image.version=$version" \
        --label "org.opencontainers.image.revision=$sha" -
    image_id=$(docker image inspect "$image" --format '{{.Id}}')
    container=$(docker run -d --pull=never --network none --read-only --cap-drop ALL --security-opt no-new-privileges \
      -e APP_ENV=production -e APP_BIND_ADDRESS=0.0.0.0:8080 \
      -e PUBLIC_BASE_URL=https://smoke.invalid \
      -e ROOM_TOKEN_HMAC_KEY="$(openssl rand -hex 32)" \
      -e RESUME_TOKEN_HMAC_KEY="$(openssl rand -hex 32)" \
      -e TURN_SHARED_SECRET="$(openssl rand -hex 32)" "$image_id")
    trap 'docker rm -f "$container" >/dev/null' EXIT
    for path in /readyz /healthz /; do
      for attempt in {1..9}; do
        if docker exec "$container" /usr/local/bin/clarity-server --probe "$path"; then
          break
        fi
        if [[ $attempt == 9 ]]; then exit 1; fi
        sleep 1
      done
    done
    if [[ -n ${GITHUB_OUTPUT:-} ]]; then
      printf 'image=%s\nimage_id=%s\n' "$image" "$image_id" >> "$GITHUB_OUTPUT"
    fi
    ;;
  save)
    mkdir -p "$candidate"
    docker image inspect "$image" --format '{{.Id}}' > "$candidate/IMAGE_ID"
    docker save "$image" | gzip -n > "$candidate/$archive"
    python3 scripts/check-loaded-image.py --require-oci "$candidate/$archive" "$image" "$(cat "$candidate/IMAGE_ID")"
    ;;
  package)
    test -s "$candidate/$archive"
    gzip -t "$candidate/$archive"
    grep -Eq '^sha256:[0-9a-f]{64}$' "$candidate/IMAGE_ID"
    cargo build --release --locked -p clarity-desktop -p clarity-client --bins
    linux="clarity-clients-$release-linux-amd64.tar.gz"
    tar --sort=name --mtime="@$(git show -s --format=%ct HEAD)" --owner=0 --group=0 --numeric-owner \
      -cf - LICENSE README.md -C target/release clarity clarity-gui \
      -C "$PWD/crates/clarity-protocol/data" gemoji-LICENSE.txt | gzip -n > "$candidate/$linux"
    bash scripts/check-linux-clients.sh "$candidate/$linux"
    echo "$sha" > "$candidate/COMMIT"
    echo "$image" > "$candidate/IMAGE"
    cd "$candidate"
    sha256sum "$archive" "$linux" IMAGE IMAGE_ID COMMIT > SHA256SUMS
    check_bundle
    ;;
esac
