# Tutoriel : de zéro à un train piloté à la manette

*[English version](TUTORIAL.md)*

Ce tutoriel mène, pas à pas, d'une machine Linux nue à un train LEGO piloté
avec une manette de jeu :

1. [Prérequis](#1-prérequis)
2. [Installer brickd et son service](#2-installer-brickd-et-son-service)
3. [Créer une création](#3-créer-une-création)
4. [Ajouter un hub](#4-ajouter-un-hub)
5. [Ajouter une manette](#5-ajouter-une-manette)
6. [Configurer le mapping](#6-configurer-le-mapping)
7. [Piloter, et les commandes du quotidien](#7-piloter)
8. [Dépannage](#8-dépannage)

L'exemple utilise un **City Hub LEGO 88009** (moteur de train sur le port A,
lumières sur le port B) et une **manette Xbox Wireless Controller**, sur un
**Raspberry Pi 4** ou un PC. Les autres hubs et manettes fonctionnent de la
même façon.

> **Raccourci :** `brickctl setup` enchaîne les étapes 3 à 6 dans un seul
> assistant. Ce tutoriel les fait une par une, pour comprendre ce qui se
> passe et savoir en refaire une plus tard.

---

## 1. Prérequis

### Matériel

- **Un ordinateur Linux avec Bluetooth basse consommation (BLE)** :
  - Raspberry Pi 3, 4, 5, Zero W ou Zero 2 W (Bluetooth intégré), Pi 4 ou
    5 conseillés ;
  - n'importe quel PC avec un Bluetooth 4.0 ou plus récent ;
  - Pi 1/2 ou PC sans Bluetooth : un dongle USB qui gère le **BLE**
    (Bluetooth 4.0+). Les vieux dongles Bluetooth 2.x/3.0 ne voient pas les
    hubs LEGO.
- **Un hub LEGO avec le firmware LEGO d'origine** (City Hub 88009, Technic
  Hub 88012, Move Hub, Mario… ; `brickctl hub types` les liste tous).
- **Une manette** : Xbox (Bluetooth ou USB), PlayStation 4/5, Switch Pro,
  8BitDo, ou n'importe quelle manette USB. La télécommande LEGO Powered Up
  88010 fonctionne aussi.

### Système

Un Linux récent (glibc ≥ 2.34) : Raspberry Pi OS bookworm ou plus récent,
Debian 12, Ubuntu 22.04 ou plus récent, Arch…

### Pile Bluetooth (BlueZ)

```sh
sudo apt update
sudo apt install bluez
sudo apt install pi-bluetooth        # Raspberry Pi OS uniquement
sudo systemctl enable --now bluetooth
```

Redémarrer si `pi-bluetooth` vient d'être installé, puis vérifier :

```sh
bluetoothctl list
```

Attendu : une ligne `Controller XX:XX:XX:XX:XX:XX …`. Si rien ne s'affiche :

```sh
sudo rfkill unblock bluetooth
```

et sur Raspberry Pi, retirer une éventuelle ligne `dtoverlay=disable-bt` de
`/boot/firmware/config.txt`, puis redémarrer.

Vérifier que l'adaptateur gère le Bluetooth basse consommation :

```sh
sudo btmgmt info | grep -i settings
```

La ligne `supported settings` doit contenir **`le`**. Sinon, l'adaptateur
est trop ancien pour les hubs LEGO : en utiliser un autre.

Facultatif, hub allumé (bouton vert, la LED clignote) :

```sh
bluetoothctl --timeout 15 scan le
```

Une ligne `Smart Hub`, ou une adresse commençant par `90:84:2B`, montre que
le Bluetooth est prêt.

> **Conseil Raspberry Pi :** le Bluetooth et le Wi-Fi 2,4 GHz partagent la
> même radio. Préférer l'Ethernet ou le Wi-Fi 5 GHz, éloigner les
> périphériques USB 3.0 (ports bleus) pendant le pilotage, et éviter les
> boîtiers métalliques.

---

## 2. Installer brickd et son service

### Télécharger et installer

```sh
curl -fsSL https://github.com/pierrebrunin/brickd/releases/latest/download/get.sh | sh
```

Le script détecte l'architecture (x86_64, aarch64, armv7), vérifie le
téléchargement, installe `brickd` et `brickctl` dans `/usr/local/bin`, puis
demande :

```
Installer le service brickd (démarrage automatique au boot) ? [O/n]
```

Répondre **O**. L'installeur alors :

- crée un utilisateur système `brickd` (membre du groupe `input`, pour lire
  les manettes) ;
- autorise cet utilisateur à dialoguer avec BlueZ par D-Bus ;
- installe et démarre l'unité systemd `brickd.service` ;
- ajoute **votre** utilisateur au groupe `brickd`, pour que `brickctl`
  dialogue avec le démon sans `sudo`.

**Se déconnecter puis se reconnecter** (ou redémarrer) pour que le nouveau
groupe soit pris en compte.

> Une archive déjà téléchargée (`brickd-aarch64.tar.gz`…) ? L'extraire et
> lancer `sudo brickd-*/install.sh`. Compilation depuis les sources ? Voir
> le [README](../README.fr.md#installation), puis lancer
> `sudo brickctl service install` et `sudo brickctl service enable`.

### Vérifier

```sh
brickctl doctor
```

Attendu (les rubriques hubs et manettes sont vides pour l'instant) :

```
Système
✔ bluetooth.service actif
✔ adaptateur Bluetooth allumé
✔ service brickd installé

Démon
✔ brickd 0.1.0 répond sur /run/brickd/brickd.sock
```

Si `brickctl` n'arrive pas à joindre le démon : vérifier qu'on s'est bien
reconnecté après l'installation (`id` doit lister le groupe `brickd`), ou
consulter le journal du démon : `brickctl service logs`.

---

## 3. Créer une création

Une **création** correspond à un modèle LEGO : ses hubs, ses manettes et
ses profils de mapping. Elle est enregistrée dans
`/etc/brickd/creations/<nom>.toml`.

```sh
brickctl creation new train
brickctl creation use train
```

`creation use` en fait la création **active** : celle que le démon pilote,
et celle sur laquelle travaillent les commandes suivantes (`-c <nom>` pour
en viser une autre).

---

## 4. Ajouter un hub

Allumer le hub (bouton vert : la LED clignote), puis :

```sh
brickctl hub add
```

L'assistant :

1. **Cherche** les hubs pendant 10 secondes (`--seconds 20` pour plus
   longtemps) et liste ceux qu'il a trouvés, avec leur modèle.
2. **Demande lesquels ajouter.** La LED de chaque hub choisi clignote alors
   en rouge, pour savoir lequel est lequel : *« La LED du hub clignote en
   rouge. C'est bien lui ? »*.
3. **Demande un nom** (par exemple `loco`) et **une couleur de LED**, qui
   permet de distinguer les modèles une fois en route.
4. **Liste ce qui est branché** et demande, pour chaque port : *« À quoi
   sert le port A ? »* :
   - **la traction (avancer, reculer)** : moteur de train ou de véhicule ;
   - **les lumières** ;
   - **la direction** : un moteur qui tourne à gauche et à droite ;
   - **la grue (monter, descendre)** ;
   - **rien (port libre)**.
5. **Teste le sens** : le moteur tourne brièvement et l'assistant demande
   *« Le modèle a-t-il avancé ? »*. Répondre **non, dans l'autre sens**
   inverse le port dans la configuration : inutile de retourner le moteur.

Pour notre train : port **A → la traction**, port **B → les lumières**.

Utile ensuite :

```sh
brickctl hub list              # hubs de la création
brickctl hub identify loco     # fait clignoter la LED, liste ce qui est branché
brickctl hub test loco A       # fait tourner le port A pour vérifier le câblage
brickctl hub servo loco B      # servo de direction : débattement et centre
```

> Le hub ne doit être connecté à rien d'autre (application LEGO sur un
> téléphone, autre ordinateur avec brickd) : un hub connecté n'émet plus
> d'annonces et devient invisible.

---

## 5. Ajouter une manette

```sh
brickctl controller add
```

L'assistant propose :

- les manettes **déjà connues** de l'ordinateur (appairées auparavant, ou
  branchées en USB) : en choisir une et l'allumer ;
- **Appairer une nouvelle manette Bluetooth** ;
- **Télécommande LEGO Powered Up 88010**.

### Appairer une manette Bluetooth

Choisir *Appairer une nouvelle manette Bluetooth*, puis mettre la manette
en mode appairage :

| Manette | Mode appairage |
|---|---|
| Xbox | l'allumer, puis maintenir le petit bouton d'appairage (sur la tranche du haut) jusqu'à ce que le logo Xbox clignote **vite** |
| PlayStation 4/5 | maintenir **Share** (ou **Create**) + **PS** jusqu'à ce que la barre lumineuse clignote |
| Switch Pro | maintenir le petit bouton sur la tranche du haut, à côté du port USB |

brickd cherche pendant 60 secondes, appaire la manette, la marque comme de
confiance et la connecte. Les fois suivantes, il suffit d'allumer la
manette : elle se reconnecte toute seule.

> Une manette Bluetooth ne retient **qu'un ordinateur à la fois**. Une fois
> appairée au Raspberry Pi, il faut la réappairer pour l'utiliser sur un
> PC, et inversement.

### Vérifier

```sh
brickctl controller test
```

Appuyer sur les boutons et bouger les sticks : chaque commande s'affiche
avec son nom (`A`, `RT`, `LS_X`, `DPad_Up`…) et sa valeur. brickd utilise
toujours les **noms Xbox, selon la position** : sur une manette
PlayStation, `A` est le bouton du bas (croix), `Y` celui du haut
(triangle).

---

## 6. Configurer le mapping

Le **mapping** dit ce que fait chaque commande. Il est rangé dans un
**profil** (par exemple `conduite`) ; une création peut en avoir plusieurs
et passer de l'un à l'autre depuis la manette.

```sh
brickctl map
```

### Partir d'un modèle

Quand le profil est vide, `brickctl map` demande d'abord *« Partir d'un
modèle ? »*. Les modèles s'adaptent aux rôles des ports : un port de
direction ou de grue, s'il y en a un, reçoit aussi un stick.

| Modèle | Disposition |
|---|---|
| `train` | **RT** avancer progressivement, **LT** reculer progressivement, **RB / LB** accélérer / ralentir d'un cran, **X** arrêter le train, **Y** arrêt général, **A** allumer / éteindre les lumières, **croix ↑ / ↓** plus / moins de lumière |
| `voiture` | **RT / LT** avancer / reculer, **stick gauche** direction, **X** arrêt, **Y** arrêt général, **A** lumières |
| `chenille` | un stick par chenille |

L'assistant montre la disposition qu'il va appliquer (*« Cette
disposition : »*) ; choisir **la garder**. On peut aussi appliquer un
modèle directement : `brickctl map --template train`.

### L'écran manette

Vient ensuite l'écran manette : chaque commande utilisée et ce qu'elle
fait, par exemple :

```
« train » · profil « conduite » · pad1

  RT        loco:A  avancer progressivement
  LT        loco:A  reculer progressivement
  RB        loco:A  accélérer d'un cran
  …

Appuyer sur une commande de la manette pour la modifier · Entrée : menu · q : terminer
```

**Pour changer une commande, appuyer dessus sur la manette.** L'assistant
demande :

1. **ce qu'elle doit faire** : le rôle de la sortie (traction, lumières,
   direction, grue), puis l'action, en clair : *avancer progressivement*,
   *avancer tant qu'appuyé*, *accélérer d'un cran*, *arrêter le train*,
   *allumer / éteindre*, *profil suivant*… ;
2. **quelles sorties** sont concernées, quand plusieurs ports ont le même
   rôle (deux moteurs pour deux locomotives, par exemple).

Une commande déjà utilisée propose : **Ajouter une action en plus**,
**Effacer**, **Échanger avec une autre commande**.

La touche **Entrée** ouvre le menu :

- **Vérifier le sens des moteurs** : fait tourner chaque moteur et corrige
  le sens si besoin ;
- **Liste détaillée des associations** ;
- **Annuler la dernière modification** ;
- **Terminer**.

Les modifications sont enregistrées tout de suite et appliquées par le
démon : on peut les essayer avec le train sur les rails.

### Pour aller plus loin

```sh
brickctl binding list               # associations du profil, numérotées
brickctl binding rm 3               # supprime l'association n° 3
brickctl profile new manoeuvre      # un deuxième profil
brickctl map -p manoeuvre           # le remplir
brickctl profile switch             # commandes qui changent de profil
brickctl creation edit              # modifier le TOML à la main (validé)
```

Le format du fichier de création est documenté dans
[examples/train.toml](../examples/train.toml).

---

## 7. Piloter

Allumer le hub et la manette : le démon se connecte tout seul aux deux
(après un redémarrage aussi). Ensuite :

```sh
brickctl status     # hubs, batterie, manettes, profil actif
brickctl monitor    # en direct : commandes pressées et sorties moteur
brickctl stop       # arrête tous les moteurs
```

**Sécurité :**

- si la manette se déconnecte (hors de portée, piles), les moteurs qu'elle
  pilote s'arrêtent ;
- maintenir le **bouton Xbox** une seconde arrête tout ;
- l'arrêt du service (`sudo systemctl stop brickd`) remet tous les moteurs
  à zéro avant de se déconnecter.

**Piles :** brickd éteint le hub après 10 minutes sans commande de manette
ni moteur en marche. Un appui sur son bouton le réveille, et brickd s'y
reconnecte. Pour changer ce délai, régler `idle_off_min` dans
`/etc/brickd/brickd.toml` (0 = jamais), puis
`sudo systemctl reload brickd`.

---

## 8. Dépannage

Commencer par :

```sh
brickctl doctor
brickctl service logs
```

| Symptôme | Que faire |
|---|---|
| `pas d'annonce reçue` | Allumer le hub (LED clignotante). Vérifier que rien d'autre n'y est connecté : application LEGO, autre ordinateur avec brickd. Un hub sous Pybricks demande le type `pybricks`. |
| Aucun hub trouvé par `hub add` | Comme ci-dessus ; vérifier aussi que `sudo btmgmt info` liste `le` (voir les [prérequis](#pile-bluetooth-bluez)). |
| Le hub se connecte puis décroche toutes les quelques secondes | Se rapprocher, éloigner le Wi-Fi 2,4 GHz et les périphériques USB 3.0 du Pi, préférer l'Ethernet. |
| L'appairage échoue (`Authentication Canceled`…) | Remettre la manette en mode appairage (clignotement rapide) et réessayer. Si l'échec persiste, l'appairer à la main (ci-dessous), puis lancer `brickctl controller add` et la choisir dans la liste. |
| La manette est connectée mais rien ne bouge | `brickctl controller test` : les commandes s'affichent-elles ? Puis `brickctl status` : la création est-elle active et le hub connecté ? |
| `écriture de la création : Permission denied` | Versions antérieures au correctif : `sudo chown -R brickd:brickd /etc/brickd`, puis réessayer. |
| `brickctl` n'arrive pas à joindre le démon | Se reconnecter après l'installation (groupe `brickd`) ; `brickctl service status`. |

**Appairer une manette à la main**, manette en mode appairage :

```sh
bluetoothctl
# puis, dans bluetoothctl :
agent on
default-agent
scan on
# attendre que la manette apparaisse, par ex. « Xbox Wireless Controller 44:16:22:… »
pair 44:16:22:XX:XX:XX
trust 44:16:22:XX:XX:XX
connect 44:16:22:XX:XX:XX
scan off
exit
```
