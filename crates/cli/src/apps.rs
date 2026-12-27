//! `w3d app`: the switches, turned into a request of the core, and the scripts
//! of the repository of an app. What each command does lives in `w3d_core::apps`.
use clap::{Args, Subcommand};
use std::ffi::OsString;
use std::process::ExitCode;
use w3d_core::apps::Request;
use w3d_core::real::become_script;
use w3d_core::App;

/// What the exit code says after a wait.
const FOLLOWED: &str = "Code 0: live. 1: gescheitert oder vom Hub abgelehnt, der Grund steht dabei. 3: Der Hub antwortet nicht.\n4: Nach zehn Minuten noch unterwegs. Im Hub geht es weiter, w3d app status sagt, wie weit.";

#[derive(Subcommand)]
pub enum AppCmd {
    /// Eine neue App: ihr Eintrag im Hub und ihr Repository unter ~/apps/<name>.
    Create {
        /// Steht in der Adresse: kleine Buchstaben, Ziffern und Bindestriche.
        name: String,
        /// Was die Leute lesen.
        #[arg(long)]
        title: String,
        /// Die Antwort des Hubs und der Ordner als JSON, eine Zeile.
        #[arg(long)]
        json: bool,
    },
    /// Das Repository einer App, die es schon gibt, nach ~/apps/<name> holen.
    /// Liegt es schon dort, bleibt es, wie es ist: Den neusten Stand holt git pull --rebase.
    Fetch {
        /// Der Name aus app list.
        name: String,
        /// Die Antwort des Hubs und der Ordner als JSON, eine Zeile.
        #[arg(long)]
        json: bool,
    },
    /// Die Apps, an denen du arbeitest.
    List {
        /// Die Antwort des Hubs als JSON, eine Zeile.
        #[arg(long)]
        json: bool,
    },
    /// Startet die App mit erfundenen Daten und läuft, bis du den Befehl beendest.
    #[command(
        override_usage = "w3d app dev [--fresh] [--empty]",
        after_help = "  --fresh   legt die Datenbank neu an\n  --empty   auch, und ohne erfundene Daten"
    )]
    Dev {
        #[command(flatten)]
        script: ScriptArgs,
    },
    /// Legt die nächste Datei in migrations/ an, etwa für «Telefonnummer».
    #[command(override_usage = "w3d app migration <WAS SIE TUT>")]
    Migration {
        #[command(flatten)]
        script: ScriptArgs,
    },
    /// Prüft Format, Lint, Typen, Migrationen und Tests.
    #[command(override_usage = "w3d app check")]
    Check {
        #[command(flatten)]
        script: ScriptArgs,
    },
    /// Öffnet die Seiten im Browser der Sandbox und legt Bilder nach .look/.
    #[command(
        override_usage = "w3d app look [SEITE …] [--as bert|niemand] [--empty] [--fill FELD=WERT …] [--built]",
        after_help = "Ohne Seite nimmt es alle.\n  --as bert          als jemand, der die App nur benutzt\n  --as niemand       ohne Anmeldung, wie bei einer öffentlichen App\n  --empty            ohne Daten, wie am ersten Tag\n  --fill FELD=WERT   füllt das Formular einer Seite aus und schickt es ab\n  --built            die fertig gebaute App, wie sie live geht"
    )]
    Look {
        #[command(flatten)]
        script: ScriptArgs,
    },
    /// Prüft, pusht und veröffentlicht den letzten Commit und wartet, bis er live ist.
    /// Der Befehl gehört in das Repository der App. Ist die Prüfung nicht gut, geht nichts hinaus.
    /// Ist derselbe Commit schon unterwegs, wartet er auf diese Version.
    #[command(after_help = FOLLOWED)]
    Publish {
        /// Der Name der App, sonst der aus app.toml.
        name: Option<String>,
        /// Nicht warten, bis die Version live oder gescheitert ist.
        #[arg(long)]
        no_wait: bool,
        /// Die Antwort des Hubs als JSON, eine Zeile.
        #[arg(long)]
        json: bool,
    },
    /// Zustand, Adresse, Repository und Versionen einer App.
    Status {
        /// Der Name der App, sonst der aus app.toml.
        name: Option<String>,
        /// Nur diese Version, mit der Ausgabe von Build und Migrationen.
        #[arg(long, value_name = "NUMMER")]
        version: Option<u32>,
        /// Die Antwort des Hubs als JSON, eine Zeile.
        #[arg(long)]
        json: bool,
    },
    /// Startet eine frühere Version wieder. Der Code wechselt, die Daten bleiben.
    #[command(
        override_usage = "w3d app back [NAME] <VERSION> [--confirm] [--no-wait] [--json]",
        after_help = FOLLOWED
    )]
    Back {
        /// Der Name der App, sonst der aus app.toml, dann die Nummer der Version.
        #[arg(required = true, num_args = 1..=2, value_name = "VERSION")]
        target: Vec<String>,
        /// Auch wenn eine Migration dazwischen liegt. Frag zuerst die Person.
        #[arg(long)]
        confirm: bool,
        /// Nicht warten, bis die Version live oder gescheitert ist.
        #[arg(long)]
        no_wait: bool,
        /// Die Antwort des Hubs als JSON, eine Zeile.
        #[arg(long)]
        json: bool,
    },
    /// Schaltet eine App aus. Einschalten kann sie nur ein Mensch im Hub.
    Off {
        /// Der Name der App, sonst der aus app.toml.
        name: Option<String>,
        /// Die Antwort des Hubs als JSON, eine Zeile.
        #[arg(long)]
        json: bool,
    },
    /// Macht eine App öffentlich oder wieder privat. Das gilt sofort, ohne neue Version.
    /// Öffentlich heisst: Alle im Internet öffnen ohne Anmeldung die Seiten, die in src/lib/open.ts
    /// stehen. Jede andere Seite fragt weiter nach der Anmeldung. Frag zuerst die Person.
    #[command(override_usage = "w3d app access [NAME] <public|private> [--json]")]
    Access {
        /// Der Name der App, sonst der aus app.toml, dann public oder private.
        #[arg(required = true, num_args = 1..=2, value_name = "ZUGANG")]
        target: Vec<String>,
        /// Die Antwort des Hubs als JSON, eine Zeile.
        #[arg(long)]
        json: bool,
    },
    /// Was eine App schreibt, während sie läuft.
    Logs {
        /// Der Name der App, sonst der aus app.toml.
        name: Option<String>,
        /// Ab wann: 30m, 1h oder 2d zurück.
        #[arg(long, value_name = "ZEIT")]
        since: Option<String>,
        /// Nur Fehler.
        #[arg(long)]
        errors: bool,
        /// Die Antwort des Hubs als JSON, eine Zeile.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
pub struct ScriptArgs {
    /// Geht unverändert an das Skript der App.
    #[arg(
        trailing_var_arg = true,
        allow_hyphen_values = true,
        value_name = "SCHALTER"
    )]
    args: Vec<OsString>,
}

pub fn run(app: &App, command: AppCmd) -> ExitCode {
    let (request, json) = match command {
        AppCmd::Dev { script } => return become_app_script(app, "dev", &script.args),
        AppCmd::Migration { script } => return become_app_script(app, "migration", &script.args),
        AppCmd::Check { script } => return become_app_script(app, "check", &script.args),
        AppCmd::Look { script } => return become_app_script(app, "look", &script.args),
        AppCmd::Create { name, title, json } => (Request::Create { name, title }, json),
        AppCmd::Fetch { name, json } => (Request::Fetch { name }, json),
        AppCmd::List { json } => (Request::List, json),
        AppCmd::Publish {
            name,
            no_wait,
            json,
        } => (
            Request::Publish {
                name,
                wait: !no_wait,
            },
            json,
        ),
        AppCmd::Status {
            name,
            version,
            json,
        } => (Request::Status { name, version }, json),
        AppCmd::Back {
            mut target,
            confirm,
            no_wait,
            json,
        } => {
            let version = target.pop().and_then(|v| v.parse().ok());
            let Some(version) = version else {
                eprintln!("Nenne die Nummer der Version, etwa: w3d app back 3. Welche es gibt, zeigt: w3d app status");
                return ExitCode::from(2);
            };
            (
                Request::Back {
                    name: target.pop(),
                    version,
                    confirm,
                    wait: !no_wait,
                },
                json,
            )
        }
        AppCmd::Off { name, json } => (Request::Off { name }, json),
        AppCmd::Access { mut target, json } => {
            let access = target.pop().unwrap_or_default();
            if !["public", "private"].contains(&access.as_str()) {
                eprintln!("Sag am Schluss public oder private, etwa: w3d app access public");
                return ExitCode::from(2);
            }
            (
                Request::Access {
                    name: target.pop(),
                    access,
                },
                json,
            )
        }
        AppCmd::Logs {
            name,
            since,
            errors,
            json,
        } => (
            Request::Logs {
                name,
                since,
                errors,
            },
            json,
        ),
    };
    ExitCode::from(app.app_command(
        &request,
        json,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    ))
}

/// The script takes the place of `w3d`: Ctrl-C, a SIGTERM and the exit code are its own.
fn become_app_script(app: &App, name: &str, args: &[OsString]) -> ExitCode {
    let script = match app.app_script(name, args) {
        Ok(script) => script,
        Err(stop) => {
            eprintln!("{}", stop.sentence);
            return ExitCode::from(stop.code);
        }
    };
    match become_script(&script) {
        Ok(code) => ExitCode::from(code),
        Err(_) => {
            eprintln!("{}", w3d_core::apps::NO_BUN);
            ExitCode::from(1)
        }
    }
}
