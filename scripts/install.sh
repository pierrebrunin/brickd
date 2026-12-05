#!/bin/sh
# Installe brickd depuis une archive de distribution (à lancer avec sudo).
set -eu
cd "$(dirname "$0")"
[ "$(id -u)" = 0 ] || { echo "à lancer avec sudo" >&2; exit 1; }
install -m755 brickd brickctl /usr/local/bin/
install -d /usr/share/doc/brickd
cp -r examples README.md /usr/share/doc/brickd/
/usr/local/bin/brickctl service install --brickd /usr/local/bin/brickd
echo "Configuration : brickctl setup (après reconnexion, pour le groupe brickd)"
