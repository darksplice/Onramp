#!/usr/bin/env bash
# Runs cargo inside the build container: ./build.sh test | build --release [--target x86_64-pc-windows-gnu]
set -euo pipefail
cd "$(dirname "$0")"
podman image exists localhost/onramp-build || podman build -t onramp-build -f Containerfile .
exec podman run --rm --security-opt label=disable -v "$PWD:/src" -v onramp-cargo:/usr/local/cargo/registry -e ONRAMP_RELEASES -e ONRAMP_VERSION localhost/onramp-build cargo "$@"
