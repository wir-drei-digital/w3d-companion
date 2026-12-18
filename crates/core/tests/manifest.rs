mod common;

use common::*;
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
    assert_eq!(manifest::find(&root).unwrap(), root.join("icm.toml"));

    let nested = dir.path().join("b");
    std::fs::create_dir_all(nested.join("_system")).unwrap();
    std::fs::write(nested.join("_system/icm.toml"), SPEC_EXAMPLE).unwrap();
    assert_eq!(
        manifest::find(&nested).unwrap(),
        nested.join("_system/icm.toml")
    );
}

#[test]
fn a_folder_without_manifest_says_what_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let err = manifest::find(dir.path()).unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("icm.toml") && text.contains("_system"),
        "{text}"
    );
}

#[test]
fn use_icm_refuses_a_folder_without_manifest() {
    let world = World::new();
    let empty = world.dir.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    assert!(matches!(
        world.app().use_icm(&empty),
        Err(Error::NoManifest(_))
    ));
    assert_eq!(world.app().status().unwrap_err(), Error::NoIcm);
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
