//! brickctl : configuration de brickd (créations, hubs, manettes, mapping).

#[macro_use]
extern crate brick_core;

mod client;
mod cmd_controller;
mod cmd_creation;
mod cmd_hub;
mod cmd_map;
mod cmd_sequence;
mod cmd_status;
mod cmd_system;
mod describe;
mod doc;
mod help_en;
mod intent;
mod learn;
mod pad;
mod session;
mod templates;
mod ui;

use anyhow::Result;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "brickctl",
    version,
    about = "Configure brickd : hubs Bluetooth pilotés par des manettes",
    long_about = "Configure brickd : hubs Bluetooth (LEGO Powered Up…) pilotés par des manettes.\n\n\
                  Première installation : `brickctl setup`."
)]
struct Cli {
    /// Création concernée (par défaut : la création active).
    #[arg(short = 'c', long, global = true)]
    creation: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Assistant complet de première installation.
    Setup,
    /// État du démon, des hubs et des manettes.
    Status,
    /// Écran temps réel : entrées des manettes et sorties des canaux.
    Monitor,
    /// Arrête tous les moteurs.
    Stop,
    /// Créations (un modèle LEGO = une création).
    #[command(subcommand)]
    Creation(cmd_creation::CreationCmd),
    /// Hubs : recherche, ajout, test, firmware.
    #[command(subcommand)]
    Hub(cmd_hub::HubCmd),
    /// Manettes : ajout (appairage), test.
    #[command(subcommand)]
    Controller(cmd_controller::ControllerCmd),
    /// Assistant de mapping des touches (mode apprentissage).
    Map(cmd_map::MapArgs),
    /// Associations entrée → canal.
    #[command(subcommand)]
    Binding(cmd_map::BindingCmd),
    /// Profils.
    #[command(subcommand)]
    Profile(cmd_map::ProfileCmd),
    /// Modèles de mapping prêts à l'emploi.
    #[command(subcommand)]
    Template(cmd_map::TemplateCmd),
    /// Séquences (suites d'étapes temporisées).
    #[command(subcommand)]
    Sequence(cmd_sequence::SequenceCmd),
    /// Fichiers de configuration.
    #[command(subcommand)]
    Config(cmd_system::ConfigCmd),
    /// Service systemd.
    #[command(subcommand)]
    Service(cmd_system::ServiceCmd),
    /// Diagnostic de l'installation.
    Doctor,
    /// Outils de diagnostic bas niveau.
    #[command(subcommand)]
    Debug(cmd_system::DebugCmd),
}

fn run(cli: Cli) -> Result<()> {
    let c = cli.creation;
    match cli.cmd {
        Cmd::Setup => cmd_system::setup(),
        Cmd::Status => cmd_status::status(),
        Cmd::Monitor => cmd_status::monitor(),
        Cmd::Stop => {
            client::call::<_, serde_json::Value>(brick_core::ipc::method::STOP_ALL, ())?;
            ui::ok(tr!("moteurs arrêtés", "motors stopped"));
            Ok(())
        }
        Cmd::Creation(x) => cmd_creation::run(x),
        Cmd::Hub(x) => cmd_hub::run(c, x),
        Cmd::Controller(x) => cmd_controller::run(c, x),
        Cmd::Map(x) => cmd_map::map(c, x),
        Cmd::Binding(x) => cmd_map::binding(c, x),
        Cmd::Profile(x) => cmd_map::profile(c, x),
        Cmd::Template(x) => cmd_map::template(c, x),
        Cmd::Sequence(x) => cmd_sequence::sequence(c, x),
        Cmd::Config(x) => cmd_system::config(c, x),
        Cmd::Service(x) => cmd_system::service(x),
        Cmd::Doctor => cmd_system::doctor(),
        Cmd::Debug(x) => cmd_system::debug(x),
    }
}

fn main() {
    // Sortie redirigée (`| head`, fichier) : pas de couleurs, et un tube
    // fermé termine le programme au lieu de paniquer.
    use std::io::IsTerminal;
    if !std::io::stdout().is_terminal() || std::env::var_os("NO_COLOR").is_some() {
        ui::set_color(false);
    }
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let mut cmd = Cli::command();
    if !brick_core::i18n::is_fr() {
        cmd = help_en::localize(cmd);
    }
    let cli = Cli::from_arg_matches(&cmd.get_matches()).unwrap_or_else(|e| e.exit());
    if let Err(e) = run(cli) {
        if ui::is_cancel(&e) {
            ui::warn(tr!("annulé", "cancelled"));
            std::process::exit(130);
        }
        ui::fail(format!("{e:#}"));
        std::process::exit(1);
    }
}
