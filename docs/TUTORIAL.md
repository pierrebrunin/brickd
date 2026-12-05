# Tutorial: from zero to a train driven by a gamepad

*[Version française](TUTORIEL.md)*

This tutorial takes you, step by step, from a bare Linux machine to a LEGO
train driven with a gamepad:

1. [Prerequisites](#1-prerequisites)
2. [Install brickd and its service](#2-install-brickd-and-its-service)
3. [Create a creation](#3-create-a-creation)
4. [Add a hub](#4-add-a-hub)
5. [Add a controller](#5-add-a-controller)
6. [Configure the mapping](#6-configure-the-mapping)
7. [Drive, and everyday commands](#7-drive)
8. [Troubleshooting](#8-troubleshooting)

The example uses a **LEGO City Hub 88009** (train motor on port A, lights on
port B) and an **Xbox Wireless Controller**, on a **Raspberry Pi 4** or a PC.
Other hubs and controllers work the same way.

> **Shortcut:** `brickctl setup` chains steps 3 to 6 in a single wizard.
> This tutorial runs each step on its own so you know what happens, and
> how to redo one later.

---

## 1. Prerequisites

### Hardware

- **A Linux computer with Bluetooth Low Energy (BLE)**:
  - Raspberry Pi 3, 4, 5, Zero W or Zero 2 W (built-in Bluetooth), Pi 4 or
    5 recommended;
  - any PC with Bluetooth 4.0 or later;
  - Pi 1/2 or a PC without Bluetooth: a USB dongle that supports **BLE**
    (Bluetooth 4.0+). Old Bluetooth 2.x/3.0 dongles cannot see LEGO hubs.
- **A LEGO hub with the original LEGO firmware** (City Hub 88009, Technic
  Hub 88012, Move Hub, Mario…; `brickctl hub types` lists them all).
- **A gamepad**: Xbox (Bluetooth or USB), PlayStation 4/5, Switch Pro,
  8BitDo, or any USB gamepad. The LEGO Powered Up remote 88010 also works.

### System

A recent Linux (glibc ≥ 2.34): Raspberry Pi OS bookworm or later, Debian 12,
Ubuntu 22.04 or later, Arch…

### Bluetooth stack (BlueZ)

```sh
sudo apt update
sudo apt install bluez
sudo apt install pi-bluetooth        # Raspberry Pi OS only
sudo systemctl enable --now bluetooth
```

Reboot if you just installed `pi-bluetooth`, then check:

```sh
bluetoothctl list
```

Expected: one line `Controller XX:XX:XX:XX:XX:XX …`. If nothing shows up:

```sh
sudo rfkill unblock bluetooth
```

and on a Raspberry Pi, remove any `dtoverlay=disable-bt` line from
`/boot/firmware/config.txt`, then reboot.

Check that the adapter supports Bluetooth Low Energy:

```sh
sudo btmgmt info | grep -i settings
```

The `supported settings` line must contain **`le`**. If it does not, the
adapter is too old for LEGO hubs: use another one.

Optional, with the hub switched on (press its green button, the LED
blinks):

```sh
bluetoothctl --timeout 15 scan le
```

A line with `Smart Hub` or an address starting with `90:84:2B` shows that
the Bluetooth side is ready.

> **Raspberry Pi tip:** Bluetooth and 2.4 GHz Wi-Fi share the same radio.
> Prefer Ethernet or 5 GHz Wi-Fi, keep USB 3.0 devices (blue ports) away
> from the Pi while driving, and avoid metal cases.

---

## 2. Install brickd and its service

### Download and install

```sh
curl -fsSL https://github.com/pierrebrunin/brickd/releases/latest/download/get.sh | sh
```

The script detects the architecture (x86_64, aarch64, armv7), verifies the
download, installs `brickd` and `brickctl` in `/usr/local/bin`, then asks:

```
Install the brickd service (start automatically at boot)? [Y/n]
```

Answer **Y**. The installer then:

- creates a system user `brickd` (member of the `input` group, to read the
  controllers);
- allows this user to talk to BlueZ over D-Bus;
- installs and starts the `brickd.service` systemd unit;
- adds **your** user to the `brickd` group, so `brickctl` can talk to the
  daemon without `sudo`.

**Log out and back in** (or reboot) so the new group takes effect.

> Already have an archive (`brickd-aarch64.tar.gz`…)? Extract it and run
> `sudo brickd-*/install.sh`. Building from source? See the
> [README](../README.md#installation); then run
> `sudo brickctl service install` and `sudo brickctl service enable`.

### Check

```sh
brickctl doctor
```

Expected (the hub and controller sections are empty for now):

```
System
✔ bluetooth.service active
✔ Bluetooth adapter on
✔ brickd service installed

Daemon
✔ brickd 0.1.0 answers on /run/brickd/brickd.sock
```

If `brickctl` says it cannot reach the daemon, check that you logged in
again after the installation (`id` must list the `brickd` group), or look at
the daemon log: `brickctl service logs`.

---

## 3. Create a creation

A **creation** is one LEGO model: its hubs, its controllers and its
mapping profiles. It is stored in `/etc/brickd/creations/<name>.toml`.

```sh
brickctl creation new train
brickctl creation use train
```

`creation use` makes it the **active** creation: the one the daemon
drives, and the one the following commands work on (use `-c <name>` to
target another one).

---

## 4. Add a hub

Switch the hub on (green button: the LED blinks), then:

```sh
brickctl hub add
```

The wizard:

1. **Searches** for hubs for 10 seconds (`--seconds 20` for longer) and
   lists those it found, with their model.
2. **Asks which ones to add.** The LED of each selected hub then blinks
   red, so you know which one it is: *"The hub LED is blinking red. Is it
   this one?"*.
3. **Asks for a name** (e.g. `loco`) and **a LED colour**, which tells
   your models apart once they are running.
4. **Lists what is plugged in** and asks, for each port: *"What is port A
   for?"*:
   - **traction (forward, reverse)**: train or vehicle motor;
   - **the lights**;
   - **the steering**: a motor that turns left and right;
   - **the crane (raise, lower)**;
   - **nothing (free port)**.
5. **Tests the direction**: the motor runs briefly and the wizard asks
   *"Did the model go forward?"*. Answer **no, the other way** and the port
   is reversed in the configuration; no need to turn the motor around.

For our train: port **A → traction**, port **B → the lights**.

Useful afterwards:

```sh
brickctl hub list              # hubs of the creation
brickctl hub identify loco     # blink the LED, list what is plugged in
brickctl hub test loco A       # run port A to check the wiring
brickctl hub servo loco B      # steering servo: travel and centre
```

> The hub must not be connected to anything else (LEGO app on a phone,
> another computer running brickd): a connected hub stops advertising and
> becomes invisible.

---

## 5. Add a controller

```sh
brickctl controller add
```

The wizard offers:

- the controllers **already known** to the computer (paired before, or
  plugged in over USB): pick one and switch it on;
- **Pair a new Bluetooth controller**;
- **LEGO Powered Up remote 88010**.

### Pairing a Bluetooth controller

Choose *Pair a new Bluetooth controller*, then put the controller in
pairing mode:

| Controller | Pairing mode |
|---|---|
| Xbox | switch it on, then hold the small pairing button on the top edge until the Xbox logo blinks **fast** |
| PlayStation 4/5 | hold **Share** (or **Create**) + **PS** until the light bar flashes |
| Switch Pro | hold the small button on the top edge, next to the USB port |

brickd searches for 60 seconds, pairs, marks the controller as trusted and
connects it. Next time, switching the controller on is enough: it
reconnects by itself.

> A Bluetooth controller remembers **one computer at a time**. Once paired
> with the Raspberry Pi, it has to be paired again to be used with a PC,
> and the other way round.

### Check

```sh
brickctl controller test
```

Press buttons and move the sticks: each control shows up with its name
(`A`, `RT`, `LS_X`, `DPad_Up`…) and its value. brickd always uses **Xbox
names, by position**: on a PlayStation controller, `A` is the bottom button
(cross), `Y` the top one (triangle).

---

## 6. Configure the mapping

The **mapping** says what each control does. It lives in a **profile**
(e.g. `driving`); a creation can have several and switch between them
from the controller.

```sh
brickctl map
```

### Start from a template

When the profile is empty, `brickctl map` first asks *"Start from a
template?"*. Templates adapt to the roles of your ports: a steering or
crane port, if any, gets a stick as well.

| Template | Layout |
|---|---|
| `train` | **RT** forward progressively, **LT** reverse progressively, **RB / LB** speed up / slow down one step, **X** stop the train, **Y** stop everything, **A** lights on / off, **D-pad ↑ / ↓** brighter / dimmer |
| `voiture` (car) | **RT / LT** forward / reverse, **left stick** steering, **X** stop, **Y** stop everything, **A** lights |
| `chenille` (tracked vehicle) | one stick per track |

The wizard shows the layout it is about to apply (*"This layout:"*);
choose **keep it**. You can also apply a template directly:
`brickctl map --template train`.

### The controller screen

Then comes the controller screen: every control in use and what it does,
for example:

```
“train” · profile “driving” · pad1

  RT        loco:A  go forward progressively
  LT        loco:A  reverse progressively
  RB        loco:A  speed up one step
  …

Press a control on the controller to change it · Enter: menu · q: finish
```

**To change a control, press it on the controller.** The wizard asks:

1. **what it should do**: the role of the output (traction, lights,
   steering, crane), then the action, in plain words: *go forward
   progressively*, *go forward while pressed*, *speed up one step*, *stop
   the train*, *on / off*, *next profile*…;
2. **which outputs** are involved, when several ports share a role (two
   motors for two locomotives, for instance).

A control that is already used offers: **Add another action**, **Clear**,
**Swap with another control**.

The **Enter** key opens the menu:

- **Check the motors' direction**: runs each motor and fixes the
  direction if needed;
- **Detailed list of bindings**;
- **Undo the last change**;
- **Finish**.

Changes are saved immediately and applied by the daemon: you can try them
while the train is on the track.

### Going further

```sh
brickctl binding list               # bindings of the profile, numbered
brickctl binding rm 3               # delete binding #3
brickctl profile new shunting       # a second profile
brickctl map -p shunting            # fill it in
brickctl profile switch             # controls that switch profiles
brickctl creation edit              # edit the TOML by hand (validated)
```

The format of the creation file is documented in
[examples/train.toml](../examples/train.toml) (comments in French).

---

## 7. Drive

Switch on the hub and the controller: the daemon connects both by itself
(after a reboot too). Then:

```sh
brickctl status     # hubs, battery, controllers, active profile
brickctl monitor    # live view: controls pressed and motor outputs
brickctl stop       # stop all motors
```

**Safety:**

- if the controller disconnects (out of range, battery), the motors it
  drives stop;
- holding the **Xbox button** for one second stops everything;
- stopping the service (`sudo systemctl stop brickd`) sets every motor to
  zero before disconnecting.

**Batteries:** brickd switches the hub off after 10 minutes without
controller input or running motor. Press its button to wake it up: brickd
reconnects. To change the delay, set `idle_off_min` in
`/etc/brickd/brickd.toml` (0 = never), then
`sudo systemctl reload brickd`.

---

## 8. Troubleshooting

Start with:

```sh
brickctl doctor
brickctl service logs
```

| Symptom | What to do |
|---|---|
| `hub: no advertisement received` | Switch the hub on (blinking LED). Make sure nothing else is connected to it: LEGO app, another computer running brickd. A hub running Pybricks needs the `pybricks` type. |
| No hub found during `hub add` | Same as above; also check `sudo btmgmt info` lists `le` (see [prerequisites](#bluetooth-stack-bluez)). |
| The hub connects, then drops every few seconds | Move closer, avoid 2.4 GHz Wi-Fi and USB 3.0 devices near the Pi, prefer Ethernet. |
| Pairing fails (`Authentication Canceled`…) | Put the controller back in pairing mode (fast blinking) and retry. If it still fails, pair it by hand (below), then run `brickctl controller add` and pick it from the list. |
| The controller is connected but nothing moves | `brickctl controller test`: do controls show up? Then `brickctl status`: is the creation active and the hub connected? |
| `writing the creation: Permission denied` | Versions before the fix: `sudo chown -R brickd:brickd /etc/brickd`, then retry. |
| `brickctl` cannot reach the daemon | Log out and back in after the installation (`brickd` group); `brickctl service status`. |

**Pairing a controller by hand**, with the controller in pairing mode:

```sh
bluetoothctl
# then, inside bluetoothctl:
agent on
default-agent
scan on
# wait for the controller to appear, e.g. "Xbox Wireless Controller 44:16:22:…"
pair 44:16:22:XX:XX:XX
trust 44:16:22:XX:XX:XX
connect 44:16:22:XX:XX:XX
scan off
exit
```
