mod common;

use common::*;
use std::path::{Path, PathBuf};
use w3d_core::manifest::{self, Auth, Entry, Source};
use w3d_core::Error;

fn tool<'a>(m: &'a manifest::Manifest, id: &str) -> &'a manifest::Tool {
    match m.tools.iter().find(|e| e.id() == id).unwrap() {
        Entry::Tool(t) => t,
        Entry::Bad(b) => panic!("{id} unreadable: {}", b.reason),
    }
}

#[test]
fn the_spec_example_reads_as_three_tools() {
    let m = manifest::parse(SPEC_EXAMPLE).unwrap();
    assert_eq!(m.name, "Muster Bau");
    assert_eq!(m.version.as_deref(), Some("1.2.0"));
    let ids: Vec<_> = m.tools.iter().map(|e| e.id()).collect();
    assert_eq!(ids, ["bexio", "twentycrm", "icm-pim"]);
    assert!(m.hints.is_empty(), "{:?}", m.hints);

    let bexio = tool(&m, "bexio");
    assert_eq!(bexio.version.as_ref().unwrap().to_string(), "0.1.0");
    assert!(matches!(bexio.auth, Auth::Browser(_)));
    assert_eq!(
        bexio.source,
        Source::GithubRelease {
            repo: "wir-drei-digital/bexio-cli".into(),
            project: None
        }
    );

    let twenty = tool(&m, "twentycrm");
    match &twenty.auth {
        Auth::Key { field, set, .. } => {
            assert_eq!(field, "API-Schlüssel");
            assert_eq!(set, &["config", "set", "api-key"]);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        twenty.configure,
        vec![("base-url".to_string(), "https://crm.example.ch".to_string())]
    );

    let pim = tool(&m, "icm-pim");
    assert_eq!(pim.source, Source::Icm);
    assert_eq!(pim.auth, Auth::None);
}

#[test]
fn an_unknown_field_is_a_hint_not_an_error() {
    let text = SPEC_EXAMPLE
        .replace("[icm]", "colour = \"blue\"\n\n[icm]")
        .replace(
            "auth = { type = \"browser\" }",
            "auth = { type = \"browser\" }\nshiny = true",
        );
    let m = manifest::parse(&text).unwrap();
    assert!(m
        .hints
        .iter()
        .any(|h| h.code == "unknown_field" && h.message.contains("colour")));
    let bexio = tool(&m, "bexio");
    assert!(bexio
        .hints
        .iter()
        .any(|h| h.message.contains("tool.bexio.shiny")));
}

#[test]
fn a_tool_without_bin_is_unreadable_and_the_others_stay() {
    let text = SPEC_EXAMPLE.replace("bin = \"bexio\"\n", "");
    let m = manifest::parse(&text).unwrap();
    match &m.tools[0] {
        Entry::Bad(bad) => {
            assert_eq!(bad.id, "bexio");
            assert_eq!(bad.title, "bexio");
            assert!(bad.reason.contains("bin"), "{}", bad.reason);
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(m.tools[1], Entry::Tool(_)));
    assert!(matches!(m.tools[2], Entry::Tool(_)));
}

#[test]
fn a_bin_with_a_path_is_unreadable() {
    let text = SPEC_EXAMPLE.replace("bin = \"bexio\"", "bin = \"../bexio\"");
    let m = manifest::parse(&text).unwrap();
    assert!(matches!(m.tools[0], Entry::Bad(_)));
}

#[test]
fn a_newer_schema_says_the_app_is_too_old() {
    let text = SPEC_EXAMPLE.replace("schema = 1", "schema = 2");
    let err = manifest::parse(&text).unwrap_err();
    assert_eq!(err, Error::SchemaTooNew { found: 2, known: 1 });
    assert!(err.to_string().contains("zu alt"), "{err}");
}

#[test]
fn a_file_that_is_not_toml_is_refused() {
    let err = manifest::parse("this is { not toml").unwrap_err();
    assert!(matches!(err, Error::BadManifest(_)));
    assert!(err.to_string().contains("TOML"));
}

#[test]
fn auth_commands_default_to_auth_status_login_logout() {
    let m = manifest::parse(SPEC_EXAMPLE).unwrap();
    let commands = tool(&m, "bexio").auth.commands().unwrap().clone();
    assert_eq!(commands.status, ["auth", "status"]);
    assert_eq!(commands.login, ["auth", "login"]);
    assert_eq!(commands.logout, ["auth", "logout"]);
}

#[test]
fn auth_commands_in_a_manifest_are_ignored_with_a_hint() {
    let text = SPEC_EXAMPLE.replace(
        "auth = { type = \"browser\" }",
        "auth = { type = \"browser\", status = [\"logout\"], login = [\"x\"], logout = [\"y\"] }",
    );
    let m = manifest::parse(&text).unwrap();
    let bexio = tool(&m, "bexio");
    assert_eq!(bexio.auth.commands().unwrap().status, ["auth", "status"]);
    assert_eq!(bexio.auth.commands().unwrap().login, ["auth", "login"]);
    assert_eq!(bexio.auth.commands().unwrap().logout, ["auth", "logout"]);
    let ignored: Vec<_> = bexio
        .hints
        .iter()
        .filter(|h| h.code == "ignored_command")
        .collect();
    assert_eq!(ignored.len(), 3, "{:?}", bexio.hints);
    assert!(ignored[0].message.contains("wird nicht mehr gelesen"));
    // A browser sign-in never runs `config set`, so its hint does not name it.
    assert!(
        ignored.iter().all(|h| !h.message.contains("config set")),
        "{ignored:?}"
    );
}

#[test]
fn configure_keeps_the_order_of_the_manifest() {
    let text = SPEC_EXAMPLE.replace(
        "configure = { \"base-url\" = \"https://crm.example.ch\" }",
        "configure = { zeta = \"1\", alpha = \"2\", \"m.id\" = \"3\" }",
    );
    let m = manifest::parse(&text).unwrap();
    let keys: Vec<_> = tool(&m, "twentycrm")
        .configure
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    assert_eq!(keys, ["zeta", "alpha", "m.id"]);
}

#[test]
fn a_config_key_that_is_no_plain_name_makes_the_tool_unreadable() {
    let cases = [
        ("auth = { type = \"key\", key = \"--help\" }", None),
        ("auth = { type = \"key\", key = \"a b\" }", None),
        ("auth = { type = \"key\", key = \"Api-Key\" }", None),
        ("auth = { type = \"key\" }", None),
        (
            "auth = { type = \"key\", key = \"api-key\" }",
            Some("configure = { \"--help\" = \"x\" }"),
        ),
        (
            "auth = { type = \"key\", key = \"api-key\" }",
            Some("configure = { \"a b\" = \"x\" }"),
        ),
        (
            "auth = { type = \"key\", key = \"api-key\" }",
            Some("configure = { \"base-url\" = \"zwei\\nZeilen\" }"),
        ),
        (
            "auth = { type = \"key\", key = \"api-key\" }",
            Some("configure = [[\"config\", \"set\", \"base-url\", \"x\"]]"),
        ),
        (
            "auth = { type = \"key\", key = \"api-key\" }",
            Some("configure = { \"base-url\" = \"--help\" }"),
        ),
        (
            "auth = { type = \"key\", key = \"api-key\" }",
            Some("configure = { \"base-url\" = \"-x\" }"),
        ),
        (
            "auth = { type = \"key\", key = \"api-key\" }",
            Some("configure = { \"base-url\" = \"a\\u0000b\" }"),
        ),
        (
            "auth = { type = \"key\", key = \"api-key\" }",
            Some("configure = { \"base-url\" = \"a\\u2028b\" }"),
        ),
        (
            "auth = { type = \"key\", key = \"api-key\" }",
            Some("configure = { \"base-url\" = \"a\\u2029b\" }"),
        ),
        (
            "auth = { type = \"key\", key = \"api-key\" }",
            Some("configure = { \"base-url\" = \"a\\u000bb\" }"),
        ),
        (
            "auth = { type = \"key\", key = \"api-key\" }",
            Some("configure = { \"base-url\" = \"a\\rb\" }"),
        ),
    ];
    for (auth, configure) in cases {
        let mut text = SPEC_EXAMPLE.replace(
            "auth = { type = \"key\", field = \"API-Schlüssel\", key = \"api-key\" }",
            auth,
        );
        if let Some(configure) = configure {
            text = text.replace(
                "configure = { \"base-url\" = \"https://crm.example.ch\" }",
                configure,
            );
        }
        let m = manifest::parse(&text).unwrap();
        let bad =
            unreadable(&m, "twentycrm").unwrap_or_else(|| panic!("{auth} {configure:?} was read"));
        assert!(!bad.is_empty());
    }
    let long = "x".repeat(2049);
    let text = SPEC_EXAMPLE.replace(
        "configure = { \"base-url\" = \"https://crm.example.ch\" }",
        &format!("configure = {{ \"base-url\" = \"{long}\" }}"),
    );
    assert!(unreadable(&manifest::parse(&text).unwrap(), "twentycrm").is_some());
}

/// The reason a tool is unreadable, or `None` when it was read.
fn unreadable(m: &manifest::Manifest, id: &str) -> Option<String> {
    m.tools.iter().find_map(|e| match e {
        Entry::Bad(bad) if bad.id == id => Some(bad.reason.clone()),
        _ => None,
    })
}

#[test]
fn the_manifest_is_found_at_the_root_and_under_system() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("a");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("icm.toml"), SPEC_EXAMPLE).unwrap();
    assert_eq!(manifest::find(&root).unwrap(), Some(root.join("icm.toml")));

    let nested = dir.path().join("b");
    std::fs::create_dir_all(nested.join("_system")).unwrap();
    std::fs::write(nested.join("_system/icm.toml"), SPEC_EXAMPLE).unwrap();
    assert_eq!(
        manifest::find(&nested).unwrap(),
        Some(nested.join("_system/icm.toml"))
    );
}

#[test]
fn only_when_neither_place_holds_the_name_there_is_no_manifest() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(manifest::find(dir.path()), Ok(None));
    let system = dir.path().join("_system");
    std::fs::create_dir(&system).unwrap();
    assert_eq!(manifest::find(dir.path()), Ok(None));
    // A file of that name, and a link that leads nowhere, hold no manifest.
    std::fs::remove_dir(&system).unwrap();
    std::fs::write(&system, "a file").unwrap();
    assert_eq!(manifest::find(dir.path()), Ok(None));
    #[cfg(unix)]
    {
        std::fs::remove_file(&system).unwrap();
        std::os::unix::fs::symlink(dir.path().join("nowhere"), &system).unwrap();
        assert_eq!(manifest::find(dir.path()), Ok(None));
    }
}

/// `find` stops at `path` with an error that names it, and neither `use_icm`
/// nor a later `status` takes the folder for an ICM without tools.
fn assert_broken(world: &World, folder: &Path, path: &Path) {
    match manifest::find(folder) {
        Err(Error::BadManifest(message)) => {
            assert!(message.contains(&path.display().to_string()), "{message}")
        }
        other => panic!("{}: {other:?}", path.display()),
    }
    let refused = world.app().use_icm(folder);
    assert!(matches!(refused, Err(Error::BadManifest(_))), "{refused:?}");
    assert_eq!(world.app().status().unwrap_err(), Error::NoIcm);
}

#[test]
fn a_folder_in_the_place_of_the_manifest_is_an_error() {
    for place in ["icm.toml", "_system/icm.toml"] {
        let world = World::new();
        let folder = world.dir.path().join("icm");
        let path = place
            .split('/')
            .fold(folder.clone(), |p, part| p.join(part));
        std::fs::create_dir_all(&path).unwrap();
        assert_broken(&world, &folder, &path);
    }
}

#[cfg(unix)]
#[test]
fn a_manifest_that_is_a_link_to_nowhere_is_an_error_and_a_good_link_counts() {
    for place in ["icm.toml", "_system/icm.toml"] {
        let world = World::new();
        let folder = world.dir.path().join("icm");
        let link = folder.join(place);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        let target = world.dir.path().join("target.toml");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_broken(&world, &folder, &link);
        std::fs::write(&target, SPEC_EXAMPLE).unwrap();
        assert_eq!(manifest::find(&folder), Ok(Some(link)));
    }
}

#[cfg(unix)]
#[test]
fn a_manifest_nobody_may_read_is_an_error() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap()
    };
    let world = World::new();
    let folder = world.dir.path().join("icm");
    let system = folder.join("_system");
    std::fs::create_dir_all(&system).unwrap();
    mode(&system, 0o000);
    // Root reads everything, so there is nothing to see for it.
    let root = std::fs::read_dir(&system).is_ok();
    if !root {
        assert_broken(&world, &folder, &system.join("icm.toml"));
    }
    mode(&system, 0o755);

    let file = folder.join("icm.toml");
    std::fs::write(&file, SPEC_EXAMPLE).unwrap();
    mode(&file, 0o000);
    if !root {
        let refused = world.app().use_icm(&folder);
        assert!(matches!(refused, Err(Error::BadManifest(_))), "{refused:?}");
    }
}

/// A folder without a manifest, chosen as the current ICM.
fn without_manifest(world: &World) -> PathBuf {
    let folder = world.dir.path().join("Muster Bau");
    std::fs::create_dir_all(&folder).unwrap();
    world.app().use_icm(&folder).unwrap();
    w3d_core::real_path(&folder).unwrap()
}

#[test]
fn an_icm_without_a_manifest_has_the_name_of_its_folder_and_no_tools() {
    let world = World::new();
    let folder = without_manifest(&world);
    let status = world.app().status().unwrap();
    assert_eq!(status.icm.name, "Muster Bau");
    assert_eq!(status.icm.version, None);
    assert_eq!(status.icm.path, folder);
    assert!(status.tools.is_empty());
    assert_eq!(status.hints.len(), 1, "{:?}", status.hints);
    assert_eq!(status.hints[0].code, "no_manifest");
    assert_eq!(status.hints[0].message, manifest::NO_MANIFEST);
    assert_eq!(status.icm.without_manifest(), Some(manifest::NO_MANIFEST));
    // The key stays in the JSON.
    let json = serde_json::to_value(&status).unwrap();
    assert_eq!(json["icm"].get("manifest"), Some(&serde_json::Value::Null));
    assert_eq!(json["tools"], serde_json::json!([]));
}

#[cfg(unix)]
#[test]
fn a_folder_name_that_steers_a_terminal_is_shown_without_that() {
    for (name, shown) in [
        ("Muster\u{1b}[31m Bau\r", "Muster Bau"),
        ("Muster\u{202e}Bau", "Muster Bau"),
        ("\u{7}", "Workspace"),
    ] {
        let world = World::new();
        let folder = world.dir.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(world.app().use_icm(&folder).unwrap().name, shown);
    }
}

#[test]
fn a_manifest_that_comes_later_counts_and_one_that_goes_is_gone() {
    let world = World::new();
    let folder = without_manifest(&world);
    // The window keeps one app for all of it.
    let app = world.app();
    assert!(app.status().unwrap().tools.is_empty());

    std::fs::write(folder.join("icm.toml"), SPEC_EXAMPLE).unwrap();
    let status = app.status().unwrap();
    assert_eq!(status.icm.name, "Muster Bau");
    assert_eq!(status.icm.version.as_deref(), Some("1.2.0"));
    assert_eq!(status.icm.manifest, Some(folder.join("icm.toml")));
    assert_eq!(status.tools.len(), 3);
    assert!(status.hints.iter().all(|h| h.code != "no_manifest"));

    std::fs::remove_file(folder.join("icm.toml")).unwrap();
    let status = app.status().unwrap();
    assert!(status.tools.is_empty() && status.icm.manifest.is_none());
    assert_eq!(status.hints[0].code, "no_manifest");

    // Broken is not absent.
    std::fs::write(folder.join("icm.toml"), "schema = ").unwrap();
    assert!(matches!(app.status(), Err(Error::BadManifest(_))));
}

#[test]
fn a_path_that_is_no_folder_is_refused() {
    let world = World::new();
    let file = world.dir.path().join("brief.md");
    std::fs::write(&file, "x").unwrap();
    let error = world.app().use_icm(&file).unwrap_err();
    assert!(error.to_string().contains("kein Ordner"), "{error}");
    assert!(error.to_string().contains("brief.md"), "{error}");
    assert_eq!(world.app().status().unwrap_err(), Error::NoIcm);
}

#[test]
fn a_chosen_folder_that_is_gone_is_an_error_of_its_own() {
    let world = World::new();
    let folder = without_manifest(&world);
    let gone = Error::FolderGone(folder.clone());
    std::fs::remove_dir(&folder).unwrap();
    assert_eq!(world.app().status().unwrap_err(), gone);
    assert_eq!(world.app().update_all().unwrap_err(), gone);
    let text = gone.to_string();
    assert!(text.contains(&folder.display().to_string()), "{text}");
    assert!(text.contains("Wähle den Ordner neu"), "{text}");
    // Something else in its place is no ICM either.
    std::fs::write(&folder, "a file").unwrap();
    assert_eq!(world.app().status().unwrap_err(), gone);
    // Once it is back, for example on a drive, it counts again.
    std::fs::remove_file(&folder).unwrap();
    std::fs::create_dir(&folder).unwrap();
    assert!(world.app().status().is_ok());
}

#[test]
fn without_a_manifest_no_tool_is_fetched_or_started() {
    let world = World::new();
    without_manifest(&world);
    // Installed for another ICM: it would start, were it asked for.
    world.fakecli(&world.env.bin_dir(), "bexio", "bexio 0.1.0");
    let app = world.app();
    let refused = [
        app.install("bexio", false).unwrap_err(),
        app.install("bexio", true).unwrap_err(),
        app.update("bexio").unwrap_err(),
        app.login_needs("bexio").unwrap_err(),
        app.login("bexio", None).unwrap_err(),
        app.logout("bexio").unwrap_err(),
        app.tool_status("bexio").unwrap_err(),
    ];
    for error in refused {
        assert_eq!(error, Error::NoManifest);
        assert_eq!(error.to_string(), manifest::NO_MANIFEST);
    }
    assert_eq!(app.install_all(false).unwrap(), Vec::new());
    assert_eq!(app.install_all(true).unwrap(), Vec::new());
    assert_eq!(app.update_all().unwrap(), Vec::new());
    assert!(world.runner.commands().is_empty(), "nothing started");
    assert!(world.http.sent().is_empty(), "nothing sent");
}

#[test]
fn the_schema_file_is_valid_json() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../schema/icm.schema.json"
    ))
    .unwrap();
    let schema: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(schema["properties"]["tool"].is_object());
}

#[test]
fn the_example_icm_reads_without_hints() {
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/muster-icm/icm.toml"
    );
    let text = std::fs::read_to_string(file).unwrap();
    let m = manifest::parse(&text).unwrap();
    assert!(m.hints.is_empty(), "{:?}", m.hints);
    assert_eq!(m.tools.len(), 4);
    assert!(m
        .tools
        .iter()
        .all(|e| matches!(e, Entry::Tool(t) if t.hints.is_empty())));
}

#[test]
fn the_muster_icm_has_each_kind_of_tool() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/muster-icm/icm.toml"
    ))
    .unwrap();
    let m = manifest::parse(&text).unwrap();
    let tools: Vec<_> = m
        .tools
        .iter()
        .map(|e| match e {
            Entry::Tool(t) => t,
            Entry::Bad(b) => panic!("{b:?}"),
        })
        .collect();
    assert!(tools.iter().any(|t| matches!(t.auth, Auth::Browser(_))));
    assert!(tools.iter().any(|t| matches!(t.auth, Auth::Key { .. })));
    assert!(tools.iter().any(|t| t.source == Source::Icm));
}

/// A manifest that names no version.
const NO_VERSION: &str = "schema = 1\n[icm]\nname = \"Muster Bau\"\n";

/// The version `w3d` shows for the ICM in `folder`, chosen here.
fn version_of(world: &World, folder: &Path) -> Option<String> {
    let chosen = world.app().use_icm(folder).unwrap().version;
    let status = world.app().status().unwrap();
    assert_eq!(status.icm.version, chosen);
    // Whatever lies in VERSION, nobody hears a word about it.
    let about = |hint: &manifest::Hint| hint.message.contains("VERSION");
    assert!(!status.hints.iter().any(about));
    chosen
}

/// The version from a file `VERSION` with these bytes.
fn version_in(bytes: &[u8]) -> Option<String> {
    let world = World::new();
    let folder = world.dir.path().join("icm");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("VERSION"), bytes).unwrap();
    version_of(&world, &folder)
}

#[test]
fn the_version_comes_from_the_file_at_the_root_of_the_icm() {
    for place in [Some("icm.toml"), Some("_system/icm.toml"), None] {
        let world = World::new();
        let folder = world.dir.path().join("icm");
        std::fs::create_dir_all(folder.join("_system")).unwrap();
        if let Some(place) = place {
            std::fs::write(folder.join(place), NO_VERSION).unwrap();
        }
        // Never the one under _system.
        std::fs::write(folder.join("_system/VERSION"), "9.9.9\n").unwrap();
        assert_eq!(version_of(&world, &folder), None, "{place:?}");
        std::fs::write(folder.join("VERSION"), "1.4.0\n").unwrap();
        assert_eq!(
            version_of(&world, &folder).as_deref(),
            Some("1.4.0"),
            "{place:?}"
        );
        // Read anew each time, as after a `git pull`.
        std::fs::write(folder.join("VERSION"), "1.5.0\n").unwrap();
        let status = world.app().status().unwrap();
        assert_eq!(status.icm.version.as_deref(), Some("1.5.0"), "{place:?}");
    }
}

#[test]
fn a_version_in_the_manifest_wins() {
    let world = World::new();
    let folder = world.icm(SPEC_EXAMPLE);
    std::fs::write(folder.join("VERSION"), "9.9.9\n").unwrap();
    assert_eq!(version_of(&world, &folder).as_deref(), Some("1.2.0"));
}

#[test]
fn the_first_line_counts_when_it_is_a_short_plain_word() {
    let longest = "1".repeat(64);
    for (text, version) in [
        ("1.4.0", "1.4.0"),
        ("1.4.0\r\nmore\r\n", "1.4.0"),
        (" \t2026-12-25_b+7 \nsecond line", "2026-12-25_b+7"),
        (longest.as_str(), longest.as_str()),
    ] {
        assert_eq!(version_in(text.as_bytes()).as_deref(), Some(version));
    }
    // What stands after the first line may be anything and of any length.
    let mut long = b"1.4.0\n".to_vec();
    long.extend([0xff; 5000]);
    assert_eq!(version_in(&long).as_deref(), Some("1.4.0"));
}

#[test]
fn anything_else_in_the_file_is_no_version() {
    let too_long = "1".repeat(65);
    let huge = "1".repeat(3_000_000);
    // Trimmed, the piece that is read would pass for the whole line.
    let goes_on = format!("1.4.0{}x\n", " ".repeat(2000));
    let texts: [&[u8]; 12] = [
        b"",
        b"\n1.4.0\n",
        b"  \r\n1.4.0\n",
        b"1.4.0 beta\n",
        b"\x1b[31m1.4.0\n",
        b"1.4.0\r1.5.0\n",
        b"1.4.0\0\n",
        b"1.4.0\xff\n",
        "1.4.0\u{e4}\n".as_bytes(),
        too_long.as_bytes(),
        huge.as_bytes(),
        goes_on.as_bytes(),
    ];
    for text in texts {
        let start = String::from_utf8_lossy(&text[..text.len().min(20)]);
        assert_eq!(version_in(text), None, "{start:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_counts_only_inside_the_icm() {
    use std::os::unix::fs::symlink;
    let world = World::new();
    let folder = world.dir.path().join("icm");
    let outside = world.dir.path().join("outside");
    // A folder whose name only starts like the one of the ICM is outside too.
    let beside = world.dir.path().join("icm-2");
    for dir in [&folder.join("docs"), &outside, &beside] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("v"), "1.4.0\n").unwrap();
    }
    symlink(&outside, folder.join("linked")).unwrap();
    let link = folder.join("VERSION");
    for (target, version) in [
        (Path::new("docs/v"), Some("1.4.0")),
        (&folder.join("docs/v"), Some("1.4.0")),
        (Path::new("../outside/v"), None),
        (&outside.join("v"), None),
        (&beside.join("v"), None),
        (Path::new("linked/v"), None),
        (Path::new("nowhere"), None),
        (Path::new("VERSION"), None),
    ] {
        symlink(target, &link).unwrap();
        assert_eq!(
            version_of(&world, &folder).as_deref(),
            version,
            "{target:?}"
        );
        std::fs::remove_file(&link).unwrap();
    }
    // The ICM itself may be chosen through a link.
    std::fs::write(&link, "1.4.0\n").unwrap();
    let alias = world.dir.path().join("alias");
    symlink(&folder, &alias).unwrap();
    assert_eq!(version_of(&world, &alias).as_deref(), Some("1.4.0"));
}

#[test]
fn a_folder_named_version_is_no_version() {
    let world = World::new();
    let folder = world.dir.path().join("icm");
    std::fs::create_dir_all(folder.join("VERSION")).unwrap();
    assert_eq!(version_of(&world, &folder), None);
}

#[cfg(unix)]
#[test]
fn a_version_nobody_may_read_is_no_version() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new();
    let folder = world.dir.path().join("icm");
    std::fs::create_dir(&folder).unwrap();
    let file = folder.join("VERSION");
    std::fs::write(&file, "1.4.0\n").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads everything, so there is nothing to see for it.
    if std::fs::File::open(&file).is_err() {
        assert_eq!(version_of(&world, &folder), None);
    }
}

/// A plain open would wait for a writer for good, so it runs in a thread of its
/// own with a limit.
#[cfg(unix)]
#[test]
fn a_named_pipe_is_no_version_and_nothing_waits_for_it() {
    let world = World::new();
    let folder = world.dir.path().join("icm");
    std::fs::create_dir(&folder).unwrap();
    let pipe = folder.join("VERSION");
    let name = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
    // SAFETY: `name` is a valid C string that lives through the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (done, wait) = std::sync::mpsc::channel();
    let app = world.app();
    std::thread::spawn(move || {
        let _ = done.send(app.use_icm(&folder));
    });
    let icm = wait
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("it hangs at the pipe");
    assert_eq!(icm.unwrap().version, None);
}
