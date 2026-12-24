#!/usr/bin/env bash
# Signs the files in dist/ and publishes them as a release. GitHub runs this after every build of main, see build.yml.
# ONRAMP_KEY is the private half of update-key.hex. Installed copies refuse updates signed with anything else.
set -euo pipefail
cd "$(dirname "$0")/.."
key=$(mktemp)
trap 'rm -f "$key"' EXIT
printf '%s\n' "${ONRAMP_KEY:?}" > "$key"
public=$(openssl pkey -in "$key" -pubout -outform DER | tail -c 32 | od -An -tx1 | tr -d ' \n')
[ "$public" = "$(cat packaging/update-key.hex)" ] || { echo "ONRAMP_KEY doesn't belong to packaging/update-key.hex." >&2; exit 1; }
cp THIRD-PARTY.txt dist/
# Stops here if a system is missing, so nobody is left without updates.
python3 - "$ONRAMP_VERSION" > dist/latest.json <<'P'
import hashlib, json, pathlib, sys
names = {"linux-x86_64": "onramp-linux-x86_64", "linux-aarch64": "onramp-linux-aarch64",
         "windows-x86_64": "onramp-windows-x86_64.exe",
         "macos-x86_64": "onramp-macos", "macos-aarch64": "onramp-macos"}
files = {t: {"name": n, "sha256": hashlib.sha256((pathlib.Path("dist") / n).read_bytes()).hexdigest()} for t, n in names.items()}
print(json.dumps({"version": sys.argv[1], "files": files}))
P
openssl pkeyutl -sign -rawin -inkey "$key" -in dist/latest.json | base64 -w0 > dist/latest.json.sig
gh release create "v$ONRAMP_VERSION" dist/* --repo "$GITHUB_REPOSITORY" --target "$GITHUB_SHA" --title "Onramp $ONRAMP_VERSION" \
    --notes "Installed copies update themselves. The README says which file to download if you're new." "$@"
