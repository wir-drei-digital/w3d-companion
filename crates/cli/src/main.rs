//! `w3d`: the CLIs of an ICM with version, update and sign-in, from the
//! command line. All rules live in `w3d_core`; this file only parses and prints.
mod apps;
mod tools;

use clap::{CommandFactory, Parser, Subcommand};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use w3d_core::auth::{clean_key, LoginNeeds};
use w3d_core::cloud::{CloudStatus, Credential, Poll};
use w3d_core::fetch::{FetchOptions, Target};
use w3d_core::hub::{self, Local};
use w3d_core::install::{report_hints, Item, ItemResult, Report};
use w3d_core::ports::printable;
use w3d_core::real::{
    ignore_interrupts, system_secrets, ProcessRunner, RealEnv, SystemBrowser, UreqHttp,
};
use w3d_core::status::{IcmInfo, Status};
use w3d_core::{App, AuthState, Error, InstallState, Secret, ToolStatus};

#[derive(Parser)]
#[command(
    name = "w3d",
    version,
    about = "Die CLIs eines Workspace: Version, Update, Anmeldung. Mail, Kontakte, Nachrichten, Auslöser und Apps über den Hub."
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Einen Workspace wählen.
    #[command(name = "workspace", alias = "icm")]
    Icm {
        #[command(subcommand)]
        command: IcmCmd,
    },
    /// Workspace, Cloud und je Werkzeug Installation, Version, Ziel und Anmeldung.
    Status {
        /// Eine Zeile JSON.
        #[arg(long)]
        json: bool,
    },
    /// Holt ein Werkzeug aus seinem Release nach ~/.icm/bin.
    Install {
        #[arg(conflicts_with = "all")]
        tool: Option<String>,
        /// Alles, was fehlt oder veraltet ist.
        #[arg(long)]
        all: bool,
        /// Genau die Version des Manifests, auch wenn sie älter ist.
        #[arg(long)]
        pinned: bool,
    },
    /// Bringt ein installiertes Werkzeug auf die Zielversion.
    Update {
        #[arg(conflicts_with = "all")]
        tool: Option<String>,
        /// Alle Werkzeuge, bei denen ein Update wartet.
        #[arg(long)]
        all: bool,
    },
    /// Meldet ein Werkzeug an. Ein Schlüssel kommt über die Standardeingabe.
    Login { tool: String },
    /// Meldet ein Werkzeug ab.
    Logout { tool: String },
    /// Die Verbindung mit der Cloud.
    Cloud {
        #[command(subcommand)]
        command: CloudCmd,
    },
    /// Das Postfach dieser Sandbox.
    Mail {
        #[command(subcommand)]
        command: tools::MailCmd,
    },
    /// Wen du erreichst, mit ID, und auf welchem Weg.
    Contacts {
        /// Die Antwort des Hubs als JSON, eine Zeile.
        #[arg(long)]
        json: bool,
    },
    /// Nachrichten an Personen und Agenten, der Eingang dieser Sandbox.
    Message {
        #[command(subcommand)]
        command: tools::MessageCmd,
    },
    /// Auslöser: Sie starten den Agenten zu festen Zeiten, bei einer Mail oder Nachricht.
    Trigger {
        #[command(subcommand)]
        command: tools::TriggerCmd,
    },
    /// Apps bauen, prüfen und für die Firma veröffentlichen.
    App {
        #[command(subcommand)]
        command: apps::AppCmd,
    },
    /// Wo w3d läuft, für wen, mit welcher Cloud und welchem Workspace.
    Whoami {
        /// Eine Zeile JSON.
        #[arg(long)]
        json: bool,
        /// Nur der lokale Teil: kein Aufruf über das Netz.
        #[arg(long)]
        offline: bool,
    },
    /// Die Version von w3d, wie `w3d --version`.
    Version,
}

#[derive(Subcommand)]
enum CloudCmd {
    /// Verbindet diesen Rechner mit der Cloud: Du bestätigst im Browser.
    Connect {
        address: String,
        /// Mit einem Code statt im Browser, für einen Rechner ohne Browser.
        /// So zeigt die Cloud dem Rechner die Liste der Workspaces nicht.
        #[arg(long)]
        code: bool,
    },
    /// Verbunden, mit welcher Cloud, als wer.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Die Workspaces der Cloud, mit der Adresse ihres git.
    #[command(name = "workspaces", alias = "icms")]
    Icms {
        #[arg(long)]
        json: bool,
    },
    /// Holt einen Workspace der Cloud mit git in einen leeren oder neuen Ordner und wählt ihn.
    /// Liegt er in deiner Cloud, genügt die Verbindung dieses Rechners. Bei einem anderen
    /// git-Server zählt deine eigene Anmeldung dort (Schlüsselbund, SSH, Browser).
    Fetch {
        /// Name oder ID des Workspace, wie `w3d cloud workspaces` ihn nennt.
        #[arg(value_name = "WORKSPACE")]
        icm: String,
        /// Der Ordner für den Workspace. Er darf nicht bestehen oder muss leer sein.
        folder: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Vergisst die Verbindung.
    Disconnect,
    /// Der Credential Helper, den git in einem geholten Workspace selbst aufruft.
    #[command(hide = true)]
    GitCredential {
        /// Die Cloud, für die diese Zeile im Klon steht.
        #[arg(long)]
        cloud: Option<String>,
        action: Option<String>,
    },
}

#[derive(Subcommand)]
enum IcmCmd {
    /// Merkt sich den Workspace in diesem Ordner.
    Use { folder: PathBuf },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    // The same line as `--version`: no file, no network, no sign-in.
    if let Cmd::Version = cli.command {
        print!("{}", Cli::command().render_version());
        return ExitCode::SUCCESS;
    }
    // In a sandbox the pod names itself and the tools come with the image:
    // nothing is written and the store of the sign-in is never asked.
    let local = match &cli.command {
        Cmd::Cloud { .. } => Some(Local::Cloud),
        Cmd::Install { .. } | Cmd::Update { .. } | Cmd::Login { .. } | Cmd::Logout { .. } => {
            Some(Local::Tools)
        }
        _ => None,
    };
    if let Some(sentence) = local.and_then(|local| hub::refuse_local(&RealEnv, local)) {
        eprintln!("{sentence}");
        return ExitCode::from(1);
    }
    let mut app = App::new(
        Box::new(RealEnv),
        Box::new(UreqHttp::from_env()),
        Box::new(ProcessRunner),
        system_secrets(),
    )
    .with_browser(Box::new(SystemBrowser));
    // A clone from the cloud asks this very program for its token.
    if let Ok(program) = std::env::current_exe().and_then(std::path::absolute) {
        app = app.with_git_helper(program);
    }
    match run(&app, cli.command) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}

fn run(app: &App, command: Cmd) -> Result<ExitCode, Error> {
    match command {
        Cmd::Version => unreachable!("answered in main"),
        Cmd::Mail { command } => return Ok(hub_command(app, tools::mail(command))),
        Cmd::Message { command } => return Ok(hub_command(app, tools::message(command))),
        Cmd::Trigger { command } => return Ok(hub_command(app, tools::trigger(command))),
        Cmd::App { command } => return Ok(apps::run(app, command)),
        Cmd::Contacts { json } => {
            return Ok(hub_command(app, (w3d_core::tools::Request::Contacts, json)))
        }
        Cmd::Whoami { json, offline } => {
            let who = app.whoami(offline);
            if json {
                println!(
                    "{}",
                    serde_json::to_string(&who).expect("whoami serializes")
                );
            } else {
                print!("{}", w3d_core::whoami::text(&who));
            }
        }
        Cmd::Icm {
            command: IcmCmd::Use { folder },
        } => {
            let icm = app.use_icm(&folder)?;
            println!(
                "Workspace gewählt: {} ({})",
                printable(&icm.name),
                shown(&icm.path)
            );
            if let Some(sentence) = icm.without_manifest() {
                println!("{sentence}");
            }
        }
        Cmd::Status { json } => {
            let status = app.status()?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string(&status).expect("status serializes")
                );
            } else {
                print_status(&status);
            }
        }
        Cmd::Install { tool, all, pinned } => {
            return Ok(match tool {
                Some(id) => print_report(&app.install(&id, pinned)?),
                None if all => print_items(app, &app.install_all(pinned)?)?,
                None => no_tool_named(app, "install")?,
            })
        }
        Cmd::Update { tool, all } => {
            return Ok(match tool {
                Some(id) => print_report(&app.update(&id)?),
                None if all => print_items(app, &app.update_all()?)?,
                None => no_tool_named(app, "update")?,
            })
        }
        Cmd::Login { tool } => return login(app, &tool),
        Cmd::Logout { tool } => {
            let report = app.logout(&tool)?;
            print!("{}", report.output);
            println!("{}", auth_line(&report.status));
        }
        Cmd::Cloud { command } => cloud(app, command)?,
    }
    Ok(ExitCode::SUCCESS)
}

/// A command of the Hub: its own exit codes (1 refused, 2 wrong call, 3 the
/// Hub not reachable or the access broken).
fn hub_command(app: &App, (request, json): (w3d_core::tools::Request, bool)) -> ExitCode {
    let done = app.hub_command(&request, json, &mut std::io::stdin().lock());
    print!("{}", done.stdout);
    eprint!("{}", done.stderr);
    ExitCode::from(done.code)
}

const KEY_HOW: &str = "Gib den Schlüssel über die Standardeingabe, etwa: pbpaste | w3d login <werkzeug> oder w3d login <werkzeug> < schluessel.txt";

fn login(app: &App, id: &str) -> Result<ExitCode, Error> {
    let key = match app.login_needs(id)? {
        LoginNeeds::Key { field } => {
            let stdin = std::io::stdin();
            if stdin.is_terminal() {
                eprintln!("«{id}» braucht den {field}. {KEY_HOW}");
                return Ok(ExitCode::from(2));
            }
            let mut text = String::new();
            if std::io::Read::read_to_string(&mut stdin.lock(), &mut text).is_err() {
                eprintln!("Die Standardeingabe ist nicht lesbar. {KEY_HOW}");
                return Ok(ExitCode::from(2));
            }
            let key = match clean_key(&Secret::new(text)) {
                Ok(key) => key,
                Err(error) => {
                    eprintln!("{error}");
                    return Ok(ExitCode::from(2));
                }
            };
            if key.is_empty() {
                eprintln!("Auf der Standardeingabe kam kein {field}. {KEY_HOW}");
                return Ok(ExitCode::from(2));
            }
            Some(key)
        }
        LoginNeeds::Browser | LoginNeeds::Nothing => None,
    };
    let browser = key.is_none();
    let report = app.login(id, key)?;
    if !browser {
        // The browser sign-in showed its output while it ran.
        print!("{}", report.output);
    }
    println!("{}", auth_line(&report.status));
    Ok(ExitCode::SUCCESS)
}

fn auth_line(status: &ToolStatus) -> String {
    format!("{}: {}", status.title, auth_text(&status.auth))
}

fn cloud(app: &App, command: CloudCmd) -> Result<(), Error> {
    match command {
        CloudCmd::Connect {
            address,
            code: false,
        } => {
            let started = app.cloud_browser_start(&address)?;
            match &started.manual_url {
                None => println!(
                    "Im Browser öffnet sich {}. Melde dich dort an und bestätige «Diesen Laptop verbinden?».",
                    started.origin
                ),
                Some(url) => println!(
                    "Der Browser liess sich nicht öffnen. Öffne diese Adresse in deinem Browser:\n{url}"
                ),
            }
            println!(
                "w3d wartet auf die Bestätigung, höchstens {} Minuten. Abbrechen mit Ctrl-C.",
                w3d_core::loopback::CALLBACK_TIMEOUT.as_secs() / 60
            );
            let status = app.cloud_browser_wait()?;
            println!("{}", cloud_text(&status));
            print_place(app);
        }
        CloudCmd::Connect {
            address,
            code: true,
        } => {
            let started = app.cloud_connect(&address)?;
            println!(
                "Bestätige den Code {} in deiner Cloud unter {}",
                started.user_code, started.verify_url
            );
            let mut wait = started.interval;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(wait));
                match app.cloud_poll()? {
                    Poll::Waiting { interval } => wait = interval,
                    Poll::Connected { origin, .. } => {
                        println!("Verbunden mit {origin}.");
                        println!("{CODE_LIMIT}");
                        print_place(app);
                        return Ok(());
                    }
                    Poll::Expired => {
                        return Err(Error::failed(
                            "Der Code ist abgelaufen. Starte neu mit: w3d cloud connect --code <adresse>",
                        ))
                    }
                }
            }
        }
        CloudCmd::Status { json } => {
            let status = app.cloud_status()?;
            if json {
                println!("{}", serde_json::to_string(&status).expect("serializes"));
            } else {
                println!("{}", cloud_text(&status));
            }
        }
        CloudCmd::Icms { json } => {
            let list = app.cloud_icms()?;
            if json {
                println!("{}", serde_json::to_string(&list).expect("serializes"));
            } else {
                for icm in &list.icms {
                    match &icm.remote_url {
                        Some(remote) => {
                            println!("{}  {}", printable(&icm.name), printable(remote))
                        }
                        None => println!("{}", printable(&icm.name)),
                    }
                }
                for hint in &list.hints {
                    println!("Hinweis: {}", hint.message);
                }
            }
        }
        CloudCmd::Fetch { icm, folder, json } => {
            // At a terminal git may ask there for the sign-in at its host;
            // its lines go to standard error.
            let options = FetchOptions {
                interactive: std::io::stderr().is_terminal(),
                on_line: None,
            };
            let fetched = app.cloud_fetch(&icm, Target::Folder(folder), options);
            for note in app.take_notes() {
                eprintln!("Hinweis: {}", note.message);
            }
            let info = fetched?;
            let (stdout, stderr) = fetched_text(&info, json);
            print!("{stdout}");
            eprint!("{stderr}");
        }
        CloudCmd::Disconnect => {
            let done = app.cloud_disconnect()?;
            if done.signed_out {
                println!("Die Cloud hat diesen Rechner abgemeldet.");
            }
            if let Some(note) = &done.note {
                println!("{note}");
            }
            println!("Die Verbindung mit der Cloud ist vergessen.");
        }
        CloudCmd::GitCredential { cloud, action } => {
            // The Hub replaces the sign-in on each renewal: once it answered,
            // the answer has to reach the store. So Ctrl-C, a closed
            // terminal and a SIGTERM do not end it; SIGQUIT and SIGKILL do.
            ignore_interrupts();
            let answer = app.git_credential(
                action.as_deref().unwrap_or_default(),
                cloud.as_deref(),
                &mut std::io::stdin().lock(),
            );
            // A git that is gone meanwhile is no reason to fail.
            let _ = std::io::stderr().write_all(answer.stderr.as_bytes());
            let mut stdout = std::io::stdout().lock();
            let _ = stdout.write_all(answer.stdout.expose().as_bytes());
            let _ = stdout.flush();
        }
    }
    Ok(())
}

/// What `cloud fetch` prints for a fetched ICM, on standard output and on
/// standard error. With `json` standard output stays one JSON value.
fn fetched_text(info: &IcmInfo, json: bool) -> (String, String) {
    let sentence = info
        .without_manifest()
        .map(|sentence| format!("{sentence}\n"))
        .unwrap_or_default();
    if json {
        let line = serde_json::to_string(info).expect("serializes");
        return (format!("{line}\n"), sentence);
    }
    let line = format!(
        "Geholt und gewählt: {} ({})\n",
        printable(&info.name),
        shown(&info.path)
    );
    (line + &sentence, String::new())
}

/// After connecting: where the sign-in lies, on a system without a keychain.
fn print_place(app: &App) {
    if let Some(place) = app.sign_in_place() {
        println!("{}", printable(&place));
    }
}

const CODE_LIMIT: &str = "Mit Code verbunden: So nennt die Cloud diesem Rechner weder dich noch die Workspaces. Für die Liste der Workspaces verbinde im Browser: w3d cloud connect <adresse>";

/// The cloud as lines for a person: address, who, this machine, the kind.
fn cloud_text(status: &CloudStatus) -> String {
    match status {
        CloudStatus::NotConnected => "Cloud: nicht verbunden".to_string(),
        CloudStatus::Connected {
            origin,
            credential,
            person,
            device,
        } => {
            let mut lines = vec![format!("Cloud: verbunden mit {origin}")];
            if let Some(person) = person {
                lines.push(format!(
                    "  Als: {} ({})",
                    printable(&person.name),
                    printable(&person.email)
                ));
            }
            if let Some(device) = device {
                lines.push(format!("  Dieser Rechner: {}", printable(&device.name)));
            }
            lines.push(match credential {
                Some(Credential::App) => "  Verbunden im Browser".to_string(),
                Some(Credential::Runner) => format!("  {CODE_LIMIT}"),
                None => "  Art der Verbindung unbekannt".to_string(),
            });
            lines.join("\n")
        }
        CloudStatus::Revoked { origin, reason } | CloudStatus::Expired { origin, reason } => {
            format!("Cloud {origin}: {reason}")
        }
        CloudStatus::Unreachable { origin, reason } => {
            format!("Cloud: verbunden mit {origin}, gerade nicht erreichbar ({reason})")
        }
    }
}

fn print_report(report: &Report) -> ExitCode {
    println!("{}", report.message);
    for hint in report_hints(report) {
        println!("  Hinweis: {}", hint.message);
    }
    ExitCode::SUCCESS
}

/// The path of an ICM without anything that steers the terminal.
fn shown(path: &Path) -> String {
    printable(&path.display().to_string())
}

/// The sentence that the current ICM has no manifest, so there is nothing to
/// install or update. An ICM that cannot be read is its error, not a silence.
fn without_manifest(app: &App) -> Result<Option<&'static str>, Error> {
    Ok(app.current()?.0.without_manifest())
}

/// `w3d install` or `update` without a tool and without `--all`: a wrong call,
/// unless the ICM names no tools at all.
fn no_tool_named(app: &App, command: &str) -> Result<ExitCode, Error> {
    if let Some(sentence) = without_manifest(app)? {
        println!("{sentence}");
        return Ok(ExitCode::SUCCESS);
    }
    eprintln!("Nenne ein Werkzeug mit «w3d {command} <werkzeug>» oder nimm alle mit «w3d {command} --all».");
    Ok(ExitCode::from(2))
}

/// One line per tool; exit 1 when one failed.
fn print_items(app: &App, items: &[Item]) -> Result<ExitCode, Error> {
    if items.is_empty() {
        println!("{}", without_manifest(app)?.unwrap_or("Nichts zu tun."));
    }
    let mut failed = false;
    for item in items {
        match &item.result {
            ItemResult::Done { report } => {
                print_report(report);
            }
            ItemResult::Failed { error } => {
                failed = true;
                eprintln!("{}: {error}", item.id);
            }
        }
    }
    Ok(if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn print_status(status: &Status) {
    let version = status
        .icm
        .version
        .as_deref()
        .map(|v| format!(" {v}"))
        .unwrap_or_default();
    println!(
        "{}{}  {}",
        printable(&status.icm.name),
        printable(&version),
        shown(&status.icm.path)
    );
    match &status.cloud {
        Some(origin) => println!("Cloud: verbunden mit {origin}"),
        None => println!("Cloud: nicht verbunden"),
    }
    for hint in &status.hints {
        println!("  Hinweis: {}", printable(&hint.message));
    }
    for tool in &status.tools {
        println!();
        print_tool(tool);
    }
}

fn print_tool(tool: &ToolStatus) {
    println!(
        "{:<20} {:<36} {}",
        printable(&tool.title),
        printable(&install_text(tool)),
        if tool.install == InstallState::Missing {
            String::new()
        } else {
            printable(&auth_text(&tool.auth))
        }
    );
    if !tool.description.is_empty() {
        println!("  {}", printable(&tool.description));
    }
    for hint in &tool.hints {
        println!("  Hinweis: {}", printable(&hint.message));
    }
}

fn install_text(tool: &ToolStatus) -> String {
    match &tool.install {
        InstallState::Missing => match &tool.target {
            Some(t) => format!("nicht installiert (Ziel {t})"),
            None => "nicht installiert".into(),
        },
        InstallState::Installed { version, .. } => format!("{version} aktuell"),
        InstallState::Elsewhere { version, path } => {
            format!(
                "{version} im alten Ordner der Workspaces {}",
                path.display()
            )
        }
        InstallState::UpdateAvailable { version, .. } => match &tool.target {
            Some(t) => format!("{version} Update auf {t}"),
            None => format!("{version} Update wartet"),
        },
        InstallState::NewerThanPinned { version, .. } => match &tool.target {
            Some(t) => format!("{version} neuer als die geprüfte Version {t}"),
            None => format!("{version} neuer als die geprüfte Version"),
        },
        InstallState::ManagedByIcm => "vom Workspace mitgebracht".into(),
        InstallState::Unreadable { reason } => format!("nicht lesbar: {reason}"),
    }
}

fn auth_text(auth: &AuthState) -> String {
    match auth {
        AuthState::SignedIn => "angemeldet".into(),
        AuthState::SignedOut => "nicht angemeldet".into(),
        AuthState::NotNeeded => String::new(),
        AuthState::Unknown { reason } => format!("Anmeldung unbekannt: {reason}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The help of a command and of everything below it, hidden ones too.
    fn helps(command: &mut clap::Command, out: &mut Vec<String>) {
        out.push(command.render_long_help().to_string());
        for below in command.get_subcommands_mut() {
            helps(below, out);
        }
    }

    #[test]
    fn no_help_says_icm_to_a_person() {
        let mut all = Vec::new();
        helps(&mut Cli::command(), &mut all);
        assert!(all.iter().any(|help| help.contains("Workspace")));
        for help in all {
            assert!(!help.contains("ICM"), "{help}");
        }
    }

    #[test]
    fn cloud_icms_is_a_hidden_second_name_of_cloud_workspaces() {
        for name in ["workspaces", "icms"] {
            let cli = Cli::try_parse_from(["w3d", "cloud", name, "--json"]);
            assert!(
                matches!(
                    cli.map(|cli| cli.command),
                    Ok(Cmd::Cloud {
                        command: CloudCmd::Icms { json: true }
                    })
                ),
                "{name}"
            );
        }
        let mut all = Vec::new();
        helps(&mut Cli::command(), &mut all);
        assert!(all.iter().any(|help| help.contains("workspaces")));
        assert!(all.iter().all(|help| !help.contains("icms")));
    }

    #[test]
    fn workspace_use_chooses_the_folder() {
        let cli = Cli::try_parse_from(["w3d", "workspace", "use", "/x/muster-bau"]);
        let Ok(Cmd::Icm {
            command: IcmCmd::Use { folder },
        }) = cli.map(|cli| cli.command)
        else {
            panic!("w3d workspace use is no command");
        };
        assert_eq!(folder, PathBuf::from("/x/muster-bau"));
    }

    #[test]
    fn icm_is_a_hidden_second_name_of_workspace() {
        let cli = Cli::try_parse_from(["w3d", "icm", "use", "/x/muster-bau"]);
        assert!(matches!(
            cli.map(|cli| cli.command),
            Ok(Cmd::Icm {
                command: IcmCmd::Use { folder }
            }) if folder == Path::new("/x/muster-bau")
        ));
        let command = Cli::command();
        let workspace = command.find_subcommand("workspace").unwrap();
        assert_eq!(workspace.get_visible_aliases().count(), 0);
        let mut all = Vec::new();
        helps(&mut Cli::command(), &mut all);
        let listed = |name: &str| {
            all.iter()
                .flat_map(|help| help.lines())
                .any(|line| line.split_whitespace().next() == Some(name))
        };
        assert!(listed("workspace"));
        assert!(!listed("icm"));
        assert!(all.iter().all(|help| !help.contains("w3d icm")));
    }

    #[test]
    fn a_fetch_without_a_manifest_says_so_beside_the_json() {
        let mut info = IcmInfo {
            name: "muster-bau".into(),
            version: None,
            path: PathBuf::from("/x/muster-bau"),
            manifest: None,
        };
        let sentence = "Dieser Workspace nennt keine Werkzeuge: Im Ordner liegt keine icm.toml.\n";
        assert_eq!(
            fetched_text(&info, false),
            (
                format!("Geholt und gewählt: muster-bau (/x/muster-bau)\n{sentence}"),
                String::new()
            )
        );
        let json = r#"{"name":"muster-bau","version":null,"path":"/x/muster-bau","manifest":null}"#;
        assert_eq!(
            fetched_text(&info, true),
            (format!("{json}\n"), sentence.to_string())
        );

        info.path = PathBuf::from("/x/\u{1b}[2Jmuster-bau\r");
        let (stdout, _) = fetched_text(&info, false);
        assert!(stdout.starts_with("Geholt und gewählt: muster-bau (/x/muster-bau)\n"));

        info.manifest = Some(PathBuf::from("/x/muster-bau/icm.toml"));
        assert_eq!(
            fetched_text(&info, false).0,
            "Geholt und gewählt: muster-bau (/x/muster-bau)\n"
        );
        assert_eq!(fetched_text(&info, true).1, "");
    }
}
