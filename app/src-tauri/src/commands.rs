//! The commands of the window. Each one calls exactly one method of
//! `w3d_core::App` and shapes its answer for the page; no rule lives here.
//! `main.rs` wraps each in a Tauri command of the same name.
use serde::Serialize;
use std::path::Path;
use w3d_core::auth::AuthReport;
use w3d_core::cloud::{BrowserStart, CloudIcms, CloudStatus, DeviceStart, Disconnected, Poll};
use w3d_core::fetch::{FetchOptions, Target};
use w3d_core::install::{report_hints, Item, ItemResult, Report};
use w3d_core::ports::{Browser, LineSink};
use w3d_core::real::SystemBrowser;
use w3d_core::status::{IcmInfo, Status};
use w3d_core::{App, Error, Hint, Secret, ToolStatus};

/// Every command the page may call, by the name it calls it. A test checks
/// this list against `main.rs` and the page (`src/lib/backend.ts`).
pub const COMMANDS: &[&str] = &[
    "status",
    "choose_folder",
    "install",
    "update",
    "update_all",
    "login",
    "cancel_login",
    "logout",
    "cloud_browser_start",
    "cloud_browser_wait",
    "cancel_cloud_browser",
    "cloud_connect",
    "cloud_poll",
    "cloud_status",
    "cloud_disconnect",
    "cloud_icms",
    "cloud_fetch",
    "cancel_fetch",
    "open_verify_url",
    "setup_note",
];

/// An error as the page gets it: a code to tell the kinds apart and the
/// sentence for the person.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CommandError {
    pub code: &'static str,
    pub message: String,
}

impl From<Error> for CommandError {
    fn from(error: Error) -> Self {
        let code = match &error {
            Error::NoIcm => "no_icm",
            Error::FolderGone(_) => "folder_gone",
            Error::NoManifest => "no_manifest",
            Error::BadManifest(_) => "bad_manifest",
            Error::SchemaTooNew { .. } => "schema_too_new",
            Error::UnknownTool(_) => "unknown_tool",
            Error::Failed(_) => "failed",
        };
        CommandError {
            code,
            message: error.to_string(),
        }
    }
}

pub type Answer<T> = Result<T, CommandError>;

/// What an install or update did, for one row.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Done {
    pub message: String,
    pub hints: Vec<Hint>,
    pub status: ToolStatus,
}

impl From<Report> for Done {
    fn from(report: Report) -> Self {
        Done {
            hints: report_hints(&report),
            message: report.message,
            status: report.status,
        }
    }
}

/// One tool of «Alle aktualisieren».
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ItemView {
    pub id: String,
    pub done: Option<Done>,
    pub error: Option<String>,
}

impl From<Item> for ItemView {
    fn from(item: Item) -> Self {
        match item.result {
            ItemResult::Done { report } => ItemView {
                id: item.id,
                done: Some(Done::from(*report)),
                error: None,
            },
            ItemResult::Failed { error } => ItemView {
                id: item.id,
                done: None,
                error: Some(error),
            },
        }
    }
}

/// What a sign-in or sign-out did. The output of the CLI has any key blacked
/// out by the core.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AuthDone {
    pub output: String,
    pub status: ToolStatus,
}

impl From<AuthReport> for AuthDone {
    fn from(report: AuthReport) -> Self {
        AuthDone {
            output: report.output,
            status: report.status,
        }
    }
}

pub fn status(app: &App) -> Answer<Status> {
    Ok(app.status()?)
}

/// The folder comes from the dialog in `main.rs`.
pub fn use_icm(app: &App, folder: &Path) -> Answer<IcmInfo> {
    Ok(app.use_icm(folder)?)
}

/// The window never installs with `pinned`: going back to the tested version
/// stays an explicit `w3d install <werkzeug> --pinned`.
pub fn install(app: &App, id: &str) -> Answer<Done> {
    Ok(app.install(id, false)?.into())
}

pub fn update(app: &App, id: &str) -> Answer<Done> {
    Ok(app.update(id)?.into())
}

pub fn update_all(app: &App) -> Answer<Vec<ItemView>> {
    Ok(app.update_all()?.into_iter().map(ItemView::from).collect())
}

/// `key` is the value of the password field, straight into a `Secret`. The
/// lines a sign-in in the browser prints go to `on_line` while it runs.
pub fn login(
    app: &App,
    id: &str,
    key: Option<String>,
    on_line: Option<LineSink>,
) -> Answer<AuthDone> {
    Ok(app.login_with(id, key.map(Secret::new), on_line)?.into())
}

/// One line of a running sign-in in the browser, as the event `login_line`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LoginLine {
    pub id: String,
    pub line: String,
}

/// The address where the person confirms the code of the cloud; `main.rs`
/// opens it in the browser.
pub fn verify_url(app: &App) -> Answer<String> {
    Ok(app.cloud_verify_url()?)
}

/// Opens an address in the browser of the system. Only an address from
/// `verify_url` comes here.
pub fn open_in_browser(url: &str) -> Answer<()> {
    SystemBrowser.open(url).map_err(|e| CommandError {
        code: "failed",
        message: format!("Der Browser liess sich nicht öffnen: {e}"),
    })
}

pub fn cancel_login(app: &App) -> Answer<()> {
    app.cancel_login();
    Ok(())
}

pub fn logout(app: &App, id: &str) -> Answer<AuthDone> {
    Ok(app.logout(id)?.into())
}

/// Starts the sign-in at the cloud in the browser. `manual_url` is set when
/// the browser did not open: the page shows it to copy.
pub fn cloud_browser_start(app: &App, address: &str) -> Answer<BrowserStart> {
    Ok(app.cloud_browser_start(address)?)
}

/// Waits for the confirmation in the browser; then the cloud names the person.
pub fn cloud_browser_wait(app: &App) -> Answer<CloudStatus> {
    Ok(app.cloud_browser_wait()?)
}

pub fn cancel_cloud_browser(app: &App) -> Answer<()> {
    app.cancel_cloud_browser();
    Ok(())
}

pub fn cloud_connect(app: &App, address: &str) -> Answer<DeviceStart> {
    Ok(app.cloud_connect(address)?)
}

pub fn cloud_poll(app: &App) -> Answer<Poll> {
    Ok(app.cloud_poll()?)
}

/// Renews the token on each call: the window asks only when it opens and on
/// «Neu prüfen».
pub fn cloud_status(app: &App) -> Answer<CloudStatus> {
    Ok(app.cloud_status()?)
}

pub fn cloud_disconnect(app: &App) -> Answer<Disconnected> {
    Ok(app.cloud_disconnect()?)
}

pub fn cloud_icms(app: &App) -> Answer<CloudIcms> {
    Ok(app.cloud_icms()?)
}

/// One line git prints while it fetches an ICM, as the event `fetch_line`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FetchLine {
    pub id: String,
    pub line: String,
}

/// Fetches the ICM `id` of the cloud into a new folder named after it inside
/// `place` (the folder the person picked in the dialog of `main.rs`) and makes
/// it the ICM of the app. git never asks on a terminal from here.
pub fn cloud_fetch(
    app: &App,
    id: &str,
    place: &Path,
    on_line: Option<LineSink>,
) -> Answer<IcmInfo> {
    let options = FetchOptions {
        interactive: false,
        on_line,
    };
    Ok(app.cloud_fetch(id, Target::Inside(place.to_path_buf()), options)?)
}

pub fn cancel_fetch(app: &App) -> Answer<()> {
    app.cancel_fetch();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::World;
    use w3d_core::{AuthState, InstallState};

    const MANIFEST: &str = r#"
schema = 1
[icm]
name = "Muster"
version = "1.0.0"
[tool.twentycrm]
title = "Twenty CRM"
bin = "twentycrm"
version = "0.1.0"
source = { type = "github-release", repo = "wir-drei-digital/twenty-crm-cli" }
auth = { type = "key", field = "API-Schlüssel", key = "api-key" }
[tool.pim]
title = "Mail und Kalender"
bin = "icm-pim"
source = { type = "icm" }
auth = { type = "none" }
"#;

    #[test]
    fn without_an_icm_status_says_so_with_its_code() {
        let world = World::new();
        let error = status(&world.app()).unwrap_err();
        assert_eq!(error.code, "no_icm");
        assert!(error.message.contains("w3d workspace use"));
    }

    #[test]
    fn a_folder_without_manifest_is_an_icm_with_a_hint() {
        let world = World::new();
        let folder = world.dir("muster-bau");
        let app = world.app();
        let icm = use_icm(&app, &folder).unwrap();
        assert_eq!((icm.name.as_str(), &icm.manifest), ("muster-bau", &None));
        let status = status(&app).unwrap();
        assert!(status.tools.is_empty());
        assert_eq!(status.hints.len(), 1);
        assert_eq!(status.hints[0].code, "no_manifest");
        // The page is tested with the sentence of the core.
        let fake = include_str!("../../src/lib/fake.ts");
        assert!(fake.contains(&format!("'{}'", status.hints[0].message)));

        assert_eq!(update_all(&app).unwrap(), Vec::new());
        assert_eq!(install(&app, "bexio").unwrap_err().code, "no_manifest");
        let error = login(&app, "bexio", None, None).unwrap_err();
        assert_eq!(error.code, "no_manifest");
        assert!(world.fakes.runs().is_empty());
        assert_eq!(world.fakes.http_calls(), 0);
    }

    #[test]
    fn a_file_and_a_folder_that_is_gone_are_errors_and_no_icm_without_tools() {
        let world = World::new();
        let folder = world.dir("muster-bau");
        let app = world.app();
        let file = world.dir.path().join("brief.md");
        std::fs::write(&file, "x").unwrap();
        let error = use_icm(&app, &file).unwrap_err();
        assert!(error.message.contains("kein Ordner"), "{}", error.message);

        use_icm(&app, &folder).unwrap();
        std::fs::remove_dir(&folder).unwrap();
        let error = status(&app).unwrap_err();
        assert_eq!(error.code, "folder_gone");
        assert!(error.message.contains("muster-bau"), "{}", error.message);
    }

    #[test]
    fn a_broken_manifest_stays_an_error() {
        let world = World::new();
        let folder = world.icm("schema = ");
        let error = use_icm(&world.app(), &folder).unwrap_err();
        assert_eq!(error.code, "bad_manifest");
        let folder = world.icm("schema = 99\n");
        let error = use_icm(&world.app(), &folder).unwrap_err();
        assert_eq!(error.code, "schema_too_new");
    }

    #[test]
    fn use_icm_then_status_reads_the_tools() {
        let world = World::new();
        let folder = world.icm(MANIFEST);
        let app = world.app();
        assert_eq!(use_icm(&app, &folder).unwrap().name, "Muster");
        let status = status(&app).unwrap();
        let ids: Vec<_> = status.tools.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["twentycrm", "pim"]);
        assert_eq!(status.tools[0].install, InstallState::Missing);
        assert_eq!(status.tools[1].install, InstallState::ManagedByIcm);
    }

    #[test]
    fn install_goes_to_the_core_which_refuses_a_tool_of_the_icm() {
        let world = World::new();
        let folder = world.icm(MANIFEST);
        let app = world.app();
        use_icm(&app, &folder).unwrap();
        let error = install(&app, "pim").unwrap_err();
        assert_eq!(error.code, "failed");
        assert!(error.message.contains("Workspace"), "{}", error.message);
        assert_eq!(update(&app, "nope").unwrap_err().code, "unknown_tool");
    }

    #[test]
    fn install_without_network_fails_with_a_sentence() {
        let world = World::new();
        let folder = world.icm(MANIFEST);
        let app = world.app();
        use_icm(&app, &folder).unwrap();
        let error = install(&app, "twentycrm").unwrap_err();
        assert_eq!(error.code, "failed");
        assert!(world.fakes.http_calls() > 0, "the core asked the network");
    }

    #[test]
    fn update_all_with_nothing_waiting_is_an_empty_list() {
        let world = World::new();
        let folder = world.icm(MANIFEST);
        let app = world.app();
        use_icm(&app, &folder).unwrap();
        assert_eq!(update_all(&app).unwrap(), Vec::new());
    }

    #[test]
    fn login_hands_the_key_on_standard_input_and_never_in_an_argument() {
        let world = World::new();
        let folder = world.icm(MANIFEST);
        world.installed("twentycrm");
        let app = world.app();
        use_icm(&app, &folder).unwrap();
        let done = login(&app, "twentycrm", Some("geheim-1234".into()), None).unwrap();
        assert_eq!(done.status.auth, AuthState::SignedIn);
        assert!(!done.output.contains("geheim-1234"), "{}", done.output);
        let runs = world.fakes.runs();
        let set = runs
            .iter()
            .find(|r| r.args == ["config", "set", "api-key"])
            .expect("the set command ran");
        assert_eq!(set.stdin.as_deref(), Some("geheim-1234"));
        assert_eq!(set.program, world.installed("twentycrm"));
        assert!(runs
            .iter()
            .all(|r| r.args.iter().all(|a| !a.contains("geheim"))));
    }

    #[test]
    fn login_without_key_for_a_key_tool_is_refused_by_the_core() {
        let world = World::new();
        let folder = world.icm(MANIFEST);
        world.installed("twentycrm");
        let app = world.app();
        use_icm(&app, &folder).unwrap();
        let error = login(&app, "twentycrm", None, None).unwrap_err();
        assert!(error.message.contains("API-Schlüssel"), "{}", error.message);
    }

    #[test]
    fn logout_runs_the_sign_out_of_the_cli() {
        let world = World::new();
        let folder = world.icm(MANIFEST);
        world.installed("twentycrm");
        let app = world.app();
        use_icm(&app, &folder).unwrap();
        logout(&app, "twentycrm").unwrap();
        assert!(world
            .fakes
            .runs()
            .iter()
            .any(|r| r.args == ["auth", "logout"]));
        cancel_login(&app).unwrap();
    }

    #[test]
    fn fetch_goes_to_the_core_which_needs_the_list_of_the_cloud() {
        let world = World::new();
        let app = world.app();
        let place = world.dir("Dokumente");
        let error = cloud_fetch(&app, "Muster Bau", &place, None).unwrap_err();
        assert_eq!(error.code, "failed");
        assert!(error.message.contains("Cloud"), "{}", error.message);
        assert!(world.fakes.runs().is_empty(), "git never started");
        assert_eq!(std::fs::read_dir(&place).unwrap().count(), 0);
        cancel_fetch(&app).unwrap();
    }

    #[test]
    fn cloud_commands_go_to_the_core() {
        let world = World::new();
        let app = world.app();
        let error = cloud_connect(&app, "http://x.wirdrei.cloud").unwrap_err();
        assert!(error.message.contains("https"), "{}", error.message);
        assert_eq!(cloud_poll(&app).unwrap_err().code, "failed");
        assert_eq!(cloud_status(&app).unwrap(), CloudStatus::NotConnected);
        let list = cloud_icms(&app).unwrap();
        assert!(list.icms.is_empty());
        assert_eq!(list.hints.len(), 1);
        assert_eq!(verify_url(&app).unwrap_err().code, "failed");
        assert!(!cloud_disconnect(&app).unwrap().signed_out);
    }

    #[test]
    fn the_sign_in_in_the_browser_goes_to_the_core() {
        let world = World::new();
        let app = world.app();
        let error = cloud_browser_start(&app, "http://x.wirdrei.cloud").unwrap_err();
        assert!(error.message.contains("https"), "{}", error.message);
        // The app of these tests has no browser: the address comes to copy.
        let start = cloud_browser_start(&app, "https://x.wirdrei.cloud").unwrap();
        let manual = start.manual_url.expect("the address to copy");
        assert!(manual.starts_with("https://x.wirdrei.cloud/connect/device?"));
        cancel_cloud_browser(&app).unwrap();
        let error = cloud_browser_wait(&app).unwrap_err();
        assert_eq!(error.code, "failed");
        assert!(std::net::TcpListener::bind(("127.0.0.1", start.port)).is_ok());
    }

    /// The names here, the Tauri commands in `main.rs` and the calls of the
    /// page are the same list.
    #[test]
    fn every_command_is_registered_and_called_by_the_page() {
        let main = include_str!("main.rs");
        let page = include_str!("../../src/lib/backend.ts");
        for name in COMMANDS {
            assert!(
                main.contains(&format!("fn {name}(")),
                "main.rs has no command {name}"
            );
            assert!(
                page.contains(&format!("'{name}'")),
                "the page never calls {name}"
            );
        }
        let handler = main
            .split("generate_handler![")
            .nth(1)
            .and_then(|rest| rest.split(']').next())
            .expect("main.rs registers its commands");
        let registered: Vec<&str> = handler
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(registered, COMMANDS);
        let mut called: Vec<&str> = page
            .split("call('")
            .skip(1)
            .filter_map(|rest| rest.split('\'').next())
            .collect();
        called.sort();
        called.dedup();
        let mut known = COMMANDS.to_vec();
        known.sort();
        assert_eq!(called, known, "the page calls exactly these");
    }
}
