# brickd

*[English](README.md) · Tutoriel pas à pas : [docs/TUTORIEL.md](docs/TUTORIEL.md)*

Piloter des hubs Bluetooth (LEGO Powered Up…) avec une manette de jeu, depuis
un PC ou un Raspberry Pi sous Linux, sans téléphone ni interface graphique.

- `brickd` : le démon (service systemd) qui se connecte aux hubs et aux
  manettes et applique le mapping ;
- `brickctl` : la configuration en ligne de commande, avec des assistants.

Matériel de référence : **LEGO City Hub 88009** et **manette Xbox Wireless
Controller** en Bluetooth. Les autres modèles sont listés par
`brickctl hub types` avec leur niveau de support (voir
[SPECIFICATIONS.md](SPECIFICATIONS.md)).

## Plateformes

Linux x86_64 (PC), aarch64 (Raspberry Pi 3/4/5 sous système 64 bits,
recommandé) et armv7 (Raspberry Pi sous système 32 bits). glibc ≥ 2.34 :
Raspberry Pi OS bookworm, Debian 12, Ubuntu 22.04 ou plus récents. Seul BlueZ
(`bluetooth.service`) est requis sur la cible.

## Prérequis : Bluetooth (BlueZ)

```sh
sudo apt update
sudo apt install bluez
sudo apt install pi-bluetooth      # Raspberry Pi OS : démarre la puce intégrée
sudo systemctl enable --now bluetooth
```

Vérifier (redémarrer d'abord après l'installation de `pi-bluetooth`) :

```sh
bluetoothctl list                   # une ligne « Controller … »
sudo btmgmt info | grep -i settings # « le » (Bluetooth basse consommation) présent
bluetoothctl --timeout 15 scan le   # hub allumé : « Smart Hub » ou 90:84:2B:…
```

Si `bluetoothctl list` n'affiche rien : `sudo rfkill unblock bluetooth`, et
retirer une éventuelle ligne `dtoverlay=disable-bt` de
`/boot/firmware/config.txt` (Raspberry Pi), puis redémarrer.

Raspberry Pi 3/4/5, Zero W et Zero 2 W ont le Bluetooth intégré ; Pi 1 et 2 :
dongle USB. Sur Pi 3 et Zero, Bluetooth et Wi-Fi 2,4 GHz partagent la même
radio : en cas de coupures, Ethernet ou un dongle Bluetooth USB
(`adapter = "hci1"` dans `/etc/brickd/brickd.toml`).

Une fois brickd installé, `brickctl doctor` refait ces vérifications.

## Installation

Dernière version, sur PC ou Raspberry Pi (détecte l'architecture, vérifie la
somme de contrôle, demande s'il faut installer le service systemd) :

```sh
curl -fsSL https://github.com/pierrebrunin/brickd/releases/latest/download/get.sh | sh
```

Options, après `sh -s --` :

| Option | Effet |
|---|---|
| `--dev` | dernière version de développement (branche `main`) |
| `--version 0.2.0` | version précise |
| `--service` / `--no-service` | répond d'avance à la question du service |

Version de développement, avant toute version publiée :

```sh
curl -fsSL https://github.com/pierrebrunin/brickd/releases/download/dev/get.sh | sh -s -- --dev
```

Relancer la même commande met à jour (le service est redémarré s'il tourne).

Depuis une archive téléchargée à la main (`brickd-<cible>.tar.gz`) :

```sh
tar xzf brickd-aarch64.tar.gz
sudo brickd-*/install.sh
```

Depuis les sources, sur la machine cible :

```sh
cargo build --release
sudo install -m755 target/release/brickd target/release/brickctl /usr/local/bin/
sudo brickctl service install     # utilisateur brickd, droits D-Bus, unité systemd
```

`service install` ajoute aussi votre utilisateur au groupe `brickd` (accès au
socket de contrôle) : se reconnecter ensuite.

Le hub doit avoir le firmware LEGO d'origine (un hub passé sous Pybricks ne
parle plus le protocole LEGO).

## Première configuration

```sh
brickctl setup
```

L'assistant enchaîne :

1. création (un modèle LEGO = une création) ;
2. recherche et ajout des hubs : la LED clignote pour savoir lequel est
   lequel, puis pour chaque port « à quoi sert-il ? » (traction, lumières,
   direction, grue) et test du sens ;
3. ajout de la manette : une manette déjà appairée au PC est reprise telle
   quelle, il suffit de l'allumer ;
4. mapping : un modèle (train, voiture, chenille) propose une disposition
   complète, puis l'écran manette montre ce que fait chaque commande ; pour
   en changer une, appuyer dessus sur la manette ;
5. démarrage automatique au boot.

Chaque étape existe aussi seule : `brickctl hub add`, `brickctl controller add`,
`brickctl map`. Le [tutoriel](docs/TUTORIEL.md) les détaille une par une.

## Au quotidien

```sh
brickctl status        # hubs, batterie, manettes, profil
brickctl monitor       # entrées et sorties en direct
brickctl stop          # arrêt de tous les moteurs
brickctl profile use manoeuvre
brickctl doctor        # diagnostic
```

Sécurité : si la manette se déconnecte, ses moteurs s'arrêtent ; maintenir le
bouton Xbox une seconde arrête tout ; l'arrêt du service remet tous les
moteurs à zéro.

Piles : un hub connecté ne s'éteint pas de lui-même. brickd l'éteint après
10 minutes sans commande de manette ni moteur en marche (`idle_off_min` dans
`brickd.toml`, 0 pour ne jamais l'éteindre) ; un appui sur son bouton le
rallume et brickd s'y reconnecte.

## Firmware des hubs LEGO (expérimental)

```sh
brickctl hub firmware info loco          # version du firmware LEGO
brickctl hub firmware info boot          # hub en mode mise à jour
brickctl hub firmware flash image.bin    # image binaire complète fournie par vous
```

Mode mise à jour : hub éteint, maintenir le bouton jusqu'au clignotement
violet. brickd ne télécharge aucun firmware. Pour une archive Pybricks
(`.zip`), utiliser `pybricksdev flash`.

Un hub sous Pybricks se pilote avec le type `pybricks`, après avoir téléversé
une fois `packaging/pybricks/brickd_hub.py` sur le hub.

## Langue

Messages en français si la langue du système est le français, en anglais
sinon (`LC_ALL`, `LC_MESSAGES`, `LANG`, puis `/etc/locale.conf` pour le
service). Pour forcer : `BRICKD_LANG=en brickctl …`, ou `language = "en"`
dans `/etc/brickd/brickd.toml` pour le démon.

## Configuration

Fichiers TOML lisibles et modifiables à la main (`brickctl creation edit`
valide avant d'enregistrer) :

| Fichier | Rôle |
|---|---|
| `/etc/brickd/brickd.toml` | réglages du démon (fréquence, arrêt d'urgence, vibrations) |
| `/etc/brickd/creations/*.toml` | créations : hubs, manettes, profils, associations |
| `/var/lib/brickd/state.toml` | création et profils actifs |

Exemple complet commenté : [examples/train.toml](examples/train.toml).

## Développement

Construire les archives localement (docker ou podman) :

```sh
scripts/build-release.sh            # x86_64, aarch64 et armv7
scripts/build-release.sh aarch64    # une seule cible
```

GitHub Actions (`.github/workflows/build.yml`) vérifie chaque push et pull
request (formatage, clippy, tests) et construit les trois cibles :

- push sur `main` : pré-version `dev`, remplacée à chaque push ;
- tag `vX.Y.Z` (égal à la version de `Cargo.toml`) : version publiée.

```sh
git tag v0.1.0 && git push origin v0.1.0
```

```sh
cargo test --workspace
# Lancer le démon sans l'installer :
export BRICKD_CONFIG_DIR=$PWD/dev/etc BRICKD_STATE_DIR=$PWD/dev/state BRICKD_SOCKET=/tmp/brickd.sock
cargo run -p brickd &
cargo run -p brickctl -- status
```

Sans le groupe `input`, le démon lancé à la main ne voit que les manettes
auxquelles systemd-logind donne accès à l'utilisateur connecté.

Organisation :

- `crates/brick-core` : configuration, moteur de mapping, protocole LWP3,
  noms des commandes ; sans entrées/sorties, entièrement testé ;
- `crates/brickd` : démon (BlueZ via `bluer`, manettes via `evdev`) ;
- `crates/brickctl` : CLI (`clap`, `inquire`).
