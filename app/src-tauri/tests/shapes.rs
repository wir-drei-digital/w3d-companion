//! The JSON the page gets, one sample of each shape, kept in
//! `app/src/lib/core-shapes.json`. The page test (`src/shapes.test.ts`) checks
//! that file against what the page expects (`src/lib/types.ts`). When a type of
//! the core changes, this test fails; `W3D_WRITE_SHAPES=1 cargo test -p w3d-app
//! --test shapes` writes the file anew, and the page test says whether the page
//! still fits.
use semver::Version;
use serde_json::{json, Value};
use std::path::PathBuf;
use w3d_app::commands::{AuthDone, CommandError, Done, FetchLine, ItemView, LoginLine};
use w3d_core::auth::LoginNeeds;
use w3d_core::cloud::{
    BrowserStart, CloudDevice, CloudIcm, CloudIcms, CloudStatus, Credential, DeviceStart,
    Disconnected, Person, Poll,
};
use w3d_core::status::{IcmInfo, Status};
use w3d_core::{AuthState, Hint, InstallState, ToolStatus};

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

fn tool(id: &str, install: InstallState, auth: AuthState, login: LoginNeeds) -> ToolStatus {
    ToolStatus {
        id: id.into(),
        title: id.into(),
        description: "Beschreibung".into(),
        install,
        target: Some(v("0.2.0")),
        auth,
        login,
        update_waits: false,
        hints: vec![Hint::new(
            "icm_auth",
            "Die Anmeldung prüft der Workspace selbst.",
        )],
    }
}

fn samples() -> Value {
    let path = || PathBuf::from("/home/anna/.icm/bin/x");
    let tools = vec![
        tool(
            "missing",
            InstallState::Missing,
            AuthState::SignedIn,
            LoginNeeds::Browser,
        ),
        tool(
            "installed",
            InstallState::Installed {
                version: v("0.1.0"),
                path: path(),
            },
            AuthState::SignedOut,
            LoginNeeds::Key {
                field: "API-Schlüssel".into(),
            },
        ),
        tool(
            "elsewhere",
            InstallState::Elsewhere {
                version: v("0.1.0"),
                path: path(),
            },
            AuthState::NotNeeded,
            LoginNeeds::Nothing,
        ),
        tool(
            "update_available",
            InstallState::UpdateAvailable {
                version: v("0.1.0"),
                path: path(),
            },
            AuthState::Unknown {
                reason: "kein JSON".into(),
            },
            LoginNeeds::Browser,
        ),
        tool(
            "newer_than_pinned",
            InstallState::NewerThanPinned {
                version: v("0.3.0"),
                path: path(),
            },
            AuthState::SignedIn,
            LoginNeeds::Browser,
        ),
        tool(
            "managed_by_icm",
            InstallState::ManagedByIcm,
            AuthState::NotNeeded,
            LoginNeeds::Nothing,
        ),
        tool(
            "unreadable",
            InstallState::Unreadable {
                reason: "Es fehlt «bin».".into(),
            },
            AuthState::NotNeeded,
            LoginNeeds::Nothing,
        ),
    ];
    let status = Status {
        icm: IcmInfo {
            name: "Muster Bau".into(),
            version: Some("1.2.0".into()),
            path: PathBuf::from("/home/anna/muster-bau"),
            manifest: Some(PathBuf::from("/home/anna/muster-bau/icm.toml")),
        },
        cloud: Some("https://muster.wirdrei.cloud".into()),
        tools: tools.clone(),
        hints: vec![Hint::new(
            "config_broken",
            "Die Einstellungen waren kaputt.",
        )],
    };
    let done = Done {
        message: "installiert".into(),
        hints: vec![],
        status: tools[1].clone(),
    };
    json!({
        "status": status,
        // The answer of `choose_folder` and `cloud_fetch`, here without a manifest.
        "icm_info": IcmInfo {
            name: "muster-bau".into(),
            version: None,
            path: PathBuf::from("/home/anna/muster-bau"),
            manifest: None,
        },
        "done": done.clone(),
        "item_view": [
            ItemView { id: "a".into(), done: Some(done), error: None },
            ItemView { id: "b".into(), done: None, error: Some("kaputt".into()) },
        ],
        "auth_done": AuthDone { output: String::new(), status: tools[0].clone() },
        "device_start": DeviceStart {
            origin: "https://muster.wirdrei.cloud".into(),
            user_code: "WXYZ-2345".into(),
            verify_url: "https://muster.wirdrei.cloud/connect/device".into(),
            expires_in: 600,
            interval: 5,
        },
        "browser_start": BrowserStart {
            origin: "https://muster.wirdrei.cloud".into(),
            port: 51234,
            manual_url: Some("https://muster.wirdrei.cloud/connect/device?port=51234".into()),
        },
        "disconnected": Disconnected { signed_out: false, note: Some("nicht erreichbar".into()) },
        "poll": [
            Poll::Waiting { interval: 5 },
            Poll::Connected { origin: "https://muster.wirdrei.cloud".into(), credential: Some(Credential::Runner) },
            Poll::Expired,
        ],
        "cloud_status": [
            CloudStatus::NotConnected,
            CloudStatus::Connected {
                origin: "https://muster.wirdrei.cloud".into(),
                credential: Some(Credential::App),
                person: Some(Person { name: "Anna Muster".into(), email: "anna@muster.ch".into() }),
                device: Some(CloudDevice { id: "dev_1".into(), name: "annas-macbook".into(), kind: "desktop".into() }),
            },
            CloudStatus::Revoked { origin: "https://muster.wirdrei.cloud".into(), reason: "getrennt".into() },
            CloudStatus::Expired { origin: "https://muster.wirdrei.cloud".into(), reason: "abgelaufen".into() },
            CloudStatus::Unreachable { origin: "https://muster.wirdrei.cloud".into(), reason: "kein Netz".into() },
        ],
        "cloud_icms": CloudIcms {
            icms: vec![CloudIcm {
                id: "1".into(),
                name: "Muster Bau".into(),
                remote_url: Some("https://git.muster.ch/muster/muster-bau.git".into()),
            }],
            hints: vec![Hint::new("cloud_icms", "Die Liste braucht ein Token.")],
        },
        "command_error": CommandError { code: "failed", message: "kaputt".into() },
        "login_line": LoginLine { id: "m365".into(), line: "https://login.example/device".into() },
        "fetch_line": FetchLine { id: "icm_1".into(), line: "Cloning into 'muster-bau'...".into() },
    })
}

#[test]
fn the_shapes_file_is_what_the_core_gives() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("src")
        .join("lib")
        .join("core-shapes.json");
    let now = serde_json::to_string_pretty(&samples()).unwrap() + "\n";
    if std::env::var_os("W3D_WRITE_SHAPES").is_some() {
        std::fs::write(&file, &now).unwrap();
    }
    let kept = std::fs::read_to_string(&file).unwrap_or_default();
    assert_eq!(
        kept, now,
        "core-shapes.json is out of date: run W3D_WRITE_SHAPES=1 cargo test -p w3d-app --test shapes, then npm test"
    );
}
