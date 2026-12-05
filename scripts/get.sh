#!/bin/sh
# Installe (ou met à jour) brickd depuis les versions publiées sur GitHub.
# Installs (or updates) brickd from the GitHub releases.
#
#   curl -fsSL https://github.com/pierrebrunin/brickd/releases/latest/download/get.sh | sh
#
# Options (après / after `sh -s --`) :
#   --dev            dernière version de développement / latest development build
#   --version X.Y.Z  version précise / specific version
#   --service        installer le service systemd / install the systemd service
#   --no-service     ne pas l'installer / do not install it
#
# BRICKD_REPO : dépôt GitHub / GitHub repository (pierrebrunin/brickd).
# BRICKD_LANG : fr ou en (défaut : d'après LC_ALL, LC_MESSAGES, LANG).
set -eu

REPO=${BRICKD_REPO:-pierrebrunin/brickd}
CHANNEL=latest
SERVICE=ask

# Langue des messages : français si la locale l'est, anglais sinon.
if [ -z "${BRICKD_LANG:-}" ]; then
    case ${LC_ALL:-${LC_MESSAGES:-${LANG:-}}} in
        fr*) BRICKD_LANG=fr ;;
        *) BRICKD_LANG=en ;;
    esac
fi
# t "français" "english"
t() { if [ "$BRICKD_LANG" = fr ]; then printf '%s' "$1"; else printf '%s' "$2"; fi; }
say() { printf '\033[1m==>\033[0m %s\n' "$*"; }
die() { printf '\033[31m%s\033[0m %s\n' "$(t "erreur :" "error:")" "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
    case $1 in
        --dev) CHANNEL=dev ;;
        --version)
            [ $# -ge 2 ] || die "$(t "--version : numéro attendu" "--version: number expected")"
            CHANNEL=v${2#v}
            shift
            ;;
        --service) SERVICE=yes ;;
        --no-service) SERVICE=no ;;
        -h | --help)
            echo "options: --dev | --version X.Y.Z | --service | --no-service"
            exit 0
            ;;
        *) die "$(t "option inconnue : $1" "unknown option: $1")" ;;
    esac
    shift
done

[ "$(uname -s)" = Linux ] || die "$(t "brickd fonctionne sous Linux uniquement" "brickd only runs on Linux")"
case $(uname -m) in
    x86_64 | amd64) TARGET=x86_64 ;;
    aarch64 | arm64) TARGET=aarch64 ;;
    armv7l | armv8l) TARGET=armv7 ;;
    armv6l) die "$(t "Raspberry Pi 1 / Zero (armv6) non pris en charge" "Raspberry Pi 1 / Zero (armv6) is not supported")" ;;
    *) die "$(t "architecture non prise en charge" "unsupported architecture"): $(uname -m)" ;;
esac
# Système 32 bits sur processeur 64 bits (Raspberry Pi OS armhf).
if [ "$TARGET" = aarch64 ] && [ "$(getconf LONG_BIT 2>/dev/null)" = 32 ]; then
    TARGET=armv7
fi

glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}')
case $glibc in
    "") die "$(t "glibc introuvable (Alpine et musl non pris en charge)" "glibc not found (Alpine and musl are not supported)")" ;;
    2.[0-9] | 2.[0-2][0-9] | 2.3[0-3])
        die "$(t "glibc $glibc trop ancienne : 2.34 minimum (Debian 12, Raspberry Pi OS bookworm, Ubuntu 22.04)" \
            "glibc $glibc is too old: 2.34 or later required (Debian 12, Raspberry Pi OS bookworm, Ubuntu 22.04)")"
        ;;
esac

if [ "$(id -u)" = 0 ]; then
    SUDO=
else
    command -v sudo >/dev/null || die "$(t "lancer en root ou installer sudo" "run as root or install sudo")"
    SUDO=sudo
fi

if command -v curl >/dev/null; then
    fetch() { curl -fsSL --retry 3 -o "$2" "$1"; }
elif command -v wget >/dev/null; then
    fetch() { wget -q -O "$2" "$1"; }
else
    die "$(t "curl ou wget requis" "curl or wget is required")"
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

say "$(t "téléchargement de brickd" "downloading brickd") ($CHANNEL, $TARGET)"
fetch "$BASE/$ARCHIVE" "$TMP/$ARCHIVE" || die "$(t "téléchargement impossible" "download failed"): $BASE/$ARCHIVE"
if fetch "$BASE/SHA256SUMS" "$TMP/SHA256SUMS" 2>/dev/null; then
    (cd "$TMP" && grep " $ARCHIVE\$" SHA256SUMS | sha256sum -c --quiet - >/dev/null 2>&1) ||
        die "$(t "somme de contrôle incorrecte : archive corrompue" "checksum mismatch: corrupted archive")"
else
    say "$(t "pas de SHA256SUMS : vérification sautée" "no SHA256SUMS: verification skipped")"
fi

mkdir "$TMP/x"
tar -xzf "$TMP/$ARCHIVE" -C "$TMP/x"
DIR=$(find "$TMP/x" -mindepth 1 -maxdepth 1 -type d | head -1)
[ -x "$DIR/install.sh" ] || die "$(t "archive inattendue" "unexpected archive")"

case $SERVICE in
    yes) set -- --service ;;
    no) set -- --no-service ;;
    *) set -- ;;
esac
# sudo peut effacer LANG : la langue est transmise explicitement.
$SUDO env BRICKD_LANG="$BRICKD_LANG" "$DIR/install.sh" "$@"
