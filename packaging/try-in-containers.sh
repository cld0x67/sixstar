#!/usr/bin/env bash
# Starts the released files in a clean container of each system they are meant for. The containers
# have no network, no /dev/fuse and no writable folder, /tmp included, and nothing is installed in
# them.
# Usage: try-in-containers.sh [docker|podman]   (after build-linux.sh)
set -uo pipefail # no -e: one system that fails must not hide the others

readonly systems=(
    docker.io/library/ubuntu:22.04
    docker.io/library/debian:12
    docker.io/library/fedora:latest
    docker.io/opensuse/tumbleweed:latest
    docker.io/library/archlinux:latest
)

engine=${1:-docker}
cd "$(dirname "${BASH_SOURCE[0]}")/.." || exit 1
command -v "$engine" >/dev/null || {
    echo "$engine is missing" >&2
    exit 1
}

folder=$(mktemp -d) || exit 1
trap 'rm -rf -- "$folder"' EXIT
chmod 755 "$folder" || exit 1
(cd target/package/release && sha256sum --check --strict --quiet SHA256SUMS) || {
    echo "target/package/release does not hold what build-linux.sh put there: run it first" >&2
    exit 1
}
cp -- target/package/release/* packaging/try-here.sh "$folder/" || exit 1
tar -xzf "$folder"/sixstar-*.tar.gz -C "$folder" || exit 1

# podman would put a writable /tmp into a read-only container by itself.
read_only=(--read-only)
[[ $engine != podman ]] || read_only+=(--read-only-tmpfs=false)

status=0
for system in "${systems[@]}"; do
    echo "== $system"
    "$engine" run --rm --pull always --quiet --network none "${read_only[@]}" \
        --volume "$folder:/sixstar:ro" "$system" /bin/sh /sixstar/try-here.sh /sixstar || status=1
done
((status)) || echo "all of them start the program"
exit "$status"
