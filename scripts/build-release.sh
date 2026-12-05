#!/bin/sh
# Construit les binaires de distribution dans un conteneur Debian 12
# (même glibc que Raspberry Pi OS « bookworm »), pour PC et Raspberry Pi.
#
#   scripts/build-release.sh [x86_64|aarch64|armv7|all]   (défaut : all)
#
# - x86_64  : PC 64 bits
# - aarch64 : Raspberry Pi 3/4/5 sous système 64 bits (recommandé)
# - armv7   : Raspberry Pi 2/3/4 sous système 32 bits (armhf)
#
# Résultat : dist/brickd-<version>-<cible>.tar.gz
# VERSION=… remplace la version de Cargo.toml dans le nom (versions dev).
# Nécessite docker ou podman.
set -eu
cd "$(dirname "$0")/.."

ENGINE=$(command -v podman || command -v docker || true)
[ -n "$ENGINE" ] || { echo "docker ou podman requis" >&2; exit 1; }
IMAGE=docker.io/library/rust:1-bookworm
VERSION=${VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}

case "${1:-all}" in
    all) TARGETS="x86_64 aarch64 armv7" ;;
    x86_64|aarch64|armv7) TARGETS=$1 ;;
    *) echo "cible inconnue : $1 (x86_64, aarch64, armv7, all)" >&2; exit 2 ;;
esac

mkdir -p dist "${CARGO_HOME:-$HOME/.cargo}/registry"
for t in $TARGETS; do
    case $t in
        x86_64)  TRIPLE=x86_64-unknown-linux-gnu;     GCC=gcc;                     PKG= ;;
        aarch64) TRIPLE=aarch64-unknown-linux-gnu;    GCC=aarch64-linux-gnu-gcc;   PKG=gcc-aarch64-linux-gnu ;;
        armv7)   TRIPLE=armv7-unknown-linux-gnueabihf; GCC=arm-linux-gnueabihf-gcc; PKG=gcc-arm-linux-gnueabihf ;;
    esac
    ENV=$(echo "$TRIPLE" | tr 'a-z-' 'A-Z_')
    echo "==> $t ($TRIPLE)"
    "$ENGINE" run --rm \
        -v "$PWD":/src:Z -w /src \
        -v "${CARGO_HOME:-$HOME/.cargo}/registry":/usr/local/cargo/registry:Z \
        -e CARGO_TARGET_DIR=/src/target/release-build \
        -e "CARGO_TARGET_${ENV}_LINKER=$GCC" \
        -e "CC_$(echo "$TRIPLE" | tr '-' '_')=$GCC" \
        "$IMAGE" sh -euc "
            if [ -n '$PKG' ]; then
                apt-get update -qq && apt-get install -y -qq $PKG >/dev/null
                rustup target add $TRIPLE >/dev/null
            fi
            cargo build --release --locked --target $TRIPLE -p brickd -p brickctl --features brickd/vendored
        "
    OUT=dist/brickd-$VERSION-$t
    rm -rf "$OUT" && mkdir -p "$OUT"
    cp "target/release-build/$TRIPLE/release/brickd" "target/release-build/$TRIPLE/release/brickctl" "$OUT/"
    cp -r packaging examples docs README.md README.fr.md "$OUT/"
    cp scripts/install.sh "$OUT/"
    tar -C dist -czf "$OUT.tar.gz" "brickd-$VERSION-$t"
    rm -rf "$OUT"
    echo "    $OUT.tar.gz"
done
