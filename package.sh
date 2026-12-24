#!/usr/bin/env bash
# Builds the release files into dist/. Needs docker and the gc-build image
# (geekcom-installer/Dockerfile.build): an old glibc, so that it runs on every SteamOS.
set -euo pipefail
cd "$(dirname "$0")"
SING_BOX=1.14.11

mkdir -p vendor
if ! vendor/sing-box version 2>/dev/null | grep -q " $SING_BOX$"; then
    curl -fsSL "https://github.com/SagerNet/sing-box/releases/download/v$SING_BOX/sing-box-$SING_BOX-linux-amd64.tar.gz" \
        | tar -xz -C vendor --strip-components=1
fi
docker run --rm --user "$(id -u):$(id -g)" -v "$HOME/.cargo/registry:/tmp/cargo/registry" -e CARGO_HOME=/tmp/cargo \
    -v "$PWD:/src" -e CARGO_TARGET_DIR=/src/target/deck gc-build cargo build --release --locked

rm -rf dist && mkdir -p dist/files
cp target/deck/release/gdt vendor/sing-box dist/files/
cp ui/geekcom-app.png dist/files/gdt.png
F=gdt-linux-x86_64.tar.gz
tar -czf "dist/$F" --owner=0 --group=0 -C dist/files gdt sing-box gdt.png
(cd dist && sha256sum "$F" > "$F.sha256" && cat "$F.sha256")
