//! Fetching an ICM: the Hub names the candidates (`GET /api/icms`), the
//! system's git clones from the ICM's own remote. Git is always a fake here.
mod common;

use common::*;
use std::path::PathBuf;
use w3d_core::cloud::Poll;
use w3d_core::fetch::{check_remote, folder_name, FetchOptions, Target};
use w3d_core::ports::{Command, Output};
use w3d_core::App;

const HUB: &str = "https://cloud.example.com";
const REMOTE: &str = "https://git.example.com/muster/muster-bau.git";

/// Connected, with a token of the person and this list of ICMs.
fn connected_with(world: &World, list: &str) {
    world.http.post(
        &format!("{HUB}/api/auth/device/start"),
        reply(
            200,
            r#"{"user_code":"ABCD-EFGH","device_code":"dev-123","expires_in":600,"interval":5}"#,
        ),
    );
    world.http.post(
        &format!("{HUB}/api/auth/device/poll"),
        reply(200, r#"{"access_token":"at","refresh_token":"r1"}"#),
    );
    let app = world.app();
    app.cloud_connect(HUB).unwrap();
    assert!(matches!(app.cloud_poll().unwrap(), Poll::Connected { .. }));
    world.http.post(
        &format!("{HUB}/api/auth/refresh"),
        reply(200, r#"{"access_token":"at","refresh_token":"r2"}"#),
    );
    world
        .http
        .get(&format!("{HUB}/api/icms"), reply(200, list.to_string()));
}

fn list_with(remote: &str) -> String {
    format!(
        r#"{{"data":[{{"id":"icm_1","type":"icm","attributes":{{"name":"Muster Bau","remote_url":"{remote}"}}}}]}}"#
    )
}

/// A fake `git` in a folder on the path of the fake environment.
fn put_git(world: &World) -> PathBuf {
    let dir = world.dir.path().join("tools");
    std::fs::create_dir_all(&dir).unwrap();
    let git = dir.join("git");
    std::fs::write(&git, "fake").unwrap();
    world.env.path.lock().unwrap().push(dir);
    git
}

fn ok() -> Output {
    Output {
        code: Some(0),
        stdout: String::new(),
        stderr: "Cloning into 'x'...\n".into(),
    }
}

fn failed(stderr: &str) -> Output {
    Output {
        code: Some(128),
        stdout: String::new(),
        stderr: stderr.into(),
    }
}

/// The folder git was asked to clone into (the last argument).
fn target_of(command: &Command) -> PathBuf {
    PathBuf::from(command.args.last().unwrap())
}

/// A git that clones an ICM: the folder with an `icm.toml`.
fn cloning_git() -> FnRunner {
    cloning_git_with(&[])
}

/// The same, where these settings stand in the config of the clone already.
fn cloning_git_with(settings: &'static [(&str, &str)]) -> FnRunner {
    FnRunner::new(move |command| {
        if command.args[0] == "config" {
            let key = command.args.last().unwrap();
            let get = command.args.iter().any(|a| a == "--get");
            let there = settings.iter().find(|(k, _)| k == key);
            return Ok(Output {
                code: Some(if get && there.is_none() { 1 } else { 0 }),
                stdout: match there {
                    Some((_, value)) if get => format!("{value}\n"),
                    _ => String::new(),
                },
                stderr: String::new(),
            });
        }
        let folder = target_of(command);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("icm.toml"),
            "schema = 1\n[icm]\nname = \"Muster Bau\"\n",
        )
        .unwrap();
        Ok(ok())
    })
}

/// A git that leaves half a clone behind and fails with `stderr`.
fn half_git(stderr: &'static str) -> FnRunner {
    FnRunner::new(move |command| {
        let folder = target_of(command);
        std::fs::create_dir_all(folder.join(".git")).unwrap();
        std::fs::write(folder.join(".git/HEAD"), "ref").unwrap();
        Ok(failed(stderr))
    })
}

fn target(world: &World) -> PathBuf {
    world.dir.path().join("work").join("muster-bau")
}

fn quiet() -> FetchOptions {
    FetchOptions::default()
}

#[test]
fn the_list_of_the_cloud_names_the_remote_of_each_icm() {
    let world = World::new();
    connected_with(&world, &list_with(REMOTE));
    let list = world.app().cloud_icms().unwrap();
    assert_eq!(list.icms.len(), 1);
    assert_eq!(list.icms[0].name, "Muster Bau");
    assert_eq!(list.icms[0].remote_url.as_deref(), Some(REMOTE));
}

#[test]
fn fetch_runs_git_clone_without_a_shell_with_the_remote_after_double_dash() {
    let world = World::new();
    connected_with(&world, &list_with(REMOTE));
    let git = put_git(&world);
    let runner = cloning_git();
    let app = world.app_with(runner.clone());
    let folder = target(&world);
    let icm = app
        .cloud_fetch("Muster Bau", Target::Folder(folder.clone()), quiet())
        .unwrap();
    assert_eq!(icm.name, "Muster Bau");

    let commands = runner.commands.lock().unwrap().clone();
    assert_eq!(commands.len(), 1);
    let clone = &commands[0];
    assert_eq!(clone.program, git);
    assert_eq!(
        clone.args,
        [
            "clone".to_string(),
            "--".into(),
            REMOTE.into(),
            folder.display().to_string()
        ]
    );
    assert!(clone.stdin.is_none());
    // From the window git never waits for a prompt on a terminal.
    assert!(clone
        .env
        .contains(&("GIT_TERMINAL_PROMPT".to_string(), "0".to_string())));

    // The folder is now the ICM of the app, as if the person had chosen it.
    let (current, _) = app.current().unwrap();
    assert_eq!(current.path, w3d_core::real_path(&folder).unwrap());
}

#[test]
fn from_a_terminal_git_may_ask_there() {
    let world = World::new();
    connected_with(&world, &list_with(REMOTE));
    put_git(&world);
    let runner = cloning_git();
    let options = FetchOptions {
        interactive: true,
        ..FetchOptions::default()
    };
    world
        .app_with(runner.clone())
        .cloud_fetch("Muster Bau", Target::Folder(target(&world)), options)
        .unwrap();
    let commands = runner.commands.lock().unwrap().clone();
    assert!(commands[0]
        .env
        .iter()
        .all(|(name, _)| name != "GIT_TERMINAL_PROMPT"));
}

#[test]
fn the_id_of_the_cloud_names_the_icm_too() {
    let world = World::new();
    connected_with(&world, &list_with(REMOTE));
    put_git(&world);
    let app = world.app_with(cloning_git());
    app.cloud_fetch("icm_1", Target::Folder(target(&world)), quiet())
        .unwrap();
}

#[test]
fn inside_a_folder_the_icm_gets_a_folder_named_after_it() {
    assert_eq!(folder_name("Muster Bau"), "muster-bau");
    assert_eq!(folder_name("Müller & Söhne AG"), "mueller-soehne-ag");
    assert_eq!(folder_name("../.."), "icm");
    assert_eq!(folder_name("  "), "icm");

    let world = World::new();
    connected_with(&world, &list_with(REMOTE));
    put_git(&world);
    let place = world.dir.path().join("Dokumente");
    std::fs::create_dir_all(&place).unwrap();
    std::fs::write(place.join("notiz.txt"), "bleibt").unwrap();
    let runner = cloning_git();
    let icm = world
        .app_with(runner.clone())
        .cloud_fetch("Muster Bau", Target::Inside(place.clone()), quiet())
        .unwrap();
    assert_eq!(
        icm.path,
        w3d_core::real_path(&place.join("muster-bau")).unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(place.join("notiz.txt")).unwrap(),
        "bleibt"
    );
}

#[test]
fn an_icm_the_cloud_does_not_name_is_refused_without_git() {
    let world = World::new();
    connected_with(&world, &list_with(REMOTE));
    put_git(&world);
    let runner = cloning_git();
    let error = world
        .app_with(runner.clone())
        .cloud_fetch("Fremd", Target::Folder(target(&world)), quiet())
        .unwrap_err();
    assert!(error.to_string().contains("«Fremd»"), "{error}");
    assert!(runner.commands.lock().unwrap().is_empty());
    assert!(!target(&world).exists());
}

#[test]
fn without_the_list_of_the_cloud_nothing_is_fetched() {
    let world = World::new();
    put_git(&world);
    let runner = cloning_git();
    let error = world
        .app_with(runner.clone())
        .cloud_fetch("Muster Bau", Target::Folder(target(&world)), quiet())
        .unwrap_err();
    assert!(
        error.to_string().contains("nicht mit einer Cloud"),
        "{error}"
    );
    assert!(runner.commands.lock().unwrap().is_empty());
}

#[test]
fn only_a_plain_https_remote_counts() {
    assert!(check_remote(REMOTE).is_ok());
    for bad in [
        "http://git.example.com/muster/muster-bau.git",
        "ssh://git@git.example.com/muster/muster-bau.git",
        "git@git.example.com:muster/muster-bau.git",
        "file:///tmp/muster-bau.git",
        "ext::sh -c touch% /tmp/x",
        "--upload-pack=touch /tmp/x",
        "-https://git.example.com/x.git",
        "https://anna:geheim@git.example.com/muster/muster-bau.git",
        "https://git.example.com/muster/muster-bau.git?x=1",
        "https:///muster-bau.git",
        "",
    ] {
        assert!(check_remote(bad).is_err(), "{bad}");
    }
    let refused = check_remote("https://anna:geheim@git.example.com/x.git").unwrap_err();
    assert!(!refused.contains("geheim"), "{refused}");
}

#[test]
fn a_remote_from_the_list_that_is_not_https_is_refused_without_git() {
    for remote in [
        "http://git.example.com/muster/muster-bau.git",
        "ext::sh -c touch% /tmp/x",
        "--upload-pack=touch /tmp/x",
    ] {
        let world = World::new();
        connected_with(&world, &list_with(remote));
        put_git(&world);
        let runner = cloning_git();
        let error = world
            .app_with(runner.clone())
            .cloud_fetch("Muster Bau", Target::Folder(target(&world)), quiet())
            .unwrap_err();
        assert!(error.to_string().contains("https"), "{error}");
        assert!(runner.commands.lock().unwrap().is_empty(), "{remote}");
    }
}

#[test]
fn a_folder_that_is_not_empty_is_refused_and_left_as_it_is() {
    let world = World::new();
    connected_with(&world, &list_with(REMOTE));
    put_git(&world);
    let folder = target(&world);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("brief.txt"), "meins").unwrap();
    let runner = cloning_git();
    let error = world
        .app_with(runner.clone())
        .cloud_fetch("Muster Bau", Target::Folder(folder.clone()), quiet())
        .unwrap_err();
    assert!(error.to_string().contains("nicht leer"), "{error}");
    assert!(runner.commands.lock().unwrap().is_empty());
    assert_eq!(
        std::fs::read_to_string(folder.join("brief.txt")).unwrap(),
        "meins"
    );

    // A file in place of the folder is refused too.
    let file = world.dir.path().join("datei");
    std::fs::write(&file, "x").unwrap();
    assert!(world
        .app_with(cloning_git())
        .cloud_fetch("Muster Bau", Target::Folder(file.clone()), quiet())
        .is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "x");
}

#[test]
fn without_git_the_person_learns_it_and_nothing_is_created() {
    let world = World::new();
    connected_with(&world, &list_with(REMOTE));
    let runner = cloning_git();
    let error = world
        .app_with(runner.clone())
        .cloud_fetch("Muster Bau", Target::Folder(target(&world)), quiet())
        .unwrap_err();
    assert!(error.to_string().contains("fehlt git"), "{error}");
    assert!(runner.commands.lock().unwrap().is_empty());
    assert!(!target(&world).exists());
}

#[test]
fn a_git_that_does_not_start_or_is_only_the_stub_of_the_mac_counts_as_missing() {
    for answer in [
        Err("No such file or directory".to_string()),
        Ok(failed(
            "xcrun: error: invalid active developer path (/Library/Developer/CommandLineTools), missing xcrun at: /Library/Developer/CommandLineTools/usr/bin/xcrun\n",
        )),
    ] {
        let world = World::new();
        connected_with(&world, &list_with(REMOTE));
        put_git(&world);
        let error = world
            .app_with(FnRunner::new(move |_| answer.clone()))
            .cloud_fetch("Muster Bau", Target::Folder(target(&world)), quiet())
            .unwrap_err();
        assert!(error.to_string().contains("fehlt git"), "{error}");
        assert!(!target(&world).exists());
    }
}

fn fetch_failing(stderr: &'static str, existing_empty: bool) -> (World, PathBuf, String) {
    let world = World::new();
    connected_with(&world, &list_with(REMOTE));
    put_git(&world);
    let folder = target(&world);
    if existing_empty {
        std::fs::create_dir_all(&folder).unwrap();
    }
    let error = world
        .app_with(half_git(stderr))
        .cloud_fetch("Muster Bau", Target::Folder(folder.clone()), quiet())
        .unwrap_err()
        .to_string();
    (world, folder, error)
}

#[test]
fn a_failed_clone_leaves_no_half_folder_behind() {
    let (_world, folder, error) = fetch_failing(
        "fatal: unable to access 'x': Could not resolve host: git.example.com\n",
        false,
    );
    assert!(!folder.exists(), "the half clone is gone");
    assert!(error.contains("git.example.com"), "{error}");
    assert!(error.contains("nicht erreichbar"), "{error}");

    // A folder that was there and empty stays, empty again.
    let (_world, folder, _) = fetch_failing("fatal: something else\n", true);
    assert!(folder.is_dir());
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
}

#[test]
fn a_refused_sign_in_at_the_git_host_says_so() {
    for stderr in [
        "fatal: could not read Username for 'https://git.example.com': terminal prompts disabled\n",
        "remote: HTTP Basic: Access denied\nfatal: Authentication failed for 'https://git.example.com/muster/muster-bau.git/'\n",
    ] {
        let (_world, folder, error) = fetch_failing(stderr, false);
        assert!(error.contains("Anmeldung bei git.example.com"), "{error}");
        assert!(!folder.exists());
    }
}

#[test]
fn no_access_to_the_icm_says_so() {
    for stderr in [
        "remote: Repository not found.\nfatal: repository 'https://git.example.com/muster/muster-bau.git/' not found\n",
        "fatal: unable to access 'https://git.example.com/muster/muster-bau.git/': The requested URL returned error: 403\n",
    ] {
        let (_world, folder, error) = fetch_failing(stderr, false);
        assert!(error.contains("keinen Zugang"), "{error}");
        assert!(error.contains("«Muster Bau»"), "{error}");
        assert!(!folder.exists());
    }
}

#[test]
fn a_cancelled_clone_is_stopped_and_cleaned_up() {
    let world = World::new();
    connected_with(&world, &list_with(REMOTE));
    put_git(&world);
    let folder = target(&world);
    // The runner stops git once the switch is set, as the real one does.
    let runner = FnRunner::new(|command: &Command| {
        let folder = target_of(command);
        std::fs::create_dir_all(folder.join(".git")).unwrap();
        let cancel = command.cancel.as_ref().expect("a clone can be cancelled");
        cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        Err("git wurde abgebrochen.".into())
    });
    let error = world
        .app_with(runner)
        .cloud_fetch("Muster Bau", Target::Folder(folder.clone()), quiet())
        .unwrap_err();
    assert!(error.to_string().contains("abgebrochen"), "{error}");
    assert!(!folder.exists());
}

/// A git whose clone holds this text at `place`, or nothing.
fn git_with(place: &'static str, manifest: Option<&'static str>) -> FnRunner {
    FnRunner::new(move |command| {
        let folder = target_of(command);
        std::fs::create_dir_all(&folder).unwrap();
        if let Some(text) = manifest {
            let file = folder.join(place);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        Ok(ok())
    })
}

#[test]
fn a_clone_without_an_icm_toml_is_fetched_and_chosen() {
    let world = World::new();
    connected_with(&world, &list_with(REMOTE));
    put_git(&world);
    let folder = target(&world);
    let app = world.app_with(git_with("", None));
    let info = app
        .cloud_fetch("Muster Bau", Target::Folder(folder.clone()), quiet())
        .unwrap();
    // The name of the folder, not the one in the list of the cloud.
    assert_eq!(info.name, "muster-bau");
    assert_eq!(info.manifest, None);
    assert_eq!(info.path, w3d_core::real_path(&folder).unwrap());
    let status = app.status().unwrap();
    assert_eq!(status.icm, info);
    assert_eq!(status.hints[0].code, "no_manifest");
}

#[test]
fn a_broken_icm_toml_in_the_clone_keeps_its_sentence() {
    for (text, sentence) in [
        ("schema = ", "kein gültiges TOML"),
        ("schema = 99\n", "Die App ist zu alt für diesen Workspace"),
    ] {
        for place in ["icm.toml", "_system/icm.toml"] {
            let world = World::new();
            connected_with(&world, &list_with(REMOTE));
            put_git(&world);
            let folder = target(&world);
            let error = world
                .app_with(git_with(place, Some(text)))
                .cloud_fetch("Muster Bau", Target::Folder(folder.clone()), quiet())
                .unwrap_err();
            assert!(error.to_string().contains(sentence), "{error}");
            assert!(folder.is_dir(), "a good clone is not thrown away");
        }
    }
}

#[test]
fn the_lines_of_git_reach_the_sink() {
    let world = World::new();
    connected_with(&world, &list_with(REMOTE));
    put_git(&world);
    let runner = cloning_git();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = lines.clone();
    let options = FetchOptions {
        on_line: Some(w3d_core::ports::LineSink::new(move |l| {
            seen.lock().unwrap().push(l.to_string())
        })),
        ..FetchOptions::default()
    };
    world
        .app_with(runner.clone())
        .cloud_fetch("Muster Bau", Target::Folder(target(&world)), options)
        .unwrap();
    let command = runner.commands.lock().unwrap()[0].clone();
    assert!(command.stream);
    assert!(command.on_line.is_some());
    command
        .on_line
        .unwrap()
        .send("Cloning into 'muster-bau'...");
    assert_eq!(lines.lock().unwrap().len(), 1);
}

// The ICMs in the git of the connected cloud (`git.<host of the cloud>`).

const OWN: &str = "https://git.cloud.example.com/icm_0123456789abcdefghij.git";

/// The app with the program git asks for the token.
fn app_with_helper(world: &World, runner: FnRunner) -> App {
    let program = world.dir.path().join("Programme für's Team").join("w3d");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::write(&program, "fake").unwrap();
    world.app_with(runner).with_git_helper(program)
}

#[test]
fn an_icm_of_the_cloud_is_cloned_with_the_helper_in_the_config_of_the_clone() {
    let world = World::new();
    connected_with(&world, &list_with(OWN));
    put_git(&world);
    let runner = cloning_git();
    let app = app_with_helper(&world, runner.clone());
    // At a terminal too git never asks: the person has no password there.
    let options = FetchOptions {
        interactive: true,
        ..FetchOptions::default()
    };
    let folder = target(&world);
    app.cloud_fetch("Muster Bau", Target::Folder(folder.clone()), options)
        .unwrap();
    let clone = runner.commands.lock().unwrap()[0].clone();
    let program = world.dir.path().join("Programme für's Team").join("w3d");
    let quoted = format!("'{}'", program.display().to_string().replace('\'', r"'\''"));
    assert_eq!(
        clone.args,
        [
            "clone".to_string(),
            "-c".into(),
            "credential.https://git.cloud.example.com.helper=".into(),
            "-c".into(),
            format!("credential.https://git.cloud.example.com.helper=!{quoted} cloud git-credential --cloud '{HUB}'"),
            "-c".into(),
            "credential.https://git.cloud.example.com.username=w3d".into(),
            "-c".into(),
            "http.https://git.cloud.example.com.followRedirects=false".into(),
            "--".into(),
            OWN.into(),
            folder.display().to_string()
        ]
    );
    let env = |name: &str| {
        clone
            .env
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(env("GIT_TERMINAL_PROMPT"), Some("0"));
    assert_eq!(env("GIT_ASKPASS"), Some(""));
    // The sentences for the person read what git prints in English.
    assert_eq!(env("LC_ALL"), Some("C"));
}

#[test]
fn a_host_that_only_looks_like_the_own_one_gets_no_helper() {
    for remote in [
        "https://git.cloud.example.com.evil.example.com/x.git",
        "https://evil-git.cloud.example.com/x.git",
        "https://cloud.example.com/x.git",
        "https://GIT.cloud.example.com/x.git",
        "https://git.cloud.example.com:443/x.git",
        "https://git.cloud.example.com:8443/x.git",
        "https://git.cloud.example.com./x.git",
    ] {
        let world = World::new();
        connected_with(&world, &list_with(remote));
        put_git(&world);
        let runner = cloning_git();
        app_with_helper(&world, runner.clone())
            .cloud_fetch("Muster Bau", Target::Folder(target(&world)), quiet())
            .unwrap();
        let clone = runner.commands.lock().unwrap()[0].clone();
        assert_eq!(
            clone.args,
            [
                "clone".to_string(),
                "--".into(),
                remote.into(),
                target(&world).display().to_string()
            ]
        );
        assert_eq!(
            clone.env,
            [("GIT_TERMINAL_PROMPT".to_string(), "0".to_string())]
        );
    }
}

#[test]
fn without_the_program_for_the_token_nothing_is_cloned() {
    let world = World::new();
    connected_with(&world, &list_with(OWN));
    put_git(&world);
    let runner = cloning_git();
    let gone = world.dir.path().join("weg").join("w3d");
    let odd = world.dir.path().join("zwei\nzeilen");
    // Windows has no such names at all.
    if !cfg!(windows) {
        std::fs::write(&odd, "fake").unwrap();
    }
    let app = || world.app_with(runner.clone());
    for app in [
        app(),
        app().with_git_helper(gone),
        app().with_git_helper(odd),
        app().with_git_helper(PathBuf::from("w3d")),
    ] {
        let error = app
            .cloud_fetch("Muster Bau", Target::Folder(target(&world)), quiet())
            .unwrap_err()
            .to_string();
        assert!(error.contains("Programm w3d"), "{error}");
        assert!(!error.contains('\n'), "{error}");
    }
    assert!(runner.commands.lock().unwrap().is_empty());
    assert!(!target(&world).exists());
}

/// The sentence for a clone from the own cloud where git printed `stderr`.
fn own_failing(stderr: &str) -> String {
    let world = World::new();
    connected_with(&world, &list_with(OWN));
    put_git(&world);
    // The folder in the first line must not decide which sentence it is.
    let printed = format!("Cloning into '/work/it' not found, returned error: 404'...\n{stderr}");
    let runner = FnRunner::new(move |command| {
        std::fs::create_dir_all(target_of(command).join(".git")).unwrap();
        Ok(failed(&printed))
    });
    let error = app_with_helper(&world, runner)
        .cloud_fetch("Muster Bau", Target::Folder(target(&world)), quiet())
        .unwrap_err();
    assert!(!target(&world).exists(), "the half clone is gone");
    error.to_string()
}

#[test]
fn a_failed_clone_from_the_cloud_says_what_to_do_there() {
    let access = format!("fatal: unable to access '{OWN}/': ");
    let status = |code: u16| format!("{access}The requested URL returned error: {code}\n");
    for (stderr, says) in [
        (
            format!("fatal: Authentication failed for '{OWN}/'\n"),
            "w3d cloud connect https://cloud.example.com",
        ),
        (format!("fatal: repository '{OWN}/' not found\n"), "keinen Zugang"),
        (status(403), "keinen Zugang"),
        (status(429), "ausgelastet"),
        (status(503), "ausgelastet"),
        (
            "error: RPC failed; HTTP 503 curl 22 The requested URL returned error: 503\nfatal: expected 'packfile'\n".into(),
            "ausgelastet",
        ),
        (status(302), "andere Adresse"),
        (status(307), "andere Adresse"),
        (status(502), "nicht erreichbar"),
        (
            format!("{access}Could not resolve host: git.cloud.example.com\n"),
            "nicht erreichbar",
        ),
        (
            "error: RPC failed; curl 56 Recv failure\nfatal: early EOF\n".into(),
            "nicht erreichbar",
        ),
        (
            "/x/w3d: No such file or directory\nfatal: could not read Username for 'https://git.cloud.example.com': terminal prompts disabled\n".into(),
            "neueste Version",
        ),
        (
            "remote: <html>Text des Servers</html>\nfatal: protocol error: bad line length character: <htm\n".into(),
            "nicht holen",
        ),
    ] {
        let error = own_failing(&stderr);
        assert!(error.contains(says), "{stderr}\n{error}");
        assert!(error.contains("«Muster Bau»"), "{error}");
        // Not the sentence for foreign servers, and no line of git or a server.
        assert!(!error.contains("mit git an"), "{error}");
        assert!(!error.contains("credential.username"), "{error}");
        assert!(!error.contains("fatal") && !error.contains("htm"), "{error}");
    }
}

/// The sentence the helper really says reaches the person, not «told us to
/// quit». The helper runs here against the same world.
#[test]
fn what_the_helper_says_is_the_sentence_of_the_failed_clone() {
    let world = World::new();
    connected_with(&world, &list_with(OWN));
    let refused = reply(401, r#"{"error":"refused"}"#);
    world.http.post(&format!("{HUB}/api/auth/refresh"), refused);
    let input = "protocol=https\nhost=git.cloud.example.com\n\n";
    let said = world
        .app()
        .git_credential("get", Some(HUB), &mut input.as_bytes())
        .stderr;
    let error = own_failing(&format!(
        "{said}fatal: credential helper '!x' told us to quit\n"
    ));
    assert!(error.contains(said.trim_end()), "{error}");
    assert!(
        error.starts_with("«Muster Bau» ist nicht geholt."),
        "{error}"
    );
}

// The address the cloud accepts commits from (`commit_address` of `/api/me`).

/// Fetches from the own cloud where `/api/me` answers `me`: the settings
/// `user.…` of the clone, and the notes for the person.
fn identity_from(me: Reply) -> (Vec<String>, Vec<String>) {
    identity_beside(me, &[])
}

/// The same, where these settings stand in the config of the clone already.
fn identity_beside(me: Reply, settings: &'static [(&str, &str)]) -> (Vec<String>, Vec<String>) {
    let world = World::new();
    connected_with(&world, &list_with(OWN));
    world.http.get(&format!("{HUB}/api/me"), me);
    put_git(&world);
    let runner = cloning_git_with(settings);
    let app = app_with_helper(&world, runner.clone());
    app.cloud_fetch("Muster Bau", Target::Folder(target(&world)), quiet())
        .unwrap();
    let file = target(&world).join(".git").join("config");
    let mut user = Vec::new();
    for command in runner.commands.lock().unwrap().iter().skip(1) {
        // Always this one file, whatever GIT_DIR says; the value after `--`.
        assert_eq!(command.args[..2], ["config", "--file"]);
        assert_eq!(command.args[2], file.display().to_string());
        match &command.args[3..] {
            [dashes, key, value] if dashes == "--" => user.push(format!("{key}={value}")),
            [includes, get, _] => assert_eq!([includes, get], ["--includes", "--get"]),
            other => panic!("{other:?}"),
        }
    }
    let notes = app.take_notes().into_iter().map(|h| h.message).collect();
    assert!(app.take_notes().is_empty(), "each note is said once");
    (user, notes)
}

fn me_with(address: &str, name: &str) -> Reply {
    let me = serde_json::json!({
        "name": name, "email": "anna@example.com", "commit_address": address
    });
    reply(200, me.to_string())
}

#[test]
fn a_clone_from_the_cloud_commits_with_the_address_the_cloud_names() {
    let (user, notes) = identity_from(me_with(
        "prs_01.a-b@git.cloud.example.com",
        "Anna Müller = Chefin",
    ));
    assert_eq!(
        user,
        [
            "user.name=Anna Müller = Chefin",
            "user.email=prs_01.a-b@git.cloud.example.com"
        ]
    );
    assert_eq!(notes, Vec::<String>::new());
}

#[test]
fn what_the_config_of_the_clone_says_already_stays() {
    let address = "anna@git.cloud.example.com";
    let beside = |settings| identity_beside(me_with(address, "Anna"), settings);

    let (user, notes) = beside(&[("user.name", "Eigene Anna")]);
    assert_eq!(user, [format!("user.email={address}")]);
    assert!(notes.is_empty(), "{notes:?}");

    // The address of the cloud in capitals is the same one to the cloud.
    let (user, notes) = beside(&[
        ("user.name", "Eigene Anna"),
        ("user.email", "ANNA@git.cloud.example.com"),
    ]);
    assert_eq!(user, Vec::<String>::new());
    assert!(notes.is_empty(), "{notes:?}");

    // Another address stays too, and the person learns what that means.
    let (user, notes) = beside(&[("user.email", "anna@example.com")]);
    assert_eq!(user, ["user.name=Anna"]);
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0].contains("anna@example.com") && notes[0].contains(address),
        "{notes:?}"
    );
}

#[test]
fn a_name_becomes_one_plain_line_or_the_name_of_the_account() {
    let name = |raw: &str| {
        let (user, _) = identity_from(me_with("anna@git.cloud.example.com", raw));
        user[0].clone()
    };
    assert_eq!(
        name(" Anna\n[core]\u{1b}\u{202e} Muster "),
        "user.name=Anna [core] Muster"
    );
    assert_eq!(name("\n \t"), "user.name=anna");
    let without = reply(200, r#"{"commit_address":"anna@git.cloud.example.com"}"#);
    assert_eq!(identity_from(without).0[0], "user.name=anna");
}

#[test]
fn without_a_proper_address_the_icm_comes_all_the_same_and_a_sentence_says_what_does_not_work() {
    let odd = [
        "",
        "anna@example.com",
        "anna@cloud.example.com",
        "anna@git.cloud.example.com.evil.example.com",
        "anna@evil-git.cloud.example.com",
        "anna@GIT.cloud.example.com",
        "anna@x@git.cloud.example.com",
        "@git.cloud.example.com",
        "Anna@git.cloud.example.com",
        "-anna@git.cloud.example.com",
        ".anna@git.cloud.example.com",
        "an na@git.cloud.example.com",
        "anna\n@git.cloud.example.com",
        "änna@git.cloud.example.com",
        "anna@git.cloud.example.com\n",
    ];
    let mut answers: Vec<Reply> = odd.iter().map(|a| me_with(a, "Anna")).collect();
    answers.push(reply(200, r#"{"name":"Anna","email":"anna@example.com"}"#));
    answers.push(reply(200, r#"{"commit_address":7}"#));
    answers.push(reply(500, "kaputt"));
    answers.push(Reply::Offline);
    for me in answers {
        let (user, notes) = identity_from(me);
        assert_eq!(user, Vec::<String>::new());
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].contains("«Muster Bau»") && notes[0].contains("git push"),
            "{notes:?}"
        );
    }
}

#[test]
fn for_an_icm_elsewhere_the_cloud_is_not_asked_for_an_address() {
    let world = World::new();
    connected_with(&world, &list_with(REMOTE));
    world.http.get(
        &format!("{HUB}/api/me"),
        me_with("anna@git.cloud.example.com", "Anna"),
    );
    put_git(&world);
    let runner = cloning_git();
    let app = app_with_helper(&world, runner.clone());
    app.cloud_fetch("Muster Bau", Target::Folder(target(&world)), quiet())
        .unwrap();
    assert_eq!(world.http.count(&format!("{HUB}/api/me")), 0);
    let commands = runner.commands.lock().unwrap().clone();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].args.len(), 4);
    assert!(app.take_notes().is_empty());
}
