#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
if [[ $(uname -sm) != "Linux x86_64" ]]; then echo "Linux x86_64 builder required" >&2; exit 2; fi
cargo build --release --locked -p caveman-runtime -p caveman-transport
mkdir -p packaging/bin
for bin in caveman-supervisor caveman-gateway; do
    install -m 755 "target/release/$bin" "packaging/bin/$bin"
done
options=()
if [[ -n "${CAVEMAN_BUILD_CA:-}" ]]; then
    options+=(--secret "id=corp_ca,src=$CAVEMAN_BUILD_CA")
fi
podman build --network slirp4netns --pull=missing "${options[@]}" -t "${1:-localhost/caveman-stack:v2-test}" -f Containerfile .
