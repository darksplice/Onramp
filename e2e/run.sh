#!/usr/bin/env bash
# Tries the real program against a pretend school server, NetworkManager and screen: e2e/run.sh [program]
# Nothing here touches this computer's wifi. Pictures of the window end up in target/shots.
set -euo pipefail
cd "$(dirname "$0")/.."
program=$(realpath "${1:-target/release/onramp}")
podman image exists localhost/onramp-uitest || podman build -t onramp-uitest - <<'F'
FROM docker.io/library/ubuntu:22.04
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates imagemagick libfontconfig1 libxkbcommon-x11-0 openbox openssl python3 x11-utils xclip xdotool xvfb && rm -rf /var/lib/apt/lists/*
F
mkdir -p target/shots target/e2e
in_box() {
    name=$1; shift
    timeout -k 2 100 podman run --rm --network none --cap-add SYS_ADMIN --security-opt label=disable --add-host x.arubanetworks.com:127.0.0.1 \
        -v "$PWD/e2e:/w:ro" -v "$PWD/target/shots:/shots" -v "$program:/onramp:ro" localhost/onramp-uitest /w/net.sh "$@" > "target/e2e/$name" 2>&1 || true
}
for test in window terminal interrupted stuck plain wake; do in_box "$test" bash "/w/$test.sh" /onramp & done
in_box kill python3 /w/kill.py /onramp "$RANDOM" &
wait
for test in window terminal interrupted stuck plain wake kill; do echo "== $test"; grep -E "^(ok|FAIL|full renewal)" "target/e2e/$test" || echo "FAIL it didn't run, see target/e2e/$test"; done
! grep -hE "^FAIL|broken: [1-9]" target/e2e/{window,terminal,interrupted,stuck,plain,wake,kill} >/dev/null
