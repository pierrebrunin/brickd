# brickd — Spécifications

Démon Linux en Rust pour piloter des hubs Bluetooth (LEGO Powered Up, SBrick,
BuWizz, etc.) avec des manettes de jeu, sans téléphone ni interface graphique.
Couverture fonctionnelle visée : celle de BrickController 2, repensée pour un
service système configurable entièrement en CLI.

- `brickd` : le démon (service systemd)
- `brickctl` : la CLI (commandes directes + assistants interactifs)

Version : brouillon 0.1 — 2026-12-05

---

## 1. Objectifs et non-objectifs

### Objectifs
1. Démarrer au boot, se connecter seul aux hubs et aux manettes, et piloter
   les moteurs sans intervention (cas typique : Raspberry Pi caché dans un
   décor, ou PC portable).
2. Tout configurer depuis un terminal (y compris en SSH), avec des assistants
   qui guident pas à pas : ajouter un ou plusieurs hubs, ajouter une manette
   Xbox, mapper les touches.
3. Reprendre les concepts de BrickController 2 : créations, profils,
   associations entrée → canal, servos, séquences, mode train.
4. Sûreté : arrêt des moteurs garanti si la manette ou le démon disparaît.
5. **Compatibilité aussi large que possible**, sans compromettre la cible
   principale. Le City Hub 88009 et la manette Xbox sont la référence
   (testés à chaque version). Tous les autres hubs et manettes passent par
   des interfaces communes, si bien qu'en ajouter un ne touche ni au
   mapping, ni à la configuration, ni à la CLI (§2 bis).

### Non-objectifs (v1)
- Interface graphique ou web (une API locale permet d'en ajouter une plus tard).
- Windows / macOS.
- Programmation embarquée sur le hub (rôle de Pybricks).
- **Hubs non Bluetooth** : récepteurs infrarouges Power Functions, Raspberry
  Pi Build HAT, liaisons série ou USB. Seuls les hubs Bluetooth (BLE) sont
  pris en charge pour le moment.

---

## 1 bis. Matériel de référence (cible obligatoire du lot 1)

Le lot 1 doit fonctionner de bout en bout avec ce matériel. C'est la
référence des tests de validation.

### Hub : LEGO City Hub 88009 (Powered Up)
| Caractéristique | Valeur / conséquence pour brickd |
|---|---|
| Protocole | LEGO Wireless Protocol 3 (LWP3), BLE, service `00001623-1212-efde-1623-785feabcd123` |
| Identification au scan | Données fabricant LEGO (ID `0x0397`), type de système `0x41` = City Hub |
| Ports | **2 ports : A et B** (l'assistant ne propose que ces deux ports) |
| Appareils à gérer sur A/B | Moteur de train 88011 (puissance seule), lumières 88005 (luminosité 0–100 %), moteur simple 45303, moteurs Technic L/XL 88013/88014 et moteurs angulaires (mode servo possible) |
| Détection des appareils | Message *Hub Attached I/O* : brickd connaît le type branché sur chaque port et le propose dans l'assistant |
| LED | LED RGB du hub : couleur configurable, clignotement pour l'identification |
| Batterie | Propriété *Battery Voltage* du hub, affichée dans `status` et `monitor` |
| Bouton | Appui long = extinction ; brickd détecte la déconnexion et attend le retour du hub |
| Firmware | Firmware LEGO d'origine. Si Pybricks est installé, le hub n'est pas vu comme un City Hub LWP3 ; `brickctl doctor` le détecte et explique comment revenir au firmware LEGO |

Cas d'usage de référence : un train City avec un moteur 88011 sur A et des
lumières 88005 sur B.

### Manette : Xbox Wireless Controller déjà appairée à ce PC
| Caractéristique | Valeur relevée sur ce PC (BlueZ) |
|---|---|
| Nom | `Xbox Wireless Controller` |
| Adresse | `44:16:22:FE:D8:D4` |
| Modalias | `usb:v045Ep0B13d0523` : Microsoft (045E), modèle Xbox Series X\|S en Bluetooth LE (0B13), firmware 5.23 |
| État BlueZ | `Paired: yes`, `Trusted: yes` |

Exigences liées :
- **Réutiliser l'appairage existant.** L'appairage BlueZ est global à la
  machine (`/var/lib/bluetooth`). Le service `brickd`, même lancé sous son
  propre utilisateur, voit donc la manette déjà appairée. Aucun nouvel
  appairage n'est nécessaire.
- L'assistant `controller add` liste d'abord les manettes **déjà appairées**
  (même éteintes), filtrées comme manettes de jeu (Modalias, classe HID,
  apparence BLE). Les casques et enceintes appairés ne sont pas proposés.
- La manette étant « de confiance », il suffit d'appuyer sur le bouton Xbox :
  elle se reconnecte seule, le noyau crée le périphérique `/dev/input/eventN`
  et brickd l'associe grâce à son adresse Bluetooth (champ `uniq` d'evdev).
- Une manette Xbox ne mémorise qu'un seul hôte Bluetooth. Si elle a été
  appairée depuis à un téléphone, la reconnexion échoue. brickd le détecte
  (pas de connexion après 20 s, ou un refus d'authentification) et propose de
  supprimer l'ancien appairage puis de refaire l'appairage.
- Fonctionnement avec le pilote du noyau (`hid-microsoft`, `hid-generic`) et
  avec `xpadneo` s'il est installé : la table de noms (§4.3) couvre les deux.

---

## 2. Couverture fonctionnelle (parité BrickController 2)

| Domaine | Fonction | Priorité |
|---|---|---|
| **Hubs** | City Hub 88009 (référence), puis tous les hubs de la matrice §2 bis | P1 → P4 |
| | Moteurs simples (puissance -100..100 %), moteurs à encodeur en mode servo (angle absolu, calibration du zéro), mode pas à pas | P1 |
| | Lumières (luminosité), LED du hub (couleur), niveau de batterie, nom du hub | P1 |
| **Manettes** | Manette Xbox déjà appairée (référence), puis toutes les manettes de la matrice §2 bis | P1 → P3 |
| **Créations** | Plusieurs créations (une par modèle LEGO), chacune avec ses hubs et profils | P1 |
| **Profils** | Plusieurs profils par création, bascule à chaud depuis la manette | P1 |
| **Associations** | Bouton ou axe → un ou plusieurs canaux, sur un ou plusieurs hubs | P1 |
| | Bouton : normal (appui = marche), bascule (toggle), arrêt, déclenchement de séquence | P1 |
| | Axe : complet, demi-axe positif/négatif, inversion, zone morte, courbe (linéaire / exponentielle / logarithmique), puissance max | P1 |
| | Mode train : boutons +/− qui incrémentent la vitesse par crans, avec bouton stop | P1 |
| **Séquences** | Suite d'étapes (canal, valeur, durée), en boucle ou non | P2 |
| **Multi-manettes** | Plusieurs manettes simultanées, chacune liée à une création/profil | P2 |
| **Import** | Import d'une création exportée depuis BrickController 2 (si le format JSON le permet) | P3 |
| **Firmware** | Mise à jour / remplacement du firmware des hubs LEGO (§5.6) : firmware LEGO d'origine ou autre (Pybricks…), à partir d'un fichier fourni | P3 |

---

## 2 bis. Matrice de compatibilité

### Niveaux de support
| Niveau | Signification |
|---|---|
| **Référence** | Testé sur le matériel réel avant chaque version ; un défaut bloque la version |
| **Supporté** | Pilote complet, testé sur matériel au moins une fois, couvert par des tests automatiques (pilote simulé) |
| **Expérimental** | Pilote écrit d'après la documentation publique du protocole, non vérifié sur matériel ; l'assistant le signale |
| **Envisagé** | Prévu par l'architecture, pas encore écrit |

Le niveau de chaque modèle est affiché par `brickctl hub types` et
`brickctl controller types`, et rappelé par les assistants.

### Hubs et récepteurs
| Famille | Modèles | Protocole / transport | Lot | Niveau visé |
|---|---|---|---|---|
| LEGO Powered Up | **City Hub 88009** | LWP3, BLE | 1 | **Référence** |
| | Technic Hub 88012, Boost Move Hub 88006 (moteurs internes A/B + ports C/D) | LWP3, BLE | 2 | Supporté |
| | Hub de train Duplo (10874, 10875…) : moteur, LED, son | LWP3, BLE | 2 | Expérimental |
| | Spike Essential 45609, Spike Prime 45678, Robot Inventor 51515 | LWP3 si le firmware l'expose, sinon via Pybricks | 4 | Expérimental |
| | WeDo 2.0 Smart Hub 45301 | Protocole WeDo, BLE | 4 | Envisagé |
| SBrick | SBrick, SBrick Plus (4 canaux) | GATT propriétaire documenté | 3 | Supporté |
| BuWizz | BuWizz 2.0, BuWizz 3.0 Pro (modes de puissance, ports PU sur 3.0) | GATT propriétaire documenté | 3 | Supporté |
| Circuit Cubes | Cubes moteur/batterie (3 canaux) | GATT (UART BLE) | 3 | Expérimental |
| Mould King | Modules 4.0, 6.0 et compatibles | *Advertising* BLE (sans connexion) | 4 | Expérimental |
| CaDA | Récepteurs CaDA (voitures, engins) | *Advertising* BLE | 4 | Expérimental |
| PFx Brick | PFx Brick (BLE) | GATT documenté | 4 | Envisagé |
| Pybricks | Tout hub LEGO flashé avec Pybricks (programme générique fourni, qui reçoit les consignes du démon) | Pybricks BLE | 4 | Envisagé |

Seuls les hubs **Bluetooth** sont dans le périmètre. Les hubs non Bluetooth
(IR Power Functions, Build HAT…) sont exclus pour le moment (§1).

### Manettes et entrées
| Famille | Modèles | Pilote Linux | Lot | Niveau visé |
|---|---|---|---|---|
| Xbox | **Xbox Wireless Controller (Series X\|S, BLE), déjà appairée** | `hid-microsoft` / `xpadneo` | 1 | **Référence** |
| | Xbox One / Series en USB, Xbox 360 filaire | `xpad` | 2 | Supporté |
| | Xbox avec adaptateur sans fil Microsoft | `xone` (module externe) | 2 | Expérimental |
| PlayStation | DualShock 4, DualSense, DualSense Edge (BT et USB) | `hid-playstation`, `hid-sony` | 2 | Supporté |
| Nintendo | Switch Pro, Joy-Con (séparés ou en paire) | `hid-nintendo` (+ `joycond` pour les paires) | 2 | Supporté |
| Autres manettes | 8BitDo (tous modes), Stadia, Steam Controller, manettes HID génériques | evdev | 2 | Supporté via la base de correspondances, sinon apprentissage |
| LEGO | Télécommande Powered Up 88010 (2 × +/stop/−, bouton vert) | LWP3, BLE (lue par brickd, pas par le noyau) | 2 | Supporté |
| Divers | Clavier, pavé numérique USB, joystick, palonnier | evdev | 3 | Expérimental |
| Capteurs | Gyroscope / accéléromètre des manettes PlayStation et Nintendo, utilisés comme axes | evdev (périphérique *motion* séparé) | 4 | Envisagé |

La télécommande 88010 complète bien un train City : c'est la télécommande
d'origine du City Hub, et brickd la traite comme une manette (mapping,
profils, failsafe).

### Normalisation des manettes
- brickd traduit les codes evdev en noms stables (`A`, `LT`, `LS_X`…) grâce
  à des tables intégrées par famille de pilotes : Xbox (`xpad`, `xpadneo`,
  `hid-microsoft`/`hid-generic` en BLE), PlayStation (`hid-playstation`,
  `hid-sony`), Nintendo (`hid-nintendo`), manettes HID génériques. Les noms
  suivent la position des boutons : sur une manette PlayStation, `A` = croix,
  `B` = rond, etc.
- Envisagé : import de la base communautaire **SDL GameControllerDB**
  (`/etc/brickd/gamecontrollerdb.d/*.txt`) pour les manettes que ces tables
  ne couvrent pas.
- Manette inconnue : brickd utilise les noms bruts
  (`raw:key:0x2c0`, `raw:abs:0x5`). Le mode apprentissage marche dans tous
  les cas, puisqu'on appuie sur la touche sans la nommer.

---

## 3. Architecture

```
                 ┌──────────────── brickd (tokio) ────────────────┐
 /dev/input/*  → │ InputManager ─┐                                │
  (evdev, udev)  │  ├ evdev      ├→ Mapper → OutputMixer → Tick → │ → DeviceManager ─┬→ BlueZ (D-Bus, bluer)
 télécommande    │  └ LWP3 88010 │    (profil actif)   (20–50 Hz) │   ├ GATT : LWP3, SBrick, BuWizz, Circuit Cubes…
  88010 (BLE)  → │  ControlAPI ──┘                                │   ├ advertising : Mould King, CaDA
                 │       ▲                                        │
                 └───────┼────────────────────────────────────────┘
                         │ socket Unix /run/brickd/brickd.sock (JSON-RPC)
                     brickctl
```

### 3.1 Crates envisagées
| Besoin | Crate |
|---|---|
| Async | `tokio` |
| Bluetooth (BlueZ, scan, GATT, *advertising*, appairage) | `bluer` (Linux natif ; préféré à `btleplug` car il gère l'advertising et l'appairage) |
| Manettes | `evdev` (lecture + vibration force feedback), `udev` / `tokio-udev` (branchement à chaud) |
| CLI | `clap` (commandes), `inquire` ou `dialoguer` (assistants), `ratatui` (écran `monitor`) |
| Configuration | `serde` + `toml_edit` (préserve commentaires et ordre lors des modifications par la CLI) |
| Journalisation | `tracing` + `tracing-journald` |
| systemd | `sd-notify` (READY, WATCHDOG, STATUS) |

### 3.2 Modèle de pilotes

Objectif : ajouter un hub ou une manette = écrire un pilote et l'enregistrer.
Le mapping, la configuration, la CLI et le failsafe ne changent pas.

**Hubs** : chaque famille fournit une fabrique (détection) et un pilote
(pilotage). Le pilote décrit ses capacités au lieu de les coder en dur
ailleurs.

```rust
/// Enregistrée dans un registre global ; une par famille de hubs.
trait HubFactory: Send + Sync {
    fn family(&self) -> &'static str;                  // "lego-lwp3", "sbrick"…
    fn support_level(&self, model: &Model) -> SupportLevel;
    /// Reconnaît un hub à partir d'une annonce BLE (données fabricant, UUID).
    fn matches(&self, adv: &Advertisement) -> Option<Model>;
    /// Hubs non détectables au scan (récepteurs à advertising) : procédure guidée.
    fn manual_setup(&self) -> Option<&dyn SetupGuide> { None }
    fn create(&self, cfg: &HubConfig) -> Box<dyn HubDriver>;
}

#[async_trait]
trait HubDriver: Send {
    fn capabilities(&self) -> &HubCapabilities;        // ports, types de sortie, LED, batterie…
    async fn connect(&mut self) -> Result<()>;
    async fn attached_devices(&mut self) -> Result<Vec<(Port, DeviceKind)>>; // si le hub sait le dire
    async fn set_outputs(&mut self, batch: &[(Port, Output)]) -> Result<()>; // un envoi groupé par tick
    async fn stop_all(&mut self) -> Result<()>;        // failsafe
    async fn identify(&mut self) -> Result<()>;        // LED clignote / à-coup moteur
    fn battery(&self) -> Option<u8>;
}

enum Output { Power(f32), ServoAngle(i16), Step(i32), Light(f32), HubLed(Rgb) }
```

Deux modes de transport Bluetooth partagent ce même trait :
- **Connecté (GATT)** : LWP3, SBrick, BuWizz, Circuit Cubes, PFx Brick.
- **Diffusion (*advertising*)** : Mould King, CaDA. Pas de connexion :
  brickd émet en continu des annonces BLE contenant les consignes. Pas
  d'accusé de réception non plus : le failsafe envoie plusieurs fois la
  consigne d'arrêt.

**Entrées** : même principe, avec des sources qui produisent des événements
normalisés.

```rust
#[async_trait]
trait InputSource: Send {
    fn id(&self) -> &ControllerId;                     // adresse BT, uniq, chemin USB
    fn layout(&self) -> &Layout;                       // boutons/axes disponibles, noms normalisés
    async fn next_event(&mut self) -> Option<InputEvent>; // None = déconnexion → failsafe
    async fn rumble(&mut self, _: Rumble) -> Result<()> { Ok(()) }
    async fn set_led(&mut self, _: Rgb) -> Result<()> { Ok(()) } // DualSense, 88010…
}
```
Implémentations : `EvdevSource` (toutes les manettes vues par le noyau) et
`Lwp3RemoteSource` (télécommande 88010, lue directement en BLE).

**Modularité à la compilation** : une *feature* Cargo par famille
(`lwp3`, `sbrick`, `buwizz`, `circuitcubes`, `mouldking`, `cada`,
`pfxbrick`, `wedo2`, `pybricks`). Toutes sont activées par défaut ; une version
minimale reste possible pour les petites cibles.

**Aide à l'ajout de nouveaux modèles** :
- `brickctl debug adverts` enregistre les annonces BLE à proximité, avec les
  données fabricant, pour identifier un hub inconnu.
- `brickctl debug input` affiche les événements evdev bruts d'une manette.
- Les deux produisent un fichier à joindre à une demande de support.

### 3.3 Boucle de sortie
- Les entrées mettent à jour un **état cible** par canal ; une boucle à
  fréquence fixe (défaut 30 Hz, configurable) n'envoie que les canaux modifiés.
- Écritures BLE « sans réponse » et regroupées par hub pour limiter la latence.
- Latence cible entrée → écriture BLE : < 30 ms (P95) sur un Raspberry Pi 4.

### 3.4 Sûreté (failsafe)
| Événement | Réaction |
|---|---|
| Manette déconnectée | Tous les canaux liés à cette manette à 0 en < 100 ms |
| Hub déconnecté | Reconnexion avec délai croissant (1 s → 30 s), état remis à 0 au retour |
| Arrêt du démon (SIGTERM) | `stop_all` sur chaque hub avant de quitter |
| Démon bloqué | Watchdog systemd (`WatchdogSec=10`) → redémarrage |
| Arrêt d'urgence | Combinaison configurable (défaut : bouton Xbox maintenu 1 s) |

---

## 4. Configuration

### 4.1 Emplacements
| Fichier | Rôle |
|---|---|
| `/etc/brickd/brickd.toml` | Réglages du démon (fréquence, socket, journalisation) |
| `/etc/brickd/creations/<nom>.toml` | Une création par fichier (hubs, profils, associations, séquences) |
| `/var/lib/brickd/state.toml` | État d'exécution : création/profil actifs, dernières adresses vues |

Les fichiers restent lisibles et éditables à la main ; `brickctl` les modifie
en préservant les commentaires. `brickctl config check` valide la syntaxe et
la cohérence (hub inexistant, canal hors limites, conflit d'associations…).
Le démon recharge à chaud sur `SIGHUP` ou `brickctl reload`.

### 4.2 Exemple de création

Exemple de référence : un City Hub 88009 et la manette Xbox déjà appairée.

```toml
# /etc/brickd/creations/train.toml
name = "train"
description = "Train City : moteur 88011 sur A, lumières 88005 sur B"

[hubs.loco]
type = "lego-city"               # City Hub 88009, détecté au scan
address = "90:84:2B:12:34:56"    # (exemple) relevée par l'assistant
led = "blue"

[hubs.loco.channels]             # le City Hub n'a que A et B
A = { kind = "motor", device = "train-motor-88011" }
B = { kind = "light", device = "lights-88005" }

[controllers.pad1]
mac = "44:16:22:FE:D8:D4"        # Xbox Wireless Controller déjà appairée
name = "Xbox Wireless Controller"

[profiles.conduite]
default = true

# Vitesse par crans, comme un vrai train
[[profiles.conduite.bindings]]
input = "pad1:RB"
target = "loco:A"
mode = "train-step"
step = 1                         # +1 cran
steps = 5                        # 5 crans par sens (20 % par cran)

[[profiles.conduite.bindings]]
input = "pad1:LB"
target = "loco:A"
mode = "train-step"
step = -1

[[profiles.conduite.bindings]]
input = "pad1:X"
target = "loco:A"
action = "stop"                  # arrêt immédiat du train

# Conduite fine à la gâchette (alternative aux crans)
[[profiles.conduite.bindings]]
input = "pad1:RT"
target = "loco:A"
mode = "axis"
range = "positive"
curve = "exponential"
max = 80

# Lumières : A allume ou éteint, flèches haut/bas règlent l'intensité
[[profiles.conduite.bindings]]
input = "pad1:A"
target = "loco:B"
mode = "toggle"
value = 100

[[profiles.conduite.bindings]]
input = "pad1:DPad_Up"
target = "loco:B"
mode = "step"
step = 20                        # +20 % de luminosité par appui

[[profiles.conduite.bindings]]
input = "pad1:DPad_Down"
target = "loco:B"
mode = "step"
step = -20

[[profiles.conduite.bindings]]
input = "pad1:B"
action = "stop-all"

[profiles.manoeuvre]
inherit = "conduite"
max = 35                         # bride toutes les sorties du profil

[profile_switch]
next = "pad1:Guide+DPad_Right"
prev = "pad1:Guide+DPad_Left"
```

La manette est reconnue par son adresse Bluetooth (`mac`), qui correspond au
champ `uniq` d'evdev. La faire reconnaître seulement par son nom reste
possible, mais c'est ambigu dès qu'il y a deux manettes Xbox.

### 4.3 Noms d'entrées normalisés
Les codes evdev varient selon le pilote (`xpad`, `hid-microsoft`, `xpadneo` :
X et Y sont parfois inversés). brickd expose des noms stables
(`A B X Y LB RB LT RT LS_X LS_Y RS_X RS_Y DPad_* Start Back Guide LS RS Share`)
grâce aux tables de correspondance décrites au §2 bis. Noms propres à la
télécommande 88010 : `L_Plus L_Stop L_Minus R_Plus R_Stop R_Minus Green`.
Le mode apprentissage (§5.4) contourne de toute façon le problème : on
appuie sur la touche plutôt que de la nommer.

Pour une création portable entre manettes, l'association peut viser un
**rôle** (`input = "any:RT"`) au lieu d'une manette précise : toute manette
connectée qui possède `RT` pilote alors le canal.

---

## 5. CLI `brickctl`

Principe : chaque assistant interactif a un équivalent non interactif
(options) pour les scripts. Les assistants communiquent avec le démon pour
scanner, tester et identifier en direct ; si le démon est arrêté,
`brickctl` peut lancer ses propres opérations BLE (option `--offline`).

### 5.1 Vue d'ensemble

```
brickctl setup                      # assistant complet : 1re installation
brickctl status                     # démon, hubs (batterie, RSSI), manettes, profil actif
brickctl monitor                    # écran temps réel : entrées manette + sorties par canal

brickctl creation list|new|use|rm|rename|export|import
brickctl hub      scan|add|list|identify|rename|rm|test|types
brickctl controller scan|add|list|test|rm|types|calibrate
brickctl map      [--profile P]     # assistant de mapping (mode apprentissage)
brickctl binding  list|add|edit|rm
brickctl profile  list|new|use|copy|rm
brickctl sequence list|new|edit|run|rm
brickctl template list|apply        # préréglages : voiture, train, grue, chenillé

brickctl config   check|edit|path|reload
brickctl service  install|enable|start|stop|logs
brickctl doctor                     # diagnostic : BlueZ, droits, pilote manette, firmware
brickctl debug    adverts|input     # captures brutes pour ajouter un modèle inconnu
```

Dans `hub add`, les hubs détectés affichent leur niveau de support. Pour les
hubs qui ne se signalent pas au scan (récepteurs Mould King, CaDA),
l'assistant propose « Ajouter un hub qui n'apparaît pas dans la liste » et
déroule la procédure propre au modèle.

### 5.2 Assistant « ajouter un hub » (`brickctl hub add`)

```
$ brickctl hub add
? Création cible : train
Allumez le hub (bouton vert) — recherche pendant 15 s…

  #  Type                      Nom        Adresse            Signal
  1  LEGO City Hub (88009)     HUB NO.4   90:84:2B:12:34:56  ▂▄▆█
  2  LEGO City Hub (88009)     HUB NO.4   90:84:2B:AB:CD:EF  ▂▄__

? Hub(s) à ajouter (espace pour cocher) : [x] 1  [ ] 2
→ Hub 1 : la LED clignote. C'est bien lui ? (O/n)
? Nom pour ce hub : loco
? Couleur de LED : bleu
  Port A : moteur de train 88011 détecté → canal « moteur »
  Port B : lumières 88005 détectées      → canal « lumière »
? Renommer le hub dans sa mémoire (nom visible au scan) en « loco » ? (O/n)
✔ Hub "loco" ajouté. Test rapide (A : 20 % pendant 1 s, B : clignotement) ? (O/n)
```

Avec deux City Hubs identiques (même nom « HUB NO.4 »), seul le clignotement
de la LED permet de savoir lequel est lequel. D'où l'option d'écrire un nom
distinct dans le hub (propriété *Advertising Name* de LWP3).

Points clés :
- Scan filtré sur les types connus (identification par données de fabricant /
  UUID de service), tri par signal.
- **Ajout de plusieurs hubs en une passe.**
- **Identification physique** (LED clignote, à-coup moteur) pour distinguer
  deux hubs identiques.
- **Détection des moteurs branchés** (LWP3 fournit le type d'appareil par port)
  pour proposer le bon type de canal.
- Hubs à *advertising* (Mould King, CaDA) : pas de scan possible, l'assistant
  guide la procédure d'appairage propre au modèle (canal 1/2/3…).

### 5.3 Assistant « ajouter une manette » (`brickctl controller add`)

Cas nominal : la manette est déjà appairée à ce PC.

```
$ brickctl controller add
Manettes déjà appairées à ce PC :
  1  Xbox Wireless Controller  44:16:22:FE:D8:D4  appairée, de confiance, éteinte
Manettes connectées en USB :
  (aucune)
  → ou [N] appairer une nouvelle manette Bluetooth

? Choix : 1
Allumez la manette (bouton Xbox)… connectée ✔  (/dev/input/event21, pilote hid-microsoft)
? Nom : pad1
Appuyez sur A pour vérifier… ✔  (vibration envoyée)
✔ Manette "pad1" ajoutée et associée à la création "train".
```

Si la reconnexion échoue (manette appairée depuis à un autre appareil) :

```
✘ La manette ne se reconnecte pas (20 s).
  Elle a probablement été appairée à un autre appareil depuis.
? Supprimer l'ancien appairage et en refaire un ? (O/n)
Maintenez le bouton Pair de la manette jusqu'au clignotement rapide…
  Appairage… confiance… connexion… ✔
```

Points clés :
- Les appairages existants de BlueZ sont réutilisés : aucune manipulation
  pour une manette déjà connue du PC.
- Seules les manettes sont listées, pas les casques, enceintes, etc.
- Appairage BlueZ intégré (*pair* + *trust*) : plus besoin de `bluetoothctl`.
- `brickctl doctor` vérifie : version du firmware (BLE requis pour Xbox One
  ancienne génération), présence de `xpadneo` conseillée,
  mode ERTM, droits sur `/dev/input`.
- Reconnexion automatique : la manette étant « de confiance », il suffit de
  l'allumer.

### 5.4 Assistant « mapper les touches » (`brickctl map`)

Chaque sortie a un **rôle**, demandé à l'ajout du hub (« À quoi sert le
port A ? ») : traction, lumières, direction ou grue. Les assistants parlent
de ces rôles, jamais de `hub:port`.

**Modèles** (train, voiture, chenille) : une disposition complète est
proposée d'un coup, avec aperçu, puis gardée ou personnalisée ; ensuite,
vérification du sens des moteurs (ils bougent, on confirme).

**Écran manette** : ce que fait chaque commande, en langage courant.

```
« tchou-tchou » · profil « normal » · pad1

LT        reculer progressivement   │ RT        avancer progressivement
LB        ralentir d'un cran        │ RB        accélérer d'un cran
stick G ↕ —                         │ stick D ↕ monter et descendre la grue
croix ↑   lumières plus fort        │ Y         ARRÊT GÉNÉRAL
croix ↓   lumières moins fort       │ A         lumières marche / arrêt
croix ←   —                         │ X         arrêt du train
Xbox maintenu 1 s : arrêt d'urgence (réglage de brickd)

Appuyer sur une commande de la manette pour la modifier · Entrée : menu · q : terminer
```

- Appuyer sur une commande la sélectionne : changer ce qu'elle fait, ajouter
  une action, effacer, échanger avec une autre commande.
- Changer une commande part de l'**intention** : « piloter la traction » →
  « avancer progressivement » (choix filtrés selon bouton, gâchette ou
  stick), puis **essai immédiat** sur le matériel ; si le moteur tourne dans
  le mauvais sens, la sortie est inversée.
- Menu (Entrée) : appliquer un modèle, essayer (les moteurs réagissent à la
  manette), vérifier le sens des moteurs, combinaison de changement de
  profil, liste détaillée, annuler la dernière modification.
- Les réglages fins (zone morte, courbe, puissance max) restent dans le
  fichier TOML (`brickctl creation edit`).

### 5.5 Assistant global (`brickctl setup`)
Enchaîne : vérifications (`doctor`) → création → hubs → manette → mapping →
installation et activation du service → test final.


### 5.6 Firmware des hubs (`brickctl hub firmware`)

Les hubs LEGO LWP3 (City, Technic, Move, Spike Essential) ont un chargeur
d'amorçage (*bootloader*) accessible en BLE : hub éteint, appui long sur le
bouton jusqu'au clignotement violet. Il expose son propre service GATT
(`00001625-1212-efde-1623-785feabcd123`) qui permet d'effacer et d'écrire la
mémoire flash. C'est ce qu'utilisent les outils de Pybricks.

```
brickctl hub firmware info <hub>            # version actuelle (propriété LWP3 0x03)
brickctl hub firmware flash <fichier> [--hub <adresse>]
```

- Formats acceptés : archive Pybricks (`firmware.zip` + `firmware.metadata.json`),
  image binaire brute (`.bin`) d'un firmware LEGO ou autre.
- brickd ne télécharge ni ne redistribue de firmware : l'utilisateur fournit
  le fichier. L'assistant vérifie que l'image correspond au modèle de hub
  (identifiant de hub annoncé par le bootloader, taille de la flash).
- Le démon suspend le pilotage du hub pendant l'opération, affiche la
  progression, puis vérifie la somme de contrôle avant de redémarrer le hub.
- Un hub passé sous un autre firmware que LWP3 n'est plus pilotable en LWP3 :
  l'assistant prévient et propose de le retirer des créations, ou de le
  déclarer comme hub `pybricks` (pilote du lot 4).
- Niveau : expérimental. Une coupure pendant l'écriture laisse le hub en
  mode bootloader, d'où l'on peut toujours relancer l'écriture.

---

## 6. Intégration système

### 6.1 Unité systemd
```ini
[Unit]
Description=brickd - pilotage de hubs Bluetooth par manette
After=bluetooth.service
Wants=bluetooth.service

[Service]
Type=notify
ExecStart=/usr/bin/brickd
ExecReload=/bin/kill -HUP $MAINPID
User=brickd
Group=brickd
SupplementaryGroups=input
RuntimeDirectory=brickd
StateDirectory=brickd
ConfigurationDirectory=brickd
WatchdogSec=10
Restart=on-failure
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes

[Install]
WantedBy=multi-user.target
```

### 6.2 Droits
- Utilisateur système `brickd` (créé par `systemd-sysusers`).
- Politique D-Bus `/usr/share/dbus-1/system.d/brickd.conf` autorisant
  `brickd` à parler à `org.bluez`.
- Accès manettes via le groupe `input` (ou règle udev dédiée).
- Socket de contrôle `/run/brickd/brickd.sock` en mode 0660, groupe `brickd` :
  ajouter son utilisateur à ce groupe pour utiliser `brickctl` sans sudo.

### 6.3 Distribution
- Binaires x86_64, aarch64 et armv7 construits dans un conteneur Debian 12
  (`scripts/build-release.sh`), libdbus intégrée : aucune bibliothèque à
  installer sur la cible hormis BlueZ.
- Paquets : AUR (PKGBUILD), `.deb` (`cargo-deb`), `cargo install`.
- `brickctl service install` pour les installations hors paquet.

---

## 7. API de contrôle (socket Unix)

JSON-RPC 2.0, une requête par ligne. Méthodes principales :
`status`, `scan_hubs`, `identify_hub`, `scan_controllers`, `pair_controller`,
`watch_inputs` (flux), `watch_outputs` (flux), `set_output` (test manuel),
`use_creation`, `use_profile`, `reload`, `stop_all`.
Cette API sert à `brickctl` et permettra plus tard une interface web ou
Home Assistant sans toucher au démon.

---

## 8. Exigences non fonctionnelles

| Sujet | Exigence |
|---|---|
| Latence | < 30 ms P95 entrée → BLE (RPi 4), < 15 ms sur PC |
| Ressources | < 15 Mo RAM, < 3 % CPU au repos sur RPi 4 |
| Plateformes | Linux **x86_64** (PC), **aarch64** (Raspberry Pi 3/4/5 en 64 bits, recommandé) et **armv7** (Raspberry Pi 2/3/4 en 32 bits) ; glibc ≥ 2.34 (Raspberry Pi OS bookworm, Debian 12, Ubuntu 22.04 et plus récents) |
| Démarrage | Prêt (sd_notify READY) en < 2 s après BlueZ |
| Robustesse | 24 h de fonctionnement avec déconnexions répétées sans fuite |
| Journaux | journald, niveaux configurables, `brickctl service logs` |
| Tests | Pilote de hub simulé + manette virtuelle (`uinput`) pour les tests d'intégration sans matériel |
| Langue | Messages (CLI, aide, journaux du démon, installation) en français si la locale est française, en anglais sinon : `BRICKD_LANG`, puis `LC_ALL` / `LC_MESSAGES` / `LANG`, puis `/etc/locale.conf` ; réglage `language = "fr"` ou `"en"` dans `brickd.toml` pour le démon |

---

## 9. Découpage en lots

| Lot | Contenu |
|---|---|
| **1 — MVP** | Démon + systemd, LWP3 validé sur le **City Hub 88009** (moteur de train 88011, lumières 88005, moteurs simples), reprise de la **manette Xbox déjà appairée** (`44:16:22:FE:D8:D4`), associations bouton/axe, **mode train par crans**, failsafe, `hub add`, `controller add`, `map` avec apprentissage, `status`, `monitor`, `doctor`. **Les interfaces `HubFactory` / `HubDriver` / `InputSource` sont posées dès ce lot**, ainsi que les pilotes simulés de test, pour que les lots suivants n'ajoutent que des pilotes |
| **2** | Famille LEGO : Technic Hub 88012, Move Hub 88006, train Duplo, télécommande 88010. Toutes les manettes evdev (Xbox USB, PlayStation, Nintendo, 8BitDo…). Servos et pas à pas, profils multiples et bascule, modèles |
| **3** | SBrick / SBrick Plus, BuWizz 2 / 3, Circuit Cubes, séquences, multi-manettes, clavier et joysticks |
| **4** | Mise à jour du firmware des hubs LEGO (§5.6), hubs par *advertising* (Mould King, CaDA), PFx Brick, Spike, WeDo 2.0, Pybricks, gyroscopes des manettes, import BrickController 2 |

La cible de référence (88009 + Xbox) reste testée sur le matériel réel à
chaque lot : une régression sur ce couple bloque la version.

---

## 9 bis. État d'avancement (2026-12-05)

| Lot | Réalisé | Reste à faire |
|---|---|---|
| 1 | Démon, City Hub 88009 (LWP3), manettes evdev dont la Xbox déjà appairée, mapping complet (boutons, axes, crans, pas, bascules, actions, combinaisons, profils hérités), failsafe, socket de contrôle, toutes les commandes et assistants de `brickctl`, service systemd | Validé sur le matériel réel (City Hub + manette Xbox) ; écran manette et rôles des sorties ; tests de sûreté avec hub simulé |
| 2 | Technic, Move, Duplo, Spike par le pilote LWP3 commun ; télécommande 88010 ; servos alignés sur la position absolue des moteurs angulaires, assistant `hub servo` ; pas à pas ; modèles train/voiture/chenille ; binaires x86_64, aarch64, armv7 | Essais sur ces hubs |
| 3 | SBrick/SBrick Plus, BuWizz 2/3, Circuit Cubes, WeDo 2.0 (expérimentaux) ; séquences ; multi-manettes ; claviers en option | Essais sur ces hubs |
| 4 | Mise à jour du firmware par le chargeur LEGO (image binaire complète) ; pilote Pybricks + programme du hub ; version du firmware dans `status` | Mould King, CaDA, PFx Brick (protocoles à documenter sur matériel) ; gyroscopes des manettes ; import BrickController 2 ; archives Pybricks (`.zip`) : passer par `pybricksdev flash` |

## 10. Questions ouvertes

1. Une création active à la fois, ou plusieurs en parallèle (une par manette) ?
2. Retours vers la manette : vibration quand un hub se déconnecte / batterie
   faible ? (proposé : oui, désactivable)
3. Matériel cible principal : Raspberry Pi ou PC ? (influence les tests de
   performance et le paquetage prioritaire)
