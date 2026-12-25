//! `cloud_fetch` and everyday git against a cloud on this machine, over HTTPS
//! and with a real git: it starts the helper as a process of its own, sends the
//! token, and nothing keeps it. Nothing leaves this machine: git goes through
//! a proxy that knows only the git host of the cloud.
#![cfg(unix)]
mod common;

use common::cloud::*;
use common::git::Git;
use common::*;
use std::path::{Path, PathBuf};
use std::process::Output;
use w3d_core::cloud::{ACCOUNT, SERVICE};
use w3d_core::fetch::{FetchOptions, Target};
use w3d_core::ports::{Secret, Secrets};
use w3d_core::App;

const REPO: &str = "icm_0123456789abcdefghij.git";
const KEY: &str = "credential.https://git.cloud.example.com.helper";

struct Setup {
    world: World,
    git: Git,
    cloud: Cloud,
    program: PathBuf,
    clone: PathBuf,
    /// The bare repo of the ICM in the cloud.
    repo: PathBuf,
    keychain: FileSecrets,
}

/// The helper as cargo builds it beside the tests.
fn built_child() -> PathBuf {
    let deps = std::env::current_exe().unwrap();
    let target = deps.parent().unwrap().parent().unwrap();
    let child = target.join("examples").join("credential_child");
    assert!(
        child.is_file(),
        "{} is missing, build it with: cargo build -p w3d-core --examples",
        child.display()
    );
    child
}

fn setup() -> Setup {
    let world = World::new();
    let dir = world.dir.path().to_path_buf();
    let mut git = Git::new(&dir);
    let repo = dir.join("server").join(REPO);
    git.icm_repo(&repo);

    world.connect(HUB, "refresh-0");
    let keychain = FileSecrets(dir.join("keychain.json"));
    let stored = world.secrets.value(SERVICE, ACCOUNT).unwrap();
    keychain
        .set(SERVICE, ACCOUNT, &Secret::new(stored))
        .unwrap();
    let list = format!(
        r#"{{"data":[{{"id":"icm_1","type":"icm","attributes":{{"name":"Müller & Söhne","remote_url":"https://{GIT_HOST}/{REPO}"}}}}]}}"#
    );
    world.http.get(&format!("{HUB}/api/icms"), reply(200, list));
    let me = format!(r#"{{"name":"Anna Müller","commit_address":"prs_1@{GIT_HOST}"}}"#);
    world.http.get(&format!("{HUB}/api/me"), reply(200, me));

    let hub = RotatingHub::new(HUB, "refresh-0", world.http.clone());
    let cloud = Cloud::start(hub, &git, repo.parent().unwrap(), &dir.join("tls"));
    git.vars = vec![
        (
            "https_proxy".into(),
            format!("http://127.0.0.1:{}", cloud.proxy_port),
        ),
        ("GIT_SSL_CAINFO".into(), cloud.ca.display().to_string()),
    ];

    let program = dir.join("Programme für's Büro").join("w3d");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::copy(built_child(), &program).unwrap();
    std::fs::write(
        sidecar(&program, "test"),
        format!(
            "{}\n{}\n{}\n",
            world.env.home.display(),
            keychain.0.display(),
            cloud.hub_port
        ),
    )
    .unwrap();

    // The person's own settings: a helper that writes down what git tells it,
    // and another user name for every server.
    let spy = git.home.join("store");
    std::fs::write(&spy, "#!/bin/sh\n{ echo \"$1\"; cat; } >> \"$0.said\"\n").unwrap();
    make_executable(&spy);
    std::fs::write(
        git.global_config(),
        format!(
            "[credential]\n\thelper = \"!'{}'\"\n\tusername = anna\n",
            spy.display()
        ),
    )
    .unwrap();
    world
        .env
        .path
        .lock()
        .unwrap()
        .push(git.program.parent().unwrap().to_path_buf());
    let clone = dir.join("Meine Büros").join("Müller's & Söhne");
    Setup {
        world,
        git,
        cloud,
        program,
        clone,
        repo,
        keychain,
    }
}

impl Setup {
    fn app(&self) -> App {
        App::new(
            Box::new(self.world.env.clone()),
            Box::new(ToHub {
                port: self.cloud.hub_port,
            }),
            Box::new(self.git.clone()),
            Box::new(self.keychain.clone()),
        )
        .with_git_helper(self.program.clone())
    }

    fn fetch(&self) -> Result<(), String> {
        self.app()
            .cloud_fetch(
                "Müller & Söhne",
                Target::Folder(self.clone.clone()),
                FetchOptions::default(),
            )
            .map(|_| ())
            .map_err(|e| {
                // Only shown when the test fails: what git itself said.
                let said = self.git.said.lock().unwrap();
                println!("{}", String::from_utf8_lossy(&said));
                e.to_string()
            })
    }

    fn change(&self, file: &str) {
        std::fs::write(self.clone.join(file), "neu\n").unwrap();
        self.git.ok(&self.clone, &["add", file]);
        self.git
            .ok(&self.clone, &["commit", "-q", "-m", "Etwas Neues"]);
    }

    /// Someone else changes the ICM, past the cloud.
    fn change_on_the_server(&self, file: &str) {
        let work = self.repo.with_extension("work");
        let repo = self.repo.to_str().unwrap();
        self.git.ok(&work, &["pull", "-q", repo, "main"]);
        std::fs::write(work.join(file), "von anderswo\n").unwrap();
        self.git.ok(&work, &["add", file]);
        self.git.commit(&work, "Von anderswo");
        self.git.ok(&work, &["push", "-q", repo, "main"]);
    }

    /// Someone else brings a manifest into the ICM or takes it away.
    fn manifest_on_the_server(&self, text: Option<&str>) {
        let work = self.repo.with_extension("work");
        let repo = self.repo.to_str().unwrap();
        self.git.ok(&work, &["pull", "-q", repo, "main"]);
        match text {
            Some(text) => {
                std::fs::write(work.join("icm.toml"), text).unwrap();
                self.git.ok(&work, &["add", "icm.toml"]);
            }
            None => {
                self.git.ok(&work, &["rm", "-q", "icm.toml"]);
            }
        }
        // Something stays in the ICM without the manifest too.
        std::fs::write(work.join("README.md"), "Muster\n").unwrap();
        self.git.ok(&work, &["add", "README.md"]);
        self.git.commit(&work, "Manifest");
        self.git.ok(&work, &["push", "-q", repo, "main"]);
    }

    fn head_on_the_server(&self) -> String {
        self.git
            .ok(&self.repo, &["log", "-1", "--format=%s|%ae|%ce", "main"])
    }

    /// The person allows git to follow every redirect, of every server.
    fn follow_all_redirects(&self) {
        let mut global = std::fs::read_to_string(self.git.global_config()).unwrap();
        global.push_str("[http]\n\tfollowRedirects = true\n");
        std::fs::write(self.git.global_config(), global).unwrap();
    }

    /// git wanted to reach the git host of the cloud and nothing else, and told
    /// the helper of the person nothing.
    fn assert_only_the_cloud_was_asked(&self) {
        let asked_for = self.cloud.asked_for.lock().unwrap().clone();
        let own = format!("CONNECT {GIT_HOST}:443 HTTP/1.1");
        assert!(!asked_for.is_empty());
        assert!(asked_for.iter().all(|a| *a == own), "{asked_for:?}");
        assert!(
            !self.git.home.join("store.said").exists(),
            "the helper of the person was told something"
        );
    }

    /// No token the Hub ever gave out, raw or as git sends it, in any file of
    /// the clone and of the home, or in anything git printed.
    fn assert_no_token_anywhere(&self) {
        let mut places = vec![(
            PathBuf::from("output"),
            self.git.said.lock().unwrap().clone(),
        )];
        for folder in [&self.clone, &self.git.home, &self.world.env.home] {
            files_under(folder, &mut places);
        }
        assert!(places.len() > 10, "there is something to search");
        let tokens = self.cloud.tokens();
        assert!(!tokens.is_empty());
        for token in tokens {
            for wanted in [token.clone(), base64(format!("w3d:{token}").as_bytes())] {
                for (place, text) in &places {
                    let found = text.windows(wanted.len()).any(|w| w == wanted.as_bytes());
                    assert!(!found, "{wanted} in {}", place.display());
                }
            }
        }
    }
}

fn files_under(folder: &Path, places: &mut Vec<(PathBuf, Vec<u8>)>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_under(&path, places);
        } else {
            places.push((path.clone(), std::fs::read(&path).unwrap()));
        }
    }
}

fn text(out: &Output) -> String {
    String::from_utf8_lossy(&[&out.stdout[..], &out.stderr[..]].concat()).into_owned()
}

/// The ICMs of the cloud and of the template have none today.
#[test]
fn an_icm_without_a_manifest_is_fetched_and_a_pull_brings_its_tools() {
    let setup = setup();
    setup.manifest_on_the_server(None);
    setup.fetch().unwrap();
    assert!(setup.clone.join("README.md").is_file());
    let app = setup.app();
    let status = app.status().unwrap();
    assert_eq!(status.icm.name, "Müller's & Söhne");
    assert_eq!(status.icm.manifest, None);
    assert!(status.tools.is_empty());

    // Every version is named, so the status asks no server for one.
    setup.manifest_on_the_server(Some(SPEC_EXAMPLE));
    setup.git.ok(&setup.clone, &["pull", "-q"]);
    let status = app.status().unwrap();
    assert_eq!(status.icm.name, "Muster Bau");
    assert_eq!(status.tools.len(), 3);

    setup.manifest_on_the_server(None);
    setup.git.ok(&setup.clone, &["pull", "-q"]);
    assert_eq!(app.status().unwrap().icm.manifest, None);
}

#[test]
fn clone_commit_push_and_pull_work_with_the_token_and_nothing_keeps_it() {
    let setup = setup();
    setup.fetch().unwrap();
    assert!(setup.clone.join("icm.toml").is_file());

    setup.change("brief.md");
    setup.git.ok(&setup.clone, &["push", "-q"]);
    let address = format!("prs_1@{GIT_HOST}");
    assert_eq!(
        setup.head_on_the_server(),
        format!("Etwas Neues|{address}|{address}\n")
    );

    setup.change_on_the_server("von-dort.md");
    assert!(!setup.clone.join("von-dort.md").exists());
    setup.git.ok(&setup.clone, &["pull", "-q"]);
    assert!(setup.clone.join("von-dort.md").is_file());

    // The user of the cloud and a token of its own for each of the three calls.
    let signed_in = setup.cloud.signed_in.lock().unwrap().clone();
    assert!(signed_in.iter().all(|(user, _, ok)| user == "w3d" && *ok));
    let mut used: Vec<_> = signed_in.iter().map(|(_, token, _)| token).collect();
    used.dedup();
    assert_eq!(used.len(), 3, "{used:?}");
    // The connection of this machine goes on.
    let kept = std::fs::read_to_string(&setup.keychain.0).unwrap();
    assert!(kept.contains(&format!("\"{}\"", setup.cloud.hub.current())));

    setup.assert_only_the_cloud_was_asked();
    setup.assert_no_token_anywhere();
}

#[test]
fn a_token_that_no_longer_counts_is_refused_and_git_asks_nobody_else() {
    let setup = setup();
    setup.fetch().unwrap();
    let old = setup.cloud.tokens()[0].clone();
    // A new one makes the old one worthless.
    setup.git.ok(&setup.clone, &["ls-remote"]);
    let before = setup.cloud.signed_in.lock().unwrap().len();
    for token in [old.as_str(), "made-up"] {
        let says = format!("{KEY}=!printf 'username=w3d\\npassword={token}\\n' #");
        let reset = format!("{KEY}=");
        let out = setup
            .git
            .run(&setup.clone, &["-c", &reset, "-c", &says, "ls-remote"]);
        assert!(!out.status.success());
        assert!(
            text(&out).contains("Authentication failed"),
            "{}",
            text(&out)
        );
    }
    let seen = setup.cloud.signed_in.lock().unwrap()[before..].to_vec();
    assert_eq!(
        seen,
        [
            ("w3d".to_string(), old, false),
            ("w3d".into(), "made-up".into(), false)
        ]
    );
    // The helper of the clone makes a new one and goes on.
    setup.git.ok(&setup.clone, &["ls-remote"]);
}

#[test]
fn a_push_without_write_access_shows_the_sentence_of_the_cloud() {
    let setup = setup();
    setup.fetch().unwrap();
    setup.change("brief.md");
    setup.cloud.allow(Access::Read);
    let out = setup.git.run(&setup.clone, &["push"]);
    assert!(!out.status.success());
    let said = text(&out);
    assert!(said.contains(&format!("remote: {READ_ONLY}")), "{said}");
    assert!(setup.head_on_the_server().starts_with("Anfang|"));
    setup.git.ok(&setup.clone, &["pull", "-q"]);
    setup.assert_no_token_anywhere();
}

/// What git really prints for each answer leads to the right sentence.
#[test]
fn a_fetch_that_fails_says_why_and_leaves_nothing_behind() {
    let connect = "w3d cloud connect https://cloud.example.com";
    let mut setup = setup();
    for (access, says) in [
        (Access::None, "keinen Zugang"),
        (Access::Fails(401), connect),
        (Access::Fails(403), "keinen Zugang"),
        (Access::Fails(404), "keinen Zugang"),
        (Access::Fails(429), "ausgelastet"),
        (Access::Fails(503), "ausgelastet"),
        (Access::Fails(500), "nicht erreichbar"),
        (Access::Fails(502), "nicht erreichbar"),
    ] {
        setup.cloud.allow(access);
        let error = setup.fetch().unwrap_err();
        assert!(error.contains(says), "{says}: {error}");
        assert!(error.contains("«Müller & Söhne»"), "{error}");
        assert!(!setup.clone.exists());
    }
    setup.cloud.allow(Access::Write);

    // Nobody answers there.
    let vars = setup.git.vars.clone();
    setup.git.vars[0].1 = "http://127.0.0.1:1".into();
    let error = setup.fetch().unwrap_err();
    assert!(error.contains("nicht erreichbar"), "{error}");
    setup.git.vars = vars;

    // The program for the token gives none: what the fetch says then.
    std::fs::write(&setup.program, "#!/bin/sh\nexit 2\n").unwrap();
    let error = setup.fetch().unwrap_err();
    assert!(error.contains("neueste Version"), "{error}");
    assert!(!setup.clone.exists());
    assert!(!setup.git.home.join("store.said").exists());
}

/// Where a redirect of the git host may lead: another host, and the same one on
/// another port.
const ELSEWHERE: [&str; 2] = [
    "https://git.example.com",
    "https://git.cloud.example.com:8443",
];

#[test]
fn a_clone_follows_no_redirect_of_the_git_host() {
    let setup = setup();
    // Once with what git does by itself, once with what the person allowed.
    for all_allowed in [false, true] {
        if all_allowed {
            setup.follow_all_redirects();
        }
        for to in ELSEWHERE {
            setup.cloud.allow(Access::Redirects(to));
            let error = setup.fetch().unwrap_err();
            assert!(error.contains("andere Adresse"), "{to}: {error}");
            assert!(error.contains("«Müller & Söhne»"), "{error}");
            assert!(!setup.clone.exists());
        }
    }
    setup.assert_only_the_cloud_was_asked();
    // Nobody asked for a sign-in, so git sent no token either.
    assert!(setup.cloud.signed_in.lock().unwrap().is_empty());
}

#[test]
fn a_push_from_the_clone_follows_no_redirect_of_the_git_host() {
    let setup = setup();
    setup.fetch().unwrap();
    setup.change("brief.md");
    let given = setup.cloud.tokens().len();
    for all_allowed in [false, true] {
        if all_allowed {
            setup.follow_all_redirects();
        }
        for to in ELSEWHERE {
            setup.cloud.allow(Access::Redirects(to));
            let out = setup.git.run(&setup.clone, &["push"]);
            assert!(!out.status.success(), "{to}");
            let said = text(&out);
            assert!(said.contains("returned error: 302"), "{to}: {said}");
        }
    }
    setup.assert_only_the_cloud_was_asked();
    assert_eq!(setup.cloud.tokens().len(), given, "no token for it");
    assert!(setup.head_on_the_server().starts_with("Anfang|"));

    // The change is still there and goes to the cloud once it answers itself.
    setup.cloud.allow(Access::Write);
    setup.git.ok(&setup.clone, &["push", "-q"]);
    assert!(setup.head_on_the_server().starts_with("Etwas Neues|"));
    setup.assert_no_token_anywhere();
}

#[test]
fn a_revoked_device_and_a_forgotten_connection_end_the_access() {
    let setup = setup();
    setup.fetch().unwrap();
    setup.cloud.hub.state.lock().unwrap().revoked = true;
    let given = setup.cloud.tokens().len();
    for says in ["getrennt", "nicht mit https://cloud.example.com verbunden"] {
        let out = setup.git.run(&setup.clone, &["pull"]);
        assert!(!out.status.success());
        let said = text(&out);
        assert!(said.contains(says), "{said}");
        assert!(said.contains("told us to quit"), "{said}");
    }
    assert!(!setup.keychain.0.exists());
    assert_eq!(setup.cloud.tokens().len(), given);
    assert!(!setup.git.home.join("store.said").exists());
    assert!(setup.clone.join("icm.toml").is_file(), "the files stay");
}

/// The lock between processes of their own, not only threads.
#[test]
fn helpers_at_the_same_time_leave_the_token_that_counts_in_the_keychain() {
    let setup = setup();
    setup.fetch().unwrap();
    let ask = format!("protocol=https\nhost={GIT_HOST}\n\n");
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                let out = setup.git.feed(&setup.clone, &["credential", "fill"], &ask);
                assert!(out.status.success(), "{}", text(&out));
            });
        }
    });
    let kept = std::fs::read_to_string(&setup.keychain.0).unwrap();
    assert!(kept.contains(&format!("\"{}\"", setup.cloud.hub.current())));
    setup.git.ok(&setup.clone, &["pull", "-q"]);
}

/// With the traces people turn on to find a fault, git blacks the token out.
#[test]
fn the_traces_of_git_do_not_show_the_token() {
    let mut setup = setup();
    for name in ["GIT_TRACE", "GIT_CURL_VERBOSE"] {
        setup.git.vars.push((name.into(), "1".into()));
    }
    setup.fetch().unwrap();
    setup.change("brief.md");
    for args in [&["push"][..], &["pull"]] {
        setup.git.ok(&setup.clone, args);
    }
    let said = String::from_utf8_lossy(&setup.git.said.lock().unwrap()).into_owned();
    let headers: Vec<&str> = said
        .lines()
        .filter(|l| l.to_lowercase().contains("authorization"))
        .collect();
    assert!(!headers.is_empty(), "git showed its requests");
    for line in &headers {
        assert!(line.ends_with("Authorization: Basic <redacted>"), "{line}");
    }
    println!("{}", headers[0]);
    setup.assert_no_token_anywhere();
}
