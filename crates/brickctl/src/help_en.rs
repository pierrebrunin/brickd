//! Aide de la ligne de commande en anglais.
//!
//! clap lit l'aide dans les commentaires `///` (en français) à la
//! compilation ; en anglais, ces textes sont remplacés à l'exécution d'après
//! la table ci-dessous (chemin de la sous-commande, argument éventuel, texte).

use clap::Command;

/// (chemin, argument ou "", texte anglais)
const HELP: &[(&str, &str, &str)] = &[
    ("", "", "Configure brickd: Bluetooth hubs driven by gamepads"),
    ("", "creation", "Creation to use (default: the active creation)"),
    ("setup", "", "Full first-time setup wizard"),
    ("status", "", "Status of the daemon, hubs and controllers"),
    (
        "monitor",
        "",
        "Live screen: controller inputs and channel outputs",
    ),
    ("stop", "", "Stop all motors"),
    ("creation", "", "Creations (one LEGO model = one creation)"),
    ("creation list", "", "List creations"),
    ("creation new", "", "Create an empty creation"),
    ("creation use", "", "Activate a creation (driven by the daemon)"),
    ("creation none", "", "Deactivate the active creation"),
    ("creation show", "", "Show a creation"),
    ("creation check", "", "Check a creation"),
    (
        "creation edit",
        "",
        "Open a creation in $EDITOR, then validate it",
    ),
    ("creation rm", "", "Delete a creation"),
    (
        "creation export",
        "",
        "Write a creation to a file (or standard output)",
    ),
    ("creation import", "", "Import a creation file"),
    (
        "creation import",
        "name",
        "Creation name (default: the file's `name` field)",
    ),
    ("hub", "", "Hubs: search, add, test, firmware"),
    ("hub scan", "", "Search for nearby hubs that are switched on"),
    ("hub add", "", "Wizard: add one or more hubs to the creation"),
    ("hub add", "seconds", "Scan duration (seconds)"),
    ("hub list", "", "Hubs of the creation"),
    (
        "hub identify",
        "",
        "Blink a hub's LED and list what is plugged in",
    ),
    (
        "hub rename",
        "",
        "Change the name advertised by the hub (visible when scanning)",
    ),
    ("hub test", "", "Run a port (or all) to check the wiring"),
    ("hub test", "value", "Power (%), negative for the other direction"),
    ("hub test", "ms", "Duration (ms)"),
    ("hub off", "", "Switch a hub off"),
    ("hub rm", "", "Remove a hub from the creation"),
    (
        "hub servo",
        "",
        "Set up a servo (steering): travel and centre, with trials",
    ),
    ("hub types", "", "Known hub models and support level"),
    ("hub firmware", "", "LEGO hub firmware"),
    (
        "hub firmware info",
        "",
        "Firmware version of a hub (name or address; “boot”: hub in update mode)",
    ),
    (
        "hub firmware flash",
        "",
        "Write a firmware (file you provide) to a hub in update mode",
    ),
    ("controller", "", "Controllers: add (pairing), test"),
    (
        "controller list",
        "",
        "Controllers paired with the PC and connected controllers",
    ),
    (
        "controller add",
        "",
        "Wizard: add a controller to the creation (pairing if needed)",
    ),
    ("controller test", "", "Show the controls being used, live"),
    ("controller rm", "", "Remove a controller from the creation"),
    (
        "controller pair",
        "",
        "Pair a new Bluetooth controller (without adding it to a creation)",
    ),
    ("controller forget", "", "Remove a controller's Bluetooth pairing"),
    ("controller types", "", "Supported controller families"),
    ("map", "", "Button mapping wizard (learning mode)"),
    (
        "map",
        "profile",
        "Profile to fill in (created if it does not exist)",
    ),
    (
        "map",
        "template",
        "Apply a template directly (train, voiture, chenille)",
    ),
    ("binding", "", "Input → channel bindings"),
    ("binding list", "", "Bindings of a profile"),
    ("binding add", "", "Add a binding (learning mode)"),
    ("binding rm", "", "Delete binding #N (see `binding list`)"),
    ("profile", "", "Profiles"),
    ("profile use", "", "Activate a profile (active creation)"),
    ("profile new", "", "Create a profile"),
    ("profile new", "inherit", "Reuse the bindings of another profile"),
    ("profile new", "max", "Limit all outputs (%)"),
    ("profile default", "", "Profile used at startup"),
    (
        "profile switch",
        "",
        "Choose the “next / previous profile” controls on the controller",
    ),
    ("template", "", "Ready-to-use mapping templates"),
    ("sequence", "", "Sequences (series of timed steps)"),
    ("sequence new", "", "Sequence creation wizard"),
    ("sequence run", "", "Start a sequence (active creation)"),
    ("sequence stop", "", "Stop running sequences"),
    ("config", "", "Configuration files"),
    ("config check", "", "Check the settings and the creation"),
    ("config path", "", "File locations"),
    ("config reload", "", "Ask the daemon to reload the configuration"),
    (
        "config edit",
        "",
        "Open the daemon settings (brickd.toml) in $EDITOR",
    ),
    ("service", "", "systemd service"),
    (
        "service install",
        "",
        "Install the systemd service (user, D-Bus rights, unit). Run with sudo",
    ),
    (
        "service install",
        "brickd",
        "Path of the brickd binary (default: next to brickctl)",
    ),
    (
        "service uninstall",
        "",
        "Uninstall the service (keeps the configuration). Run with sudo",
    ),
    ("service logs", "", "Daemon log"),
    ("service logs", "follow", "Follow live"),
    ("doctor", "", "Installation diagnostics"),
    ("debug", "", "Low-level diagnostic tools"),
    ("debug input", "", "Raw controller events (normalised names)"),
    (
        "debug adverts",
        "",
        "Nearby Bluetooth advertisements (to identify an unknown hub)",
    ),
];

/// Remplace l'aide par sa version anglaise.
pub fn localize(cmd: Command) -> Command {
    walk(cmd, "")
}

fn walk(mut cmd: Command, path: &str) -> Command {
    for (p, arg, text) in HELP {
        if *p != path {
            continue;
        }
        if arg.is_empty() {
            cmd = cmd.about(*text).long_about(None);
        } else {
            cmd = cmd.mut_arg(*arg, |a| a.help(*text));
        }
    }
    let subs: Vec<String> = cmd.get_subcommands().map(|s| s.get_name().to_string()).collect();
    for name in subs {
        let sub_path = if path.is_empty() {
            name.clone()
        } else {
            format!("{path} {name}")
        };
        cmd = cmd.mut_subcommand(&name, |s| walk(s, &sub_path));
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    /// Chaque entrée de la table désigne une commande et un argument qui
    /// existent (sinon clap panique à l'exécution).
    #[test]
    fn table_coherente() {
        let cmd = localize(crate::Cli::command());
        cmd.clone().debug_assert();
        for (p, arg, _) in HELP {
            let mut c = &cmd;
            for part in p.split_whitespace() {
                c = c
                    .find_subcommand(part)
                    .unwrap_or_else(|| panic!("commande inconnue : {p}"));
            }
            if !arg.is_empty() {
                assert!(
                    c.get_arguments().any(|a| a.get_id() == arg),
                    "argument inconnu : {p} {arg}"
                );
            }
        }
    }
}
