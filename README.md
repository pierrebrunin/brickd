# brickd

Piloter des hubs Bluetooth (LEGO Powered Up…) avec une manette de jeu, depuis
un PC ou un Raspberry Pi sous Linux, sans téléphone ni interface graphique.

- `brickd` : le démon (service systemd) qui se connecte aux hubs et aux
  manettes et applique le mapping ;
- `brickctl` : la configuration en ligne de commande, avec des assistants.

Matériel de référence : **LEGO City Hub 88009** et **manette Xbox Wireless
Controller** en Bluetooth. Les autres modèles sont listés par
`brickctl hub types` avec leur niveau de support (voir
[SPECIFICATIONS.md](SPECIFICATIONS.md)).

## Installation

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
2. recherche et ajout des hubs (la LED clignote pour savoir lequel est
   lequel, les moteurs et lumières branchés sont détectés, test du sens) ;
3. ajout de la manette : une manette déjà appairée au PC est reprise telle
   quelle, il suffit de l'allumer ;
4. mapping des touches en mode apprentissage, avec des modèles (train,
   voiture, chenille) ;
5. démarrage automatique au boot.

Chaque étape existe aussi seule : `brickctl hub add`, `brickctl controller add`,
`brickctl map`.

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
