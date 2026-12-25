//! What `cloud_fetch` writes into a clone, read back and used by a real git.
//! The address of the cloud leads to a folder here (`url.….insteadOf` in the
//! config of the test), so nothing goes over the network.
#![cfg(unix)]
mod common;

use common::git::Git;
use common::*;
use std::path::{Path, PathBuf};
use w3d_core::fetch::{FetchOptions, Target};
use w3d_core::App;

const HUB: &str = "https://cloud.example.com";
const ICM: &str = "icm_0123456789abcdefghij.git";
const KEY: &str = "credential.https://git.cloud.example.com.helper";
/// A name with signs a config file reads as its own.
const NAME: &str = r##"Anna "Ä" #1; \ Müller"##;
/// What git asks a helper for.
const OWN: &str = "protocol=https\nhost=git.cloud.example.com\n\n";
const FOREIGN: &str = "protocol=https\nhost=git.example.com\n\n";

struct Setup {
    world: World,
    git: Git,
    program: PathBuf,
    clone: PathBuf,
}

/// A program that notes its arguments and what it reads, and answers `says`
/// to `get`.
fn helper(path: &Path, says: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        path,
        format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$0.args\"\ncat >> \"$0.read\"\nfor last; do :; done\n[ \"$last\" = get ] && printf '{says}'\nexit 0\n"),
    )
    .unwrap();
    make_executable(path);
}

fn noted(program: &Path, what: &str) -> String {
    std::fs::read_to_string(sidecar(program, what)).unwrap_or_default()
}

/// Everything here has names git, sh or a config file could trip over.
fn setup(says: &str) -> Setup {
    let world = World::new();
    let dir = world.dir.path().to_path_buf();
    let git = Git::new(&dir);
    git.icm_repo(&dir.join("server").join(ICM));
    let program = dir.join("Programme für's \"Büro\" $HOME").join("w3d");
    helper(&program, says);
    let spy = dir.join("spy").join("keychain");
    helper(&spy, "username=anna\\npassword=eigenes\\n");
    // Set only now: the global config of the person, with their own helper.
    std::fs::write(
        git.global_config(),
        format!(
            "[credential]\n\thelper = {}\n\tusername = anna\n[url \"file://{}/\"]\n\tinsteadOf = https://git.cloud.example.com/\n",
            spy.display(),
            dir.join("server").display()
        ),
    )
    .unwrap();
    let clone = dir.join("Meine Büros").join("Müller's & Söhne");
    Setup {
        world,
        git,
        program,
        clone,
    }
}

impl Setup {
    fn app(&self) -> App {
        self.world.connect(HUB, "refresh-0");
        let list = format!(
            r#"{{"data":[{{"id":"icm_1","type":"icm","attributes":{{"name":"Müller's & Söhne","remote_url":"https://git.cloud.example.com/{ICM}"}}}}]}}"#
        );
        self.world
            .http
            .get(&format!("{HUB}/api/icms"), reply(200, list));
        let me = serde_json::json!({
            "name": NAME,
            "email": "anna@example.com",
            "commit_address": "prs_1@git.cloud.example.com",
        });
        self.world
            .http
            .get(&format!("{HUB}/api/me"), reply(200, me.to_string()));
        self.world
            .env
            .path
            .lock()
            .unwrap()
            .push(self.git.program.parent().unwrap().to_path_buf());
        App::new(
            Box::new(self.world.env.clone()),
            Box::new(RotatingHub::new(HUB, "refresh-0", self.world.http.clone())),
            Box::new(self.git.clone()),
            Box::new(self.world.secrets.clone()),
        )
        .with_git_helper(self.program.clone())
    }

    fn fetch(&self) {
        self.app()
            .cloud_fetch(
                "Müller's & Söhne",
                Target::Folder(self.clone.clone()),
                FetchOptions::default(),
            )
            .unwrap();
    }

    fn spy(&self) -> PathBuf {
        self.world.dir.path().join("spy").join("keychain")
    }
}

#[test]
fn both_lines_stand_in_the_config_of_the_clone_in_this_order_and_nowhere_else() {
    let setup = setup("");
    let global = std::fs::read(setup.git.global_config()).unwrap();
    setup.fetch();
    let shown = setup.git.ok(
        &setup.clone,
        &["config", "--file", ".git/config", "--get-all", KEY],
    );
    let program = setup.program.display().to_string().replace('\'', r"'\''");
    assert_eq!(
        shown,
        format!("\n!'{program}' cloud git-credential --cloud '{HUB}'\n")
    );
    assert_eq!(std::fs::read(setup.git.global_config()).unwrap(), global);
    assert_eq!(
        std::fs::read_dir(&setup.git.home).unwrap().count(),
        1,
        "nothing else in the home"
    );
}

#[test]
fn git_asks_the_helper_of_the_clone_and_no_helper_of_the_system() {
    let setup = setup("username=w3d\\npassword=token-1\\n");
    setup.fetch();
    let filled = setup.git.feed(&setup.clone, &["credential", "fill"], OWN);
    let filled = String::from_utf8(filled.stdout).unwrap();
    assert!(filled.contains("password=token-1"), "{filled}");
    // The person set another name for every server; here it does not count.
    assert!(noted(&setup.program, "read").contains("username=w3d\n"));
    assert!(filled.contains("username=w3d\n"), "{filled}");
    assert_eq!(
        noted(&setup.program, "args"),
        format!("cloud git-credential --cloud {HUB} get\n")
    );
    // git tells every helper what worked; the one of the system never hears it.
    setup
        .git
        .feed(&setup.clone, &["credential", "approve"], &filled);
    assert!(noted(&setup.program, "args").ends_with(" store\n"));
    assert_eq!(noted(&setup.spy(), "args"), "");
    assert_eq!(noted(&setup.spy(), "read"), "");

    // For another server the clone changes nothing.
    let foreign = setup
        .git
        .feed(&setup.clone, &["credential", "fill"], FOREIGN);
    let foreign = String::from_utf8(foreign.stdout).unwrap();
    assert!(foreign.contains("password=eigenes"), "{foreign}");
    assert_eq!(noted(&setup.spy(), "args"), "get\n");
    assert_eq!(noted(&setup.program, "args").lines().count(), 2);
}

#[test]
fn a_commit_in_the_clone_carries_the_address_of_the_cloud() {
    let setup = setup("");
    let global = std::fs::read(setup.git.global_config()).unwrap();
    setup.fetch();
    std::fs::write(setup.clone.join("neu.md"), "neu").unwrap();
    setup.git.ok(&setup.clone, &["add", "neu.md"]);
    setup.git.ok(&setup.clone, &["commit", "-q", "-m", "Neu"]);
    let who = setup
        .git
        .ok(&setup.clone, &["log", "-1", "--format=%an|%ae|%cn|%ce"]);
    let address = "prs_1@git.cloud.example.com";
    assert_eq!(who, format!("{NAME}|{address}|{NAME}|{address}\n"));
    assert_eq!(std::fs::read(setup.git.global_config()).unwrap(), global);
}

/// A template of the person puts a config into every new clone.
#[test]
fn a_name_and_an_address_from_a_git_template_stay() {
    let setup = setup("");
    let template = setup.world.dir.path().join("template");
    std::fs::create_dir_all(&template).unwrap();
    // One stands in the file itself, one in a file it includes.
    std::fs::write(
        template.join("config"),
        format!(
            "[user]\n\tname = Eigene Anna\n[include]\n\tpath = {}\n",
            template.join("more").display()
        ),
    )
    .unwrap();
    std::fs::write(
        template.join("more"),
        "[user]\n\temail = anna@example.com\n",
    )
    .unwrap();
    let mut global = std::fs::read_to_string(setup.git.global_config()).unwrap();
    global.push_str(&format!(
        "[init]\n\ttemplateDir = {}\n[user]\n\tname = Global\n\temail = global@example.com\n",
        template.display()
    ));
    std::fs::write(setup.git.global_config(), global).unwrap();
    setup.fetch();
    let all = |key: &str| {
        setup.git.ok(
            &setup.clone,
            &[
                "config",
                "--file",
                ".git/config",
                "--includes",
                "--get-all",
                key,
            ],
        )
    };
    assert_eq!(all("user.name"), "Eigene Anna\n");
    assert_eq!(all("user.email"), "anna@example.com\n");
    // The helper is there all the same.
    assert_eq!(all(KEY).lines().count(), 2);
}

/// A name that looks like an option of git is still only a name.
#[test]
fn a_name_is_never_read_as_an_option() {
    let setup = setup("");
    let app = setup.app();
    let me = r#"{"name":"--unset-all","commit_address":"prs_1@git.cloud.example.com"}"#;
    setup
        .world
        .http
        .get(&format!("{HUB}/api/me"), reply(200, me));
    app.cloud_fetch(
        "icm_1",
        Target::Folder(setup.clone.clone()),
        FetchOptions::default(),
    )
    .unwrap();
    assert_eq!(
        setup.git.ok(&setup.clone, &["config", "user.name"]),
        "--unset-all\n"
    );
}

#[test]
fn told_to_quit_git_asks_nobody_else() {
    let setup = setup("quit=1\\n");
    setup.fetch();
    let out = setup.git.feed(&setup.clone, &["credential", "fill"], OWN);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(said.contains("told us to quit"), "{said}");
    assert_eq!(noted(&setup.spy(), "args"), "");
}
