#!/bin/sh
# Installe ou met à jour brickd depuis une archive de distribution.
#
#   sudo ./install.sh [--service | --no-service]
#
# Sans option, demande s'il faut installer le service systemd (démarrage au
# boot). Une mise à jour redémarre le service s'il tourne.
set -eu
cd "$(dirname "$0")"
[ "$(id -u)" = 0 ] || { echo "à lancer avec sudo" >&2; exit 1; }

SERVICE=ask
case ${1:-} in
    --service) SERVICE=yes ;;
    --no-service) SERVICE=no ;;
    "") ;;
    *) echo "option inconnue : $1" >&2; exit 2 ;;
esac

# Questions posées sur le terminal, même quand le script arrive par un tuyau
# (curl … | sh).
ask() {
    if [ -r /dev/tty ] && [ -w /dev/tty ]; then
        printf '%s [O/n] ' "$1" > /dev/tty
        read -r r < /dev/tty || r=n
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
    echo "brickd mis à jour : $previous → $now"
else
    echo "brickd installé : $now"
fi

installed=no
[ -f /etc/systemd/system/brickd.service ] && installed=yes

if [ $installed = yes ]; then
    # Mise à jour : le fichier d'unité suit la nouvelle version.
    /usr/local/bin/brickctl service install --brickd /usr/local/bin/brickd >/dev/null
    if systemctl is-active --quiet brickd; then
        systemctl restart brickd
        echo "service brickd redémarré"
    fi
else
    if [ $SERVICE = ask ]; then
        if ask "Installer le service brickd (démarrage automatique au boot) ?"; then
            SERVICE=yes
        else
            SERVICE=no
        fi
    fi
    if [ $SERVICE = yes ]; then
        /usr/local/bin/brickctl service install --brickd /usr/local/bin/brickd
        systemctl enable --now brickd
        echo "service brickd démarré et activé au boot"
    else
        echo "service non installé (plus tard : sudo brickctl service install && sudo brickctl service enable)"
    fi
fi

echo
echo "Configuration : brickctl setup"
if [ -n "${SUDO_USER:-}" ] && [ $SERVICE = yes ]; then
    echo "(se reconnecter d'abord : $SUDO_USER vient d'être ajouté au groupe brickd)"
fi
