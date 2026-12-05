# brickd

*[Français](README.fr.md) · Step-by-step tutorial: [docs/TUTORIAL.md](docs/TUTORIAL.md)*

Drive Bluetooth hubs (LEGO Powered Up…) with a gamepad, from a Linux PC or a
Raspberry Pi: no phone, no graphical interface.

- `brickd`: the daemon (systemd service) that connects to hubs and
  controllers and applies the mapping;
- `brickctl`: command-line configuration, with wizards.

Reference hardware: **LEGO City Hub 88009** and **Xbox Wireless Controller**
over Bluetooth. Other models are listed by `brickctl hub types` with their
support level (see [SPECIFICATIONS.md](SPECIFICATIONS.md), in French).

New here? Follow the **[tutorial](docs/TUTORIAL.md)**: from installing the
service to driving a train with a gamepad.

## Platforms

Linux x86_64 (PC), aarch64 (Raspberry Pi 3/4/5 with a 64-bit OS,
recommended) and armv7 (Raspberry Pi with a 32-bit OS). glibc ≥ 2.34:
Raspberry Pi OS bookworm, Debian 12, Ubuntu 22.04 or newer. BlueZ
(`bluetooth.service`) is the only runtime requirement.

## Prerequisite: Bluetooth (BlueZ)

```sh
sudo apt update
sudo apt install bluez
sudo apt install pi-bluetooth      # Raspberry Pi OS: starts the built-in chip
sudo systemctl enable --now bluetooth
```

Check (reboot first if you just installed `pi-bluetooth`):

```sh
bluetoothctl list                   # one "Controller …" line
sudo btmgmt info | grep -i settings # "le" (Bluetooth Low Energy) is listed
bluetoothctl --timeout 15 scan le   # hub switched on: "Smart Hub" or 90:84:2B:…
```

If `bluetoothctl list` prints nothing: `sudo rfkill unblock bluetooth`, and
remove any `dtoverlay=disable-bt` line from `/boot/firmware/config.txt`
(Raspberry Pi), then reboot.

Raspberry Pi 3/4/5, Zero W and Zero 2 W have built-in Bluetooth; Pi 1 and 2
need a USB dongle that supports **Bluetooth Low Energy** (Bluetooth 4.0 or
later). On Pi 3 and Zero, Bluetooth and 2.4 GHz Wi-Fi share the same radio:
if the link drops, use Ethernet or a USB Bluetooth dongle
(`adapter = "hci1"` in `/etc/brickd/brickd.toml`).

Once brickd is installed, `brickctl doctor` runs these checks again.

## Installation

Latest release, on a PC or a Raspberry Pi (detects the architecture, verifies
the checksum, asks whether to install the systemd service):

```sh
curl -fsSL https://github.com/pierrebrunin/brickd/releases/latest/download/get.sh | sh
```

Options, after `sh -s --`:

| Option | Effect |
|---|---|
| `--dev` | latest development build (`main` branch) |
| `--version 0.2.0` | a specific version |
| `--service` / `--no-service` | answers the service question in advance |

Development build, before any release is published:

```sh
curl -fsSL https://github.com/pierrebrunin/brickd/releases/download/dev/get.sh | sh -s -- --dev
```

Running the same command again updates brickd (the service is restarted if
it is running).

From a manually downloaded archive (`brickd-<target>.tar.gz`):

```sh
tar xzf brickd-aarch64.tar.gz
sudo brickd-*/install.sh
```

From source, on the target machine:

```sh
cargo build --release
sudo install -m755 target/release/brickd target/release/brickctl /usr/local/bin/
sudo brickctl service install     # brickd user, D-Bus rights, systemd unit
```

`service install` also adds your user to the `brickd` group (access to the
control socket): log out and back in afterwards.

Hubs must run the original LEGO firmware (a hub flashed with Pybricks no
longer speaks the LEGO protocol; see [below](#lego-hub-firmware-experimental)).

## First-time setup

```sh
brickctl setup
```

The wizard walks through:

1. the creation (one LEGO model = one creation);
2. searching and adding hubs: the LED blinks so you know which is which,
   then for each port "what is it for?" (traction, lights, steering, crane)
   and a direction test;
3. adding the controller: a controller already paired with the computer is
   reused as is, just switch it on;
4. mapping: a template (train, car, tracked vehicle) suggests a complete
   layout, then the controller screen shows what each control does; to
   change one, press it on the controller;
5. automatic start at boot.

Each step also exists on its own: `brickctl hub add`,
`brickctl controller add`, `brickctl map`. The [tutorial](docs/TUTORIAL.md)
details each of them.

## Day to day

```sh
brickctl status        # hubs, battery, controllers, profile
brickctl monitor       # live inputs and outputs
brickctl stop          # stop all motors
brickctl profile use shunting
brickctl doctor        # diagnostics
```

Safety: if the controller disconnects, its motors stop; holding the Xbox
button for one second stops everything; stopping the service sets every
motor to zero.

Batteries: a connected hub never switches itself off. brickd switches it off
after 10 minutes without controller input or running motor (`idle_off_min`
in `brickd.toml`, 0 to never switch off); pressing its button turns it back
on and brickd reconnects.

## LEGO hub firmware (experimental)

```sh
brickctl hub firmware info loco          # LEGO firmware version
brickctl hub firmware info boot          # hub in update mode
brickctl hub firmware flash image.bin    # full binary image, supplied by you
```

Update mode: with the hub off, hold the button until it blinks purple.
brickd does not download any firmware. For a Pybricks archive (`.zip`), use
`pybricksdev flash`.

A hub running Pybricks is driven with the `pybricks` type, after uploading
`packaging/pybricks/brickd_hub.py` to the hub once.

## Language

Messages are in French if the system language is French, in English
otherwise (`LC_ALL`, `LC_MESSAGES`, `LANG`, then `/etc/locale.conf` for the
service). To force it: `BRICKD_LANG=en brickctl …`, or `language = "en"` in
`/etc/brickd/brickd.toml` for the daemon.

## Configuration

Plain TOML files, readable and editable by hand (`brickctl creation edit`
validates before saving):

| File | Purpose |
|---|---|
| `/etc/brickd/brickd.toml` | daemon settings (rate, emergency stop, rumble, idle switch-off) |
| `/etc/brickd/creations/*.toml` | creations: hubs, controllers, profiles, bindings |
| `/var/lib/brickd/state.toml` | active creation and profiles |

Full commented example: [examples/train.toml](examples/train.toml).

## Development

Build the archives locally (docker or podman):

```sh
scripts/build-release.sh            # x86_64, aarch64 and armv7
scripts/build-release.sh aarch64    # a single target
```

GitHub Actions (`.github/workflows/build.yml`) checks every push and pull
request (formatting, clippy, tests, virtual gamepads through uinput) and
builds the three targets:

- push to `main`: `dev` pre-release, replaced on every push;
- tag `vX.Y.Z` (matching the version in `Cargo.toml`): published release.

```sh
git tag v0.1.0 && git push origin v0.1.0
```

```sh
cargo test --workspace
# Run the daemon without installing it:
export BRICKD_CONFIG_DIR=$PWD/dev/etc BRICKD_STATE_DIR=$PWD/dev/state BRICKD_SOCKET=/tmp/brickd.sock
cargo run -p brickd &
cargo run -p brickctl -- status
```

Without the `input` group, a daemon started by hand only sees the controllers
that systemd-logind grants to the logged-in user.

Layout:

- `crates/brick-core`: configuration, mapping engine, LWP3 protocol, control
  names, gamepad fixtures; no I/O, fully tested;
- `crates/brickd`: daemon (BlueZ through `bluer`, controllers through
  `evdev`);
- `crates/brickctl`: CLI (`clap`, `inquire`).
