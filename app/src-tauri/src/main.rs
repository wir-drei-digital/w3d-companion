//! The window of `w3d`. Each Tauri command hands its call to one function of
//! `commands`, which calls one method of the core, off the main thread.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::{Arc, Mutex};
use tauri::Emitter;
use tauri::State;
use tauri_plugin_dialog::DialogExt;
use w3d_app::commands::{
    self, Answer, AuthDone, CommandError, Done, FetchLine, ItemView, LoginLine,
};
use w3d_app::place;
use w3d_core::cloud::{BrowserStart, CloudIcms, CloudStatus, DeviceStart, Disconnected, Poll};
use w3d_core::ports::{Env, LineSink};
use w3d_core::real::{KeyringSecrets, ProcessRunner, RealEnv, SystemBrowser, UreqHttp};
use w3d_core::status::{IcmInfo, Status};
use w3d_core::App;

type Core<'a> = State<'a, Arc<App>>;

/// The sentence from the first start, shown once in the window.
struct Note(Mutex<Option<String>>);

async fn blocking<T: Send + 'static>(
    app: &Arc<App>,
    work: impl FnOnce(&App) -> Answer<T> + Send + 'static,
) -> Answer<T> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || work(&app))
        .await
        .unwrap_or_else(|e| {
            Err(CommandError {
                code: "failed",
                message: format!("Der Auftrag brach ab: {e}"),
            })
        })
}

#[tauri::command]
async fn status(core: Core<'_>) -> Answer<Status> {
    blocking(&core, commands::status).await
}

/// Opens the dialog for a folder and makes it the ICM. `None` when the person
/// closes the dialog.
#[tauri::command]
async fn choose_folder(window: tauri::Window, core: Core<'_>) -> Answer<Option<IcmInfo>> {
    let picked =
        tauri::async_runtime::spawn_blocking(move || window.dialog().file().blocking_pick_folder())
            .await
            .ok()
            .flatten();
    let Some(folder) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    blocking(&core, move |app| commands::use_icm(app, &folder))
        .await
        .map(Some)
}

#[tauri::command]
async fn install(core: Core<'_>, id: String) -> Answer<Done> {
    blocking(&core, move |app| commands::install(app, &id)).await
}

#[tauri::command]
async fn update(core: Core<'_>, id: String) -> Answer<Done> {
    blocking(&core, move |app| commands::update(app, &id)).await
}

#[tauri::command]
async fn update_all(core: Core<'_>) -> Answer<Vec<ItemView>> {
    blocking(&core, commands::update_all).await
}

/// Each line the sign-in prints goes to the page as the event `login_line`
/// (`{ id, line }`), so the row can show the address or the code.
#[tauri::command]
async fn login(
    window: tauri::Window,
    core: Core<'_>,
    id: String,
    key: Option<String>,
) -> Answer<AuthDone> {
    let tool = id.clone();
    let sink = LineSink::new(move |line| {
        let _ = window.emit(
            "login_line",
            LoginLine {
                id: tool.clone(),
                line: line.to_string(),
            },
        );
    });
    blocking(&core, move |app| commands::login(app, &id, key, Some(sink))).await
}

#[tauri::command]
async fn cancel_login(core: Core<'_>) -> Answer<()> {
    commands::cancel_login(&core)
}

#[tauri::command]
async fn logout(core: Core<'_>, id: String) -> Answer<AuthDone> {
    blocking(&core, move |app| commands::logout(app, &id)).await
}

/// Opens the cloud in the browser and listens on 127.0.0.1 for its answer.
#[tauri::command]
async fn cloud_browser_start(core: Core<'_>, address: String) -> Answer<BrowserStart> {
    blocking(&core, move |app| {
        commands::cloud_browser_start(app, &address)
    })
    .await
}

/// Waits off the main thread until the browser comes back, the time runs out
/// or `cancel_cloud_browser` stops it.
#[tauri::command]
async fn cloud_browser_wait(core: Core<'_>) -> Answer<CloudStatus> {
    blocking(&core, commands::cloud_browser_wait).await
}

#[tauri::command]
async fn cancel_cloud_browser(core: Core<'_>) -> Answer<()> {
    commands::cancel_cloud_browser(&core)
}

#[tauri::command]
async fn cloud_connect(core: Core<'_>, address: String) -> Answer<DeviceStart> {
    blocking(&core, move |app| commands::cloud_connect(app, &address)).await
}

#[tauri::command]
async fn cloud_poll(core: Core<'_>) -> Answer<Poll> {
    blocking(&core, commands::cloud_poll).await
}

#[tauri::command]
async fn cloud_status(core: Core<'_>) -> Answer<CloudStatus> {
    blocking(&core, commands::cloud_status).await
}

#[tauri::command]
async fn cloud_disconnect(core: Core<'_>) -> Answer<Disconnected> {
    blocking(&core, commands::cloud_disconnect).await
}

#[tauri::command]
async fn cloud_icms(core: Core<'_>) -> Answer<CloudIcms> {
    blocking(&core, commands::cloud_icms).await
}

/// Asks where the ICM `id` should go (a folder dialog), then fetches it into a
/// new folder named after it there. `None` when the person closes the dialog.
/// Each line of git goes to the page as the event `fetch_line` (`{ id, line }`).
#[tauri::command]
async fn cloud_fetch(window: tauri::Window, core: Core<'_>, id: String) -> Answer<Option<IcmInfo>> {
    let dialog = window.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        dialog
            .dialog()
            .file()
            .set_title("Wohin soll das ICM?")
            .blocking_pick_folder()
    })
    .await
    .ok()
    .flatten();
    let Some(place) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    let icm = id.clone();
    let sink = LineSink::new(move |line| {
        let _ = window.emit(
            "fetch_line",
            FetchLine {
                id: icm.clone(),
                line: line.to_string(),
            },
        );
    });
    blocking(&core, move |app| {
        commands::cloud_fetch(app, &id, &place, Some(sink))
    })
    .await
    .map(Some)
}

#[tauri::command]
async fn cancel_fetch(core: Core<'_>) -> Answer<()> {
    commands::cancel_fetch(&core)
}

/// Opens the address where the person confirms the code of the cloud. The
/// address comes from the core (the one the person entered), not the page.
#[tauri::command]
async fn open_verify_url(core: Core<'_>) -> Answer<()> {
    let url = blocking(&core, commands::verify_url).await?;
    commands::open_in_browser(&url)
}

/// What the first start did, once; afterwards `None`.
#[tauri::command]
async fn setup_note(note: State<'_, Note>) -> Answer<Option<String>> {
    Ok(note.0.lock().map(|mut n| n.take()).unwrap_or(None))
}

fn main() {
    let env = RealEnv;
    let placed = std::env::current_exe()
        .map(|exe| {
            place::place_cli(
                &env,
                &ProcessRunner,
                &place::bundled(&exe, env.os()),
                env!("CARGO_PKG_VERSION"),
            )
        })
        .unwrap_or_else(|e| place::Placed::NoSource {
            reason: e.to_string(),
        });
    let note = placed.message();
    if let Some(note) = &note {
        eprintln!("{note}");
    }
    let git_helper = place::placed_at(&env);
    let core = App::new(
        Box::new(env),
        Box::new(UreqHttp::from_env()),
        Box::new(ProcessRunner),
        Box::new(KeyringSecrets),
    )
    .with_browser(Box::new(SystemBrowser))
    .with_git_helper(git_helper);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Arc::new(core))
        .manage(Note(Mutex::new(note)))
        .invoke_handler(tauri::generate_handler![
            status,
            choose_folder,
            install,
            update,
            update_all,
            login,
            cancel_login,
            logout,
            cloud_browser_start,
            cloud_browser_wait,
            cancel_cloud_browser,
            cloud_connect,
            cloud_poll,
            cloud_status,
            cloud_disconnect,
            cloud_icms,
            cloud_fetch,
            cancel_fetch,
            open_verify_url,
            setup_note
        ])
        .run(tauri::generate_context!())
        .expect("the window starts");
}
