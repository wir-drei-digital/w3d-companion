mod common;

use common::*;
use w3d_core::auth::LoginNeeds;
use w3d_core::{AuthState, Secret};

const KEY: &str = "tw-SECRET-4242-key";

fn world_with(tool_line: &str) -> (World, std::path::PathBuf) {
    let world = World::new();
    world.icm(SPEC_EXAMPLE);
    let path = world.fakecli(
        &world.env.bin_dir(),
        tool_line,
        &format!("{tool_line} 0.1.0"),
    );
    (world, path)
}

/// Everything the tool shows of a run: report, status JSON, error, commands.
fn visible(world: &World, shown: &str) -> String {
    let status = serde_json::to_string(&world.app().status().unwrap()).unwrap();
    let args: String = world
        .runner
        .commands()
        .iter()
        .map(|c| format!("{} {}", c.program.display(), c.args.join(" ")))
        .collect();
    format!("{shown}\n{status}\n{args}\n{:?}", world.runner.commands())
}

#[test]
fn browser_login_runs_auth_login_shows_its_output_and_reads_the_status_again() {
    let (world, path) = world_with("bexio");
    assert_eq!(
        world.app().login_needs("bexio").unwrap(),
        LoginNeeds::Browser
    );
    let report = world.app().login("bexio", None).unwrap();
    assert!(
        report.output.contains("login.example/device"),
        "{}",
        report.output
    );
    assert_eq!(report.status.auth, AuthState::SignedIn);
    let login = world
        .runner
        .commands()
        .into_iter()
        .find(|c| c.args == ["auth", "login"])
        .unwrap();
    assert!(login.stream && login.stdin.is_none());
    assert!(std::fs::read_to_string(sidecar(&path, "args"))
        .unwrap()
        .contains("auth login"));
}

#[test]
fn key_login_goes_to_stdin_only() {
    let (world, path) = world_with("twentycrm");
    assert_eq!(
        world.app().login_needs("twentycrm").unwrap(),
        LoginNeeds::Key {
            field: "API-Schlüssel".into()
        }
    );
    let report = world
        .app()
        .login("twentycrm", Some(Secret::new(KEY)))
        .unwrap();
    assert_eq!(report.status.auth, AuthState::SignedIn);
    assert_eq!(
        std::fs::read_to_string(sidecar(&path, "stdin")).unwrap(),
        KEY
    );
    let set = world
        .runner
        .commands()
        .into_iter()
        .find(|c| c.args[0] == "config")
        .unwrap();
    assert_eq!(set.args, ["config", "set", "api-key"]);
    assert!(!set.stream);
    // In no argument the CLI saw, in nothing the tool shows.
    assert!(!std::fs::read_to_string(sidecar(&path, "args"))
        .unwrap()
        .contains(KEY));
    let shown = serde_json::to_string(&report).unwrap();
    assert!(!visible(&world, &shown).contains(KEY));
}

#[test]
fn a_key_echoed_in_the_cli_error_is_blacked_out() {
    let (world, path) = world_with("twentycrm");
    std::fs::write(sidecar(&path, "reject"), "").unwrap();
    let err = world
        .app()
        .login("twentycrm", Some(Secret::new(KEY)))
        .unwrap_err()
        .to_string();
    assert!(err.contains("invalid key"), "{err}");
    assert!(err.contains("***"), "{err}");
    assert!(!visible(&world, &err).contains(KEY));
}

#[test]
fn a_key_login_without_a_key_is_refused() {
    let (world, _) = world_with("twentycrm");
    assert!(world.app().login("twentycrm", None).is_err());
    assert!(world
        .app()
        .login("twentycrm", Some(Secret::new("  ")))
        .is_err());
}

#[test]
fn login_for_a_tool_that_is_not_installed_is_refused() {
    let world = World::new();
    world.icm(SPEC_EXAMPLE);
    let err = world.app().login("bexio", None).unwrap_err().to_string();
    assert!(
        err.contains("nicht installiert") && err.contains("w3d install bexio"),
        "{err}"
    );
    assert!(world.runner.commands().is_empty());
}

#[test]
fn logout_runs_auth_logout() {
    let (world, _) = world_with("bexio");
    world.app().login("bexio", None).unwrap();
    let report = world.app().logout("bexio").unwrap();
    assert_eq!(report.status.auth, AuthState::SignedOut);
}

#[test]
fn a_secret_never_prints() {
    let secret = Secret::new(KEY);
    assert!(!format!("{secret:?}").contains(KEY));
}

#[test]
fn a_key_with_a_line_break_inside_is_refused() {
    let (world, path) = world_with("twentycrm");
    let err = world
        .app()
        .login("twentycrm", Some(Secret::new("tw-FIRST\ntw-SECOND\n")))
        .unwrap_err()
        .to_string();
    assert!(err.contains("Zeilenumbruch"), "{err}");
    assert!(!err.contains("tw-FIRST") && !err.contains("tw-SECOND"));
    assert!(!sidecar(&path, "stdin").exists());
    // A trailing line break alone is fine.
    world
        .app()
        .login("twentycrm", Some(Secret::new(format!("{KEY}\r\n"))))
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(sidecar(&path, "stdin")).unwrap(),
        KEY
    );
}

#[test]
fn each_line_and_word_of_a_key_is_blacked_out() {
    let key = Secret::new("tw-PART-one tw-PART-two\nlast-line abc");
    let text = "rejected tw-PART-one, then last-line and abc";
    let clean = w3d_core::auth::redact(text, &key);
    assert!(
        !clean.contains("tw-PART-one") && !clean.contains("last-line"),
        "{clean}"
    );
    // Words shorter than four characters stay readable.
    assert!(clean.contains("abc"), "{clean}");
}

#[test]
fn every_line_of_a_multi_line_key_is_blacked_out_whatever_its_length() {
    let key = Secret::new("  tw-LONG-part\r\nxyz  \n");
    let text = "got tw-LONG-part and xyz, and tw-LONG-part\r\nxyz";
    let clean = w3d_core::auth::redact(text, &key);
    assert!(
        !clean.contains("tw-LONG") && !clean.contains("xyz"),
        "{clean}"
    );
}

#[test]
fn surrounding_whitespace_of_a_key_is_dropped_before_it_is_passed_on() {
    let (world, path) = world_with("twentycrm");
    world
        .app()
        .login("twentycrm", Some(Secret::new(format!("  {KEY}\t \n"))))
        .unwrap();
    let sent = world
        .runner
        .commands()
        .into_iter()
        .find_map(|c| c.stdin)
        .unwrap();
    assert_eq!(sent.expose(), KEY);
    assert!(sidecar(&path, "stdin").exists());
}

/// Runs the real fake CLI, but a run with a key fails with the key in the error.
struct EchoingRunner;

impl w3d_core::ports::Runner for EchoingRunner {
    fn run(&self, command: &w3d_core::ports::Command) -> Result<w3d_core::ports::Output, String> {
        match &command.stdin {
            Some(key) => Err(format!("broken pipe while sending {}", key.expose())),
            None => w3d_core::real::ProcessRunner.run(command),
        }
    }
}

#[test]
fn a_key_in_an_error_of_the_runner_is_blacked_out() {
    let (world, _) = world_with("twentycrm");
    let app = w3d_core::App::new(
        Box::new(world.env.clone()),
        Box::new(world.http.clone()),
        Box::new(EchoingRunner),
        Box::new(world.secrets.clone()),
    );
    let err = app
        .login("twentycrm", Some(Secret::new(KEY)))
        .unwrap_err()
        .to_string();
    assert!(!err.contains(KEY), "{err}");
    assert!(err.contains("broken pipe"), "{err}");
}

#[test]
fn a_hanging_browser_sign_in_stops_at_its_time_limit() {
    let (world, path) = world_with("bexio");
    std::fs::write(sidecar(&path, "sleep-login"), "5").unwrap();
    let app = world
        .app()
        .with_login_timeout(std::time::Duration::from_millis(300));
    let started = std::time::Instant::now();
    let err = app.login("bexio", None).unwrap_err().to_string();
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    assert!(err.contains("nicht geantwortet"), "{err}");
}

#[test]
fn a_browser_sign_in_can_be_cancelled() {
    let (world, path) = world_with("bexio");
    std::fs::write(sidecar(&path, "sleep-login"), "5").unwrap();
    let app = world.app();
    let started = std::time::Instant::now();
    let err = std::thread::scope(|s| {
        let running = s.spawn(|| app.login("bexio", None));
        // Cancel once the sign-in runs.
        while !std::fs::read_to_string(sidecar(&path, "args"))
            .unwrap_or_default()
            .contains("auth login")
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        app.cancel_login();
        running.join().unwrap()
    })
    .unwrap_err()
    .to_string();
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    assert!(err.contains("abgebrochen"), "{err}");
}

#[test]
fn every_program_start_has_a_time_limit() {
    let (world, _) = world_with("twentycrm");
    world
        .app()
        .login("twentycrm", Some(Secret::new(KEY)))
        .unwrap();
    world.app().logout("twentycrm").unwrap();
    let commands = world.runner.commands();
    assert!(!commands.is_empty());
    for command in commands {
        assert!(
            command.timeout <= std::time::Duration::from_secs(60),
            "{:?}",
            command.args
        );
    }
}

#[test]
fn only_one_browser_sign_in_runs_at_a_time() {
    let (world, path) = world_with("bexio");
    std::fs::write(sidecar(&path, "sleep-login"), "5").unwrap();
    let app = world.app();
    let (first, second) = std::thread::scope(|s| {
        let running = s.spawn(|| app.login("bexio", None));
        while !std::fs::read_to_string(sidecar(&path, "args"))
            .unwrap_or_default()
            .contains("auth login")
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let second = app.login("bexio", None);
        app.cancel_login();
        (running.join().unwrap(), second)
    });
    let second = second.unwrap_err().to_string();
    assert_eq!(second, w3d_core::auth::BROWSER_BUSY);
    assert!(first.unwrap_err().to_string().contains("abgebrochen"));
    let logins = std::fs::read_to_string(sidecar(&path, "args"))
        .unwrap()
        .matches("auth login")
        .count();
    assert_eq!(logins, 1, "the second one never started");
    // Once the first ended, the next one may run.
    std::fs::remove_file(sidecar(&path, "sleep-login")).unwrap();
    assert!(app.login("bexio", None).is_ok());
}

#[test]
fn the_lines_of_a_browser_sign_in_reach_the_window_while_it_runs() {
    let (world, _) = world_with("bexio");
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen = lines.clone();
    let sink = w3d_core::ports::LineSink::new(move |line| {
        seen.lock().unwrap().push(line.to_string());
    });
    world.app().login_with("bexio", None, Some(sink)).unwrap();
    let lines = lines.lock().unwrap().clone();
    assert_eq!(
        lines,
        ["Open https://login.example/device and enter ABCD-EFGH"]
    );
}

#[test]
fn the_status_read_after_a_key_sign_in_has_the_key_blacked_out() {
    let world = World::new();
    world.icm(SPEC_EXAMPLE);
    world.fakecli(&world.env.bin_dir(), "twentycrm", "twentycrm 0.1.0");
    let runner = FnRunner::new(|c| {
        let out = |code: i32, stdout: &str, stderr: &str| {
            Ok(w3d_core::ports::Output {
                code: Some(code),
                stdout: stdout.into(),
                stderr: stderr.into(),
            })
        };
        match c
            .args
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            ["version"] => out(0, "twentycrm 0.1.0\n", ""),
            ["auth", "status"] => out(1, "", &format!("key {KEY} is not valid\n")),
            _ => out(0, "ok\n", ""),
        }
    });
    let report = world
        .app_with(runner)
        .login("twentycrm", Some(Secret::new(KEY)))
        .unwrap();
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains(KEY), "{json}");
    assert!(matches!(report.status.auth, AuthState::Unknown { .. }));
}
