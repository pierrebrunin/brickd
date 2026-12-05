#!/bin/sh
# Installe (ou met à jour) brickd depuis les versions publiées sur GitHub.
#
#   curl -fsSL https://github.com/pierrebrunin/brickd/releases/latest/download/get.sh | sh
#
# Options (après `sh -s --`) :
#   --dev            dernière version de développement (branche main)
#   --version X.Y.Z  version précise
#   --service        installer le service systemd sans poser la question
#   --no-service     ne pas installer le service
#
# Variable BRICKD_REPO : dépôt GitHub (défaut : pierrebrunin/brickd).
set -eu

REPO=${BRICKD_REPO:-pierrebrunin/brickd}
CHANNEL=latest
SERVICE=ask

while [ $# -gt 0 ]; do
    case $1 in
        --dev) CHANNEL=dev ;;
        --version) [ $# -ge 2 ] || { echo "--version : numéro attendu" >&2; exit 2; }
            CHANNEL=v${2#v}; shift ;;
        --service) SERVICE=yes ;;
        --no-service) SERVICE=no ;;
        -h|--help) echo "options : --dev | --version X.Y.Z | --service | --no-service"; exit 0 ;;
        *) echo "option inconnue : $1" >&2; exit 2 ;;
    esac
    shift
done

say() { printf '\033[1m==>\033[0m %s\n' "$*"; }
die() { printf '\033[31merreur :\033[0m %s\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = Linux ] || die "brickd fonctionne sous Linux uniquement"
case $(uname -m) in
    x86_64|amd64) TARGET=x86_64 ;;
    aarch64|arm64) TARGET=aarch64 ;;
    armv7l|armv8l) TARGET=armv7 ;;
    armv6l) die "Raspberry Pi 1 / Zero (armv6) non pris en charge" ;;
    *) die "architecture non prise en charge : $(uname -m)" ;;
esac
# Système 32 bits sur processeur 64 bits (Raspberry Pi OS armhf).
if [ "$TARGET" = aarch64 ] && [ "$(getconf LONG_BIT 2>/dev/null)" = 32 ]; then
    TARGET=armv7
fi

glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}')
case $glibc in
    "") die "glibc introuvable (Alpine et musl non pris en charge)" ;;
    2.[0-9]|2.[0-2][0-9]|2.3[0-3]) die "glibc $glibc trop ancienne : 2.34 minimum (Debian 12, Raspberry Pi OS bookworm, Ubuntu 22.04)" ;;
esac

if [ "$(id -u)" = 0 ]; then
    SUDO=
else
    command -v sudo >/dev/null || die "lancer en root ou installer sudo"
    SUDO=sudo
fi

if command -v curl >/dev/null; then
    fetch() { curl -fsSL --retry 3 -o "$2" "$1"; }
elif command -v wget >/dev/null; then
    fetch() { wget -q -O "$2" "$1"; }
else
    die "curl ou wget requis"
fi

case $CHANNEL in
    latest) BASE=https://github.com/$REPO/releases/latest/download ;;
    *) BASE=https://github.com/$REPO/releases/download/$CHANNEL ;;
esac
# Pour les essais : BRICKD_BASE_URL remplace l'adresse des fichiers.
BASE=${BRICKD_BASE_URL:-$BASE}
ARCHIVE=brickd-$TARGET.tar.gz

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT INT TERM

say "téléchargement de brickd ($CHANNEL, $TARGET)"
fetch "$BASE/$ARCHIVE" "$TMP/$ARCHIVE" || die "téléchargement impossible : $BASE/$ARCHIVE"
if fetch "$BASE/SHA256SUMS" "$TMP/SHA256SUMS" 2>/dev/null; then
    (cd "$TMP" && grep " $ARCHIVE\$" SHA256SUMS | sha256sum -c --quiet -) \
        || die "somme de contrôle incorrecte : archive corrompue"
else
    say "pas de SHA256SUMS : vérification sautée"
fi

mkdir "$TMP/x"
tar -xzf "$TMP/$ARCHIVE" -C "$TMP/x"
DIR=$(find "$TMP/x" -mindepth 1 -maxdepth 1 -type d | head -1)
[ -x "$DIR/install.sh" ] || die "archive inattendue"

case $SERVICE in
    yes) set -- --service ;;
    no) set -- --no-service ;;
    *) set -- ;;
esac
$SUDO "$DIR/install.sh" "$@"
