#!/bin/sh
# Installe ou met à jour brickd depuis une archive de distribution.
# Installs or updates brickd from a distribution archive.
#
#   sudo ./install.sh [--service | --no-service]
#
# Sans option, demande s'il faut installer le service systemd (démarrage au
# boot). Une mise à jour redémarre le service s'il tourne.
# BRICKD_LANG : fr ou en (défaut : d'après LC_ALL, LC_MESSAGES, LANG).
set -eu
cd "$(dirname "$0")"

if [ -z "${BRICKD_LANG:-}" ]; then
    case ${LC_ALL:-${LC_MESSAGES:-${LANG:-}}} in
        fr*) BRICKD_LANG=fr ;;
        *) BRICKD_LANG=en ;;
    esac
fi
# t "français" "english"
t() { if [ "$BRICKD_LANG" = fr ]; then printf '%s' "$1"; else printf '%s' "$2"; fi; }

[ "$(id -u)" = 0 ] || {
    t "à lancer avec sudo" "must be run with sudo" >&2
    echo >&2
    exit 1
}

SERVICE=ask
case ${1:-} in
    --service) SERVICE=yes ;;
    --no-service) SERVICE=no ;;
    "") ;;
    *)
        echo "$(t "option inconnue" "unknown option"): $1" >&2
        exit 2
        ;;
esac

# Questions posées sur le terminal, même quand le script arrive par un tuyau
# (curl … | sh).
ask() {
    if [ -r /dev/tty ] && [ -w /dev/tty ]; then
        printf '%s %s ' "$1" "$(t "[O/n]" "[Y/n]")" >/dev/tty
        read -r r </dev/tty || r=n
        case $r in [nN]*) return 1 ;; *) return 0 ;; esac
    fi
    return 1
}

previous=$(/usr/local/bin/brickctl --version 2>/dev/null || true)
install -m755 brickd brickctl /usr/local/bin/
install -d /usr/share/doc/brickd
cp -r examples README.md /usr/share/doc/brickd/
now=$(/usr/local/bin/brickctl --version)
if [ -n "$previous" ]; then
    echo "$(t "brickd mis à jour" "brickd updated"): $previous → $now"
else
    echo "$(t "brickd installé" "brickd installed"): $now"
fi

if [ -f /etc/systemd/system/brickd.service ]; then
    # Mise à jour : le fichier d'unité suit la nouvelle version.
    /usr/local/bin/brickctl service install --brickd /usr/local/bin/brickd >/dev/null
    if systemctl is-active --quiet brickd; then
        systemctl restart brickd
        t "service brickd redémarré" "brickd service restarted"
        echo
    fi
else
    if [ $SERVICE = ask ]; then
        if ask "$(t "Installer le service brickd (démarrage automatique au boot) ?" \
            "Install the brickd service (start automatically at boot)?")"; then
            SERVICE=yes
        else
            SERVICE=no
        fi
    fi
    if [ $SERVICE = yes ]; then
        /usr/local/bin/brickctl service install --brickd /usr/local/bin/brickd >/dev/null
        systemctl enable --quiet --now brickd
        t "service brickd démarré et activé au boot" "brickd service started and enabled at boot"
        echo
        if [ -n "${SUDO_USER:-}" ]; then
            echo "$(t "$SUDO_USER ajouté au groupe brickd : se reconnecter pour en profiter" \
                "$SUDO_USER added to the brickd group: log out and back in to use it")"
        fi
    else
        t "service non installé (plus tard : sudo brickctl service install && sudo brickctl service enable)" \
            "service not installed (later: sudo brickctl service install && sudo brickctl service enable)"
        echo
    fi
fi

echo
echo "$(t "Configuration" "Setup"): brickctl setup"
