mod common;

use common::*;
use semver::Version;
use sha2::{Digest, Sha256};
use std::path::Path;
use w3d_core::install::{Action, ItemResult};
use w3d_core::ports::Os;
use w3d_core::release::{self, ArchiveKind};
use w3d_core::InstallState;

const REPO: &str = "wir-drei-digital/twenty-crm-cli";

fn manifest(version: &str) -> String {
    format!(
        r#"
schema = 1
[icm]
name = "Test"
[tool.twentycrm]
title = "Twenty CRM"
bin = "twentycrm"
version = "{version}"
source = {{ type = "github-release", repo = "{REPO}" }}
auth = {{ type = "key", key = "api-key" }}
configure = {{ "base-url" = "https://crm.example.ch", "workspace" = "w3d" }}
"#
    )
}

/// `fakecli` that answers `version` with this line itself.
fn program(version_line: &str) -> Vec<u8> {
    std::fs::read_to_string(FAKECLI)
        .unwrap()
        .replace(
            "if [ -f \"$me.version\" ]; then cat \"$me.version\"; else echo \"fakecli 0.1.0\"; fi",
            &format!("echo \"{version_line}\""),
        )
        .into_bytes()
}

fn sha(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

/// A tar.gz with raw entry names, so `../x` and `/x` can be written.
fn tar_gz(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    for (name, data) in entries {
        let mut header = tar::Header::new_gnu();
        let raw = &mut header.as_gnu_mut().unwrap().name;
        raw.fill(0);
        raw[..name.len()].copy_from_slice(name.as_bytes());
        header.set_size(data.len() as u64);
        header.set_mode(0o755);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_cksum();
        builder.append(&header, *data).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

/// A zip written by the `zip` crate; `deflate` compresses the entries.
fn zip_with(entries: &[(&str, &[u8])], deflate: bool) -> Vec<u8> {
    use std::io::Write;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let method = if deflate {
        zip::CompressionMethod::Deflated
    } else {
        zip::CompressionMethod::Stored
    };
    let options = zip::write::SimpleFileOptions::default().compression_method(method);
    for (name, data) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    zip_with(entries, false)
}

fn base(version: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/v{version}/")
}

/// Puts a file into the release; GitHub redirects to its storage host.
fn publish(world: &World, version: &str, file: &str, data: Vec<u8>) {
    let storage = format!("https://release-assets.githubusercontent.com/{version}/{file}");
    world
        .http
        .get(&format!("{}{file}", base(version)), redirect(&storage));
    world.http.get(&storage, reply(200, data));
}

fn checksums(world: &World, version: &str, lines: &[(String, &str)]) {
    let text: String = lines
        .iter()
        .map(|(sum, f)| format!("{sum}  {f}\n"))
        .collect();
    world
        .http
        .get(&format!("{}checksums.txt", base(version)), reply(200, text));
}

/// A good release of twentycrm for darwin arm64.
fn good_release(world: &World, version: &str) -> String {
    let file = format!("twentycrm_{version}_darwin_arm64.tar.gz");
    let archive = tar_gz(&[
        ("LICENSE", b"MIT"),
        ("twentycrm", &program(&format!("twentycrm {version}"))),
    ]);
    checksums(world, version, &[(sha(&archive), &file)]);
    publish(world, version, &file, archive);
    file
}

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

fn staging_left(world: &World) -> Vec<String> {
    std::fs::read_dir(world.env.home.join(".icm"))
        .map(|d| {
            d.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(".w3d-staging"))
                .collect()
        })
        .unwrap_or_default()
}

fn bin_listing(world: &World) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(world.env.bin_dir())
        .map(|d| {
            d.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn the_asset_name_follows_our_release_files() {
    let (name, kind) = release::asset_name("m365", &v("0.1.0"), Os::Mac, "arm64");
    assert_eq!(name, "m365_0.1.0_darwin_arm64.tar.gz");
    assert_eq!(kind, ArchiveKind::TarGz);
    let (name, kind) = release::asset_name("m365", &v("0.1.0"), Os::Windows, "amd64");
    assert_eq!(name, "m365_0.1.0_windows_amd64.zip");
    assert_eq!(kind, ArchiveKind::Zip);
}

#[test]
fn m365_never_takes_the_proxyonly_file() {
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    let sums = format!(
        "{a}  m365-proxyonly_0.1.0_darwin_arm64.tar.gz\n{b}  m365_0.1.0_darwin_arm64.tar.gz\n"
    );
    assert_eq!(
        release::expected_sum(&sums, "m365_0.1.0_darwin_arm64.tar.gz"),
        Ok(Some(b))
    );
    let only_proxy = format!("{a}  m365-proxyonly_0.1.0_darwin_arm64.tar.gz\n");
    assert_eq!(
        release::expected_sum(&only_proxy, "m365_0.1.0_darwin_arm64.tar.gz"),
        Ok(None)
    );
}

#[test]
fn duplicate_checksums_that_disagree_are_refused() {
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    let file = "m365_0.1.0_darwin_arm64.tar.gz";
    let same = format!("{a}  {file}\n{a}  {file}\n");
    assert_eq!(release::expected_sum(&same, file), Ok(Some(a.clone())));
    let differ = format!("{a}  {file}\n{b}  {file}\n");
    let err = release::expected_sum(&differ, file).unwrap_err();
    assert!(err.contains("zwei verschiedene"), "{err}");
}

#[test]
fn a_release_with_two_different_sums_is_not_installed() {
    let world = World::new();
    world.icm(&manifest("0.2.0"));
    let file = good_release(&world, "0.2.0");
    checksums(
        &world,
        "0.2.0",
        &[("a".repeat(64), &file), ("b".repeat(64), &file)],
    );
    let err = world
        .app()
        .install("twentycrm", false)
        .unwrap_err()
        .to_string();
    assert!(err.contains("zwei verschiedene"), "{err}");
    assert!(!world.env.bin_dir().join("twentycrm").exists());
}

#[test]
fn a_tar_link_named_like_the_program_is_never_taken() {
    let world = World::new();
    world.icm(&manifest("0.2.0"));
    let file = "twentycrm_0.2.0_darwin_arm64.tar.gz";
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    builder
        .append_data(&mut regular_header(3), "LICENSE", &b"MIT"[..])
        .unwrap();
    let mut link = tar::Header::new_gnu();
    link.set_entry_type(tar::EntryType::Symlink);
    link.set_size(0);
    link.set_mode(0o755);
    builder
        .append_link(&mut link, "twentycrm", "LICENSE")
        .unwrap();
    let archive = builder.into_inner().unwrap().finish().unwrap();
    checksums(&world, "0.2.0", &[(sha(&archive), file)]);
    publish(&world, "0.2.0", file, archive);
    let err = world
        .app()
        .install("twentycrm", false)
        .unwrap_err()
        .to_string();
    assert!(err.contains("kein Programm"), "{err}");
    assert!(!world.env.bin_dir().join("twentycrm").exists());
}

fn regular_header(size: u64) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    header.set_size(size);
    header.set_mode(0o644);
    header.set_entry_type(tar::EntryType::Regular);
    header
}

#[test]
fn installing_m365_downloads_only_the_plain_archive() {
    let world = World::new();
    world.icm(
        r#"schema = 1
[icm]
name = "T"
[tool.m365]
bin = "m365"
version = "0.1.0"
source = { type = "github-release", repo = "wir-drei-digital/m365-cli" }
auth = { type = "browser" }
"#,
    );
    let plain = tar_gz(&[("m365", &program("m365 0.1.0"))]);
    let proxy = tar_gz(&[("m365", &program("m365 0.1.0 proxyonly"))]);
    let base = "https://github.com/wir-drei-digital/m365-cli/releases/download/v0.1.0/";
    let sums = format!(
        "{}  m365-proxyonly_0.1.0_darwin_arm64.tar.gz\n{}  m365_0.1.0_darwin_arm64.tar.gz\n",
        sha(&proxy),
        sha(&plain)
    );
    world
        .http
        .get(&format!("{base}checksums.txt"), reply(200, sums));
    world.http.get(
        &format!("{base}m365_0.1.0_darwin_arm64.tar.gz"),
        reply(200, plain),
    );
    world.http.get(
        &format!("{base}m365-proxyonly_0.1.0_darwin_arm64.tar.gz"),
        reply(200, proxy),
    );
    let report = world.app().install("m365", false).unwrap();
    assert_eq!(report.action, Action::Installed);
    assert!(world
        .http
        .sent()
        .iter()
        .all(|s| !s.url.contains("proxyonly")));
}

#[test]
fn source_project_overrides_the_name() {
    let world = World::new();
    world.icm(&manifest("0.2.0").replace(
        &format!("repo = \"{REPO}\" }}"),
        &format!("repo = \"{REPO}\", project = \"twenty\" }}"),
    ));
    let file = "twenty_0.2.0_darwin_arm64.tar.gz";
    let archive = tar_gz(&[("twentycrm", &program("twentycrm 0.2.0"))]);
    checksums(&world, "0.2.0", &[(sha(&archive), file)]);
    publish(&world, "0.2.0", file, archive);
    world.app().install("twentycrm", false).unwrap();
    assert!(world.env.bin_dir().join("twentycrm").is_file());
}

#[test]
fn no_file_for_this_system_names_system_and_architecture() {
    let mut world = World::new();
    world.env.arch = "riscv64".into();
    world.icm(&manifest("0.2.0"));
    good_release(&world, "0.2.0");
    let err = world
        .app()
        .install("twentycrm", false)
        .unwrap_err()
        .to_string();
    assert!(err.contains("darwin") && err.contains("riscv64"), "{err}");
    assert!(bin_listing(&world).is_empty());
}

#[test]
fn a_good_checksum_installs_with_execute_permission() {
    let world = World::new();
    world.icm(&manifest("0.2.0"));
    good_release(&world, "0.2.0");
    let report = world.app().install("twentycrm", false).unwrap();
    assert_eq!(report.action, Action::Installed);
    let path = world.env.bin_dir().join("twentycrm");
    assert_eq!(
        report.status.install,
        InstallState::Installed {
            version: v("0.2.0"),
            path: path.clone()
        }
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    assert!(staging_left(&world).is_empty());
    // Only the program, not the LICENSE next to it.
    assert_eq!(
        bin_listing(&world)
            .iter()
            .filter(|n| !n.contains('.'))
            .count(),
        1
    );
}

fn with_old_program(world: &World) -> std::path::PathBuf {
    world.icm(&manifest("0.2.0"));
    world.fakecli(&world.env.bin_dir(), "twentycrm", "twentycrm 0.1.0")
}

fn assert_old_untouched(world: &World, old: &Path, before: &[u8]) {
    assert_eq!(std::fs::read(old).unwrap(), before);
    assert!(staging_left(world).is_empty(), "{:?}", staging_left(world));
    assert!(matches!(
        world.app().tool_status("twentycrm").unwrap().install,
        InstallState::UpdateAvailable { .. }
    ));
}

#[test]
fn a_wrong_checksum_places_nothing() {
    let world = World::new();
    let old = with_old_program(&world);
    let before = std::fs::read(&old).unwrap();
    let file = "twentycrm_0.2.0_darwin_arm64.tar.gz";
    checksums(&world, "0.2.0", &[("0".repeat(64), file)]);
    publish(
        &world,
        "0.2.0",
        file,
        tar_gz(&[("twentycrm", &program("twentycrm 0.2.0"))]),
    );
    let err = world.app().update("twentycrm").unwrap_err().to_string();
    assert!(err.contains("Prüfsumme"), "{err}");
    assert_old_untouched(&world, &old, &before);
}

#[test]
fn a_file_missing_in_checksums_places_nothing() {
    let world = World::new();
    let old = with_old_program(&world);
    let before = std::fs::read(&old).unwrap();
    let file = "twentycrm_0.2.0_darwin_arm64.tar.gz";
    checksums(
        &world,
        "0.2.0",
        &[("1".repeat(64), "other_0.2.0_darwin_arm64.tar.gz")],
    );
    publish(
        &world,
        "0.2.0",
        file,
        tar_gz(&[("twentycrm", &program("twentycrm 0.2.0"))]),
    );
    assert!(world.app().update("twentycrm").is_err());
    assert_old_untouched(&world, &old, &before);
    assert!(world.http.sent().iter().all(|s| !s.url.ends_with(file)));
}

#[test]
fn a_missing_checksums_file_places_nothing() {
    let world = World::new();
    let old = with_old_program(&world);
    let before = std::fs::read(&old).unwrap();
    world
        .http
        .get(&format!("{}checksums.txt", base("0.2.0")), reply(404, ""));
    let err = world.app().update("twentycrm").unwrap_err().to_string();
    assert!(err.contains("checksums.txt"), "{err}");
    assert_old_untouched(&world, &old, &before);
}

#[test]
fn an_archive_with_a_path_outside_is_refused() {
    for bad in ["../x", "/etc/x", "bin/../../x"] {
        let world = World::new();
        let old = with_old_program(&world);
        let before = std::fs::read(&old).unwrap();
        let file = "twentycrm_0.2.0_darwin_arm64.tar.gz";
        let archive = tar_gz(&[("twentycrm", &program("twentycrm 0.2.0")), (bad, b"evil")]);
        checksums(&world, "0.2.0", &[(sha(&archive), file)]);
        publish(&world, "0.2.0", file, archive);
        let err = world.app().update("twentycrm").unwrap_err().to_string();
        assert!(err.contains("ausserhalb"), "{bad}: {err}");
        assert_old_untouched(&world, &old, &before);
        assert!(!world.dir.path().join("x").exists());
        assert!(!world.env.home.join("x").exists());
    }
}

#[test]
fn a_zip_with_a_path_outside_is_refused_and_a_good_zip_unpacks() {
    for bad in ["..\\x", "../x", "/etc/x", "bin/../../x", "C:\\x"] {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("bad.zip");
        std::fs::write(&archive, zip(&[("m365.exe", b"ok"), (bad, b"evil")])).unwrap();
        let err = release::extract(
            &archive,
            ArchiveKind::Zip,
            "m365.exe",
            &dir.path().join("out"),
        )
        .unwrap_err();
        assert!(err.contains("ausserhalb"), "{bad}: {err}");
        assert!(!dir.path().join("out").exists());
    }

    let dir = tempfile::tempdir().unwrap();
    for deflate in [false, true] {
        let good = dir.path().join("good.zip");
        let data = zip_with(
            &[("README.md", b"r"), ("w3d/m365.exe", b"program")],
            deflate,
        );
        std::fs::write(&good, data).unwrap();
        release::extract(&good, ArchiveKind::Zip, "m365.exe", &dir.path().join("out")).unwrap();
        assert_eq!(std::fs::read(dir.path().join("out")).unwrap(), b"program");
    }
}

/// A zip with one regular file and one symlink, written by the `zip` crate.
fn zip_with_symlink(file: (&str, &[u8]), link: (&str, &str)) -> Vec<u8> {
    use std::io::Write;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    writer.start_file(file.0, options).unwrap();
    writer.write_all(file.1).unwrap();
    writer.add_symlink(link.0, link.1, options).unwrap();
    writer.finish().unwrap().into_inner()
}

#[test]
fn a_symlink_in_a_zip_is_never_followed_or_created() {
    // A link next to the program: the program unpacks, the link is skipped.
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("link.zip");
    let data = zip_with_symlink(("m365.exe", b"program"), ("evil", "../../etc/passwd"));
    std::fs::write(&archive, data).unwrap();
    let out = dir.path().join("out");
    release::extract(&archive, ArchiveKind::Zip, "m365.exe", &out).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), b"program");
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");

    // The program itself as a link: it never counts as the program.
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("link.zip");
    let data = zip_with_symlink(("README.md", b"r"), ("m365.exe", "/etc/passwd"));
    std::fs::write(&archive, data).unwrap();
    let out = dir.path().join("out");
    let err = release::extract(&archive, ArchiveKind::Zip, "m365.exe", &out).unwrap_err();
    assert!(err.contains("kein Programm"), "{err}");
    assert!(!out.exists());
}

#[test]
fn a_zip_with_the_program_twice_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("twice.zip");
    std::fs::write(
        &archive,
        zip(&[("a/m365.exe", b"one"), ("b/m365.exe", b"two")]),
    )
    .unwrap();
    let err = release::extract(
        &archive,
        ArchiveKind::Zip,
        "m365.exe",
        &dir.path().join("out"),
    )
    .unwrap_err();
    assert!(err.contains("mehr als einmal"), "{err}");
    assert!(!dir.path().join("out").exists());
}

#[test]
fn a_damaged_zip_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("broken.zip");
    let mut data = zip(&[("m365.exe", b"program")]);
    // Flip a byte of the content: its CRC no longer matches.
    let at = data.windows(7).position(|w| w == b"program").unwrap();
    data[at] ^= 0xff;
    std::fs::write(&archive, data).unwrap();
    let err = release::extract(
        &archive,
        ArchiveKind::Zip,
        "m365.exe",
        &dir.path().join("out"),
    )
    .unwrap_err();
    assert!(err.contains("beschädigt"), "{err}");
}

#[test]
fn a_download_that_breaks_leaves_the_old_program() {
    let world = World::new();
    let old = with_old_program(&world);
    let before = std::fs::read(&old).unwrap();
    let file = "twentycrm_0.2.0_darwin_arm64.tar.gz";
    let archive = tar_gz(&[("twentycrm", &program("twentycrm 0.2.0"))]);
    checksums(&world, "0.2.0", &[(sha(&archive), file)]);
    let storage = format!("https://release-assets.githubusercontent.com/0.2.0/{file}");
    world
        .http
        .get(&format!("{}{file}", base("0.2.0")), redirect(&storage));
    let half = archive.len() / 2;
    world.http.get(
        &storage,
        Reply::Broken {
            status: 200,
            body: archive,
            after: half,
        },
    );
    let err = world.app().update("twentycrm").unwrap_err().to_string();
    assert!(err.contains("brach ab"), "{err}");
    assert_old_untouched(&world, &old, &before);
}

#[test]
fn a_redirect_off_github_is_refused() {
    for target in [
        "https://evil.example.com/twentycrm.tar.gz",
        "http://objects.githubusercontent.com/x",
        "https://user:pw@objects.githubusercontent.com/x",
    ] {
        let world = World::new();
        world.icm(&manifest("0.2.0"));
        let file = "twentycrm_0.2.0_darwin_arm64.tar.gz";
        let archive = tar_gz(&[("twentycrm", &program("twentycrm 0.2.0"))]);
        checksums(&world, "0.2.0", &[(sha(&archive), file)]);
        world
            .http
            .get(&format!("{}{file}", base("0.2.0")), redirect(target));
        world.http.get(target, reply(200, archive));
        let err = world
            .app()
            .install("twentycrm", false)
            .unwrap_err()
            .to_string();
        assert!(err.contains("nicht bei GitHub"), "{target}: {err}");
        assert!(world.http.count(target) == 0, "{target} was requested");
        assert!(bin_listing(&world).is_empty());
    }
}

#[test]
fn configure_runs_in_order_after_placing() {
    let world = World::new();
    world.icm(&manifest("0.2.0"));
    good_release(&world, "0.2.0");
    world.app().install("twentycrm", false).unwrap();
    let path = world.env.bin_dir().join("twentycrm");
    let calls = std::fs::read_to_string(sidecar(&path, "args")).unwrap();
    let sets: Vec<&str> = calls
        .lines()
        .filter(|l| l.starts_with("config set"))
        .collect();
    // Each value is one argument of its own, after the setting.
    assert_eq!(
        sets,
        [
            "config set base-url https://crm.example.ch",
            "config set workspace w3d"
        ]
    );
    let values = std::fs::read_to_string(sidecar(&path, "config")).unwrap();
    assert_eq!(values, "base-url=https://crm.example.ch\nworkspace=w3d\n");
}

#[test]
fn a_failed_configure_keeps_the_program_and_leaves_a_hint() {
    let world = World::new();
    world.icm(&manifest("0.2.0"));
    good_release(&world, "0.2.0");
    let path = world.env.bin_dir().join("twentycrm");
    std::fs::create_dir_all(world.env.bin_dir()).unwrap();
    std::fs::write(sidecar(&path, "configure-fail"), "").unwrap();
    let report = world.app().install("twentycrm", false).unwrap();
    assert_eq!(report.action, Action::Installed);
    assert!(path.is_file());
    let hint = report
        .status
        .hints
        .iter()
        .find(|h| h.code == "configure_failed")
        .unwrap();
    assert!(hint.message.contains("base-url"), "{}", hint.message);
    // The hint stays in the status until an install passes.
    let status = world.app().tool_status("twentycrm").unwrap();
    assert!(status.hints.iter().any(|h| h.code == "configure_failed"));
    std::fs::remove_file(sidecar(&path, "configure-fail")).unwrap();
    world.app().install("twentycrm", true).unwrap();
    let status = world.app().tool_status("twentycrm").unwrap();
    assert!(!status.hints.iter().any(|h| h.code == "configure_failed"));
}

#[test]
fn update_on_newer_than_pinned_does_nothing_and_says_why() {
    let world = World::new();
    world.icm(&manifest("0.2.0"));
    let path = world.fakecli(&world.env.bin_dir(), "twentycrm", "twentycrm 0.3.0");
    let report = world.app().update("twentycrm").unwrap();
    assert_eq!(report.action, Action::Unchanged);
    assert!(report.message.contains("--pinned"), "{}", report.message);
    assert!(world.http.sent().is_empty());
    assert!(matches!(
        world.app().tool_status("twentycrm").unwrap().install,
        InstallState::NewerThanPinned { .. }
    ));
    assert!(path.is_file());
    // install without --pinned does not downgrade either.
    assert_eq!(
        world.app().install("twentycrm", false).unwrap().action,
        Action::Unchanged
    );
}

#[test]
fn install_pinned_sets_the_manifest_version() {
    let world = World::new();
    world.icm(&manifest("0.2.0"));
    world.fakecli(&world.env.bin_dir(), "twentycrm", "twentycrm 0.3.0");
    std::fs::remove_file(sidecar(&world.env.bin_dir().join("twentycrm"), "version")).unwrap();
    good_release(&world, "0.2.0");
    let report = world.app().install("twentycrm", true).unwrap();
    assert_eq!(report.action, Action::Installed);
    assert!(
        matches!(report.status.install, InstallState::Installed { ref version, .. } if *version == v("0.2.0"))
    );
}

#[test]
fn elsewhere_installs_into_our_folder_and_leaves_the_other() {
    let world = World::new();
    world.icm(&manifest("0.2.0"));
    let other = world.env.home.join("Library/Application Support/icm");
    let old = world.fakecli(&other, "twentycrm", "twentycrm 0.1.0");
    let before = std::fs::read(&old).unwrap();
    good_release(&world, "0.2.0");
    let report = world.app().install("twentycrm", false).unwrap();
    assert!(matches!(
        report.status.install,
        InstallState::Installed { .. }
    ));
    assert_eq!(std::fs::read(&old).unwrap(), before);
    assert!(world.env.bin_dir().join("twentycrm").is_file());
}

#[test]
fn managed_by_icm_refuses_with_a_sentence() {
    let world = World::new();
    world.icm(SPEC_EXAMPLE);
    let err = world
        .app()
        .install("icm-pim", false)
        .unwrap_err()
        .to_string();
    assert!(err.contains("Workspace selbst"), "{err}");
    assert!(world.http.sent().is_empty());
}

#[test]
fn update_on_a_missing_tool_says_how_to_install() {
    let world = World::new();
    world.icm(&manifest("0.2.0"));
    let err = world.app().update("twentycrm").unwrap_err().to_string();
    assert!(err.contains("w3d install twentycrm"), "{err}");
}

#[test]
fn install_puts_our_folder_on_the_path_once() {
    let world = World::new();
    world.icm(&manifest("0.2.0"));
    good_release(&world, "0.2.0");
    let report = world.app().install("twentycrm", false).unwrap();
    assert!(matches!(
        report.path,
        Some(w3d_core::path::PathChange::AddedToProfile { .. })
    ));
    std::fs::remove_file(world.env.bin_dir().join("twentycrm")).unwrap();
    world.app().install("twentycrm", false).unwrap();
    let profile = std::fs::read_to_string(world.env.home.join(".zprofile")).unwrap();
    assert_eq!(profile.matches(w3d_core::path::MARKER).count(), 1);
}

const TWO: &str = r#"
schema = 1
[icm]
name = "T"
[tool.twentycrm]
bin = "twentycrm"
version = "0.2.0"
source = { type = "github-release", repo = "wir-drei-digital/twenty-crm-cli" }
auth = { type = "none" }
[tool.bexio]
bin = "bexio"
version = "0.1.0"
source = { type = "github-release", repo = "wir-drei-digital/bexio-cli" }
auth = { type = "none" }
[tool.pim]
bin = "icm-pim"
source = { type = "icm" }
"#;

#[test]
fn install_all_reports_each_tool_and_one_failure_does_not_stop_the_rest() {
    let world = World::new();
    world.icm(TWO);
    good_release(&world, "0.2.0");
    // bexio has no release reachable: it fails.
    let items = world.app().install_all(false).unwrap();
    let ids: Vec<_> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["twentycrm", "bexio"]);
    assert!(matches!(items[0].result, ItemResult::Done { .. }));
    assert!(matches!(items[1].result, ItemResult::Failed { .. }));

    // Nothing left to do for twentycrm on a second run.
    let items = world.app().install_all(false).unwrap();
    assert_eq!(
        items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
        ["bexio"]
    );
}

#[test]
fn a_newer_program_in_the_old_folder_gets_no_older_one_in_front() {
    let world = World::new();
    world.icm(&manifest("0.2.0"));
    let old = world.fakecli(&world.legacy_dir(), "twentycrm", "twentycrm 0.9.0");
    good_release(&world, "0.2.0");
    let report = world.app().install("twentycrm", false).unwrap();
    assert_eq!(report.action, Action::Unchanged);
    assert!(report.message.contains("--pinned"), "{}", report.message);
    assert!(!world.env.bin_dir().join("twentycrm").exists());
    let items = world.app().install_all(false).unwrap();
    assert!(items.is_empty(), "{items:?}");
    assert!(!world.env.bin_dir().join("twentycrm").exists());

    // With --pinned the tested version goes to ~/.icm/bin on purpose.
    let report = world.app().install("twentycrm", true).unwrap();
    assert_eq!(report.action, Action::Installed);
    assert!(world.env.bin_dir().join("twentycrm").is_file());
    assert!(old.is_file());
}

#[test]
fn a_program_in_the_old_folder_with_the_target_version_is_fetched_to_our_folder() {
    let world = World::new();
    world.icm(&manifest("0.2.0"));
    world.fakecli(&world.legacy_dir(), "twentycrm", "twentycrm 0.2.0");
    good_release(&world, "0.2.0");
    let items = world.app().install_all(false).unwrap();
    assert_eq!(items.len(), 1);
    assert!(world.env.bin_dir().join("twentycrm").is_file());
}

#[test]
fn a_failed_setup_belongs_to_its_icm() {
    let world = World::new();
    let folder = world.icm(&manifest("0.2.0"));
    good_release(&world, "0.2.0");
    let path = world.env.bin_dir().join("twentycrm");
    std::fs::create_dir_all(world.env.bin_dir()).unwrap();
    std::fs::write(sidecar(&path, "configure-fail"), "").unwrap();
    world.app().install("twentycrm", false).unwrap();
    let has_hint = |world: &World| {
        world.app().status().unwrap().tools[0]
            .hints
            .iter()
            .any(|h| h.code == "configure_failed")
    };
    assert!(has_hint(&world));
    // Another ICM with the same tool does not inherit the failure.
    let other = world.dir.path().join("other-icm");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("icm.toml"), manifest("0.2.0")).unwrap();
    world.app().use_icm(&other).unwrap();
    assert!(!has_hint(&world));
    world.app().use_icm(&folder).unwrap();
    assert!(has_hint(&world));
}

#[test]
fn without_a_manifest_version_a_newer_program_is_kept_without_talk_of_pinning() {
    let world = World::new();
    world.icm(&manifest("0.2.0").replace("version = \"0.2.0\"\n", ""));
    world.http.get(
        &format!("https://github.com/{REPO}/releases/latest"),
        redirect(&format!("https://github.com/{REPO}/releases/tag/v0.2.0")),
    );
    world.fakecli(&world.env.bin_dir(), "twentycrm", "twentycrm 0.3.0");
    let report = world.app().install("twentycrm", false).unwrap();
    assert_eq!(report.action, Action::Unchanged);
    assert!(
        !report.message.contains("--pinned") && !report.message.contains("geprüft"),
        "{}",
        report.message
    );
}

#[test]
fn stale_staging_folders_are_cleared_on_install() {
    let world = World::new();
    world.icm(&manifest("0.2.0"));
    let stale = world.env.home.join(".icm/.w3d-staging-old");
    std::fs::create_dir_all(&stale).unwrap();
    std::fs::write(stale.join("half.tar.gz"), "x").unwrap();
    let two_hours_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 60 * 60);
    std::fs::File::open(&stale)
        .unwrap()
        .set_modified(two_hours_ago)
        .unwrap();
    good_release(&world, "0.2.0");
    world.app().install("twentycrm", false).unwrap();
    assert!(!stale.exists());
    assert!(staging_left(&world).is_empty());
}

#[test]
fn install_all_reports_an_unreadable_tool_as_failed() {
    let world = World::new();
    world.icm(&TWO.replace("bin = \"bexio\"\n", ""));
    good_release(&world, "0.2.0");
    let items = world.app().install_all(false).unwrap();
    let bexio = items.iter().find(|i| i.id == "bexio").unwrap();
    assert!(
        matches!(&bexio.result, ItemResult::Failed { error } if error.contains("bin")),
        "{:?}",
        bexio.result
    );
    assert!(items
        .iter()
        .any(|i| i.id == "twentycrm" && matches!(i.result, ItemResult::Done { .. })));
}

#[test]
fn update_all_skips_an_unreadable_tool() {
    let world = World::new();
    world.icm(&TWO.replace("bin = \"bexio\"\n", ""));
    world.fakecli(&world.env.bin_dir(), "twentycrm", "twentycrm 0.1.0");
    good_release(&world, "0.2.0");
    let status = world.app().status().unwrap();
    assert_eq!(
        status
            .tools
            .iter()
            .map(|t| (t.id.as_str(), t.update_waits))
            .collect::<Vec<_>>(),
        [("twentycrm", true), ("bexio", false), ("pim", false)]
    );
    let items = world.app().update_all().unwrap();
    assert_eq!(
        items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
        ["twentycrm"]
    );
}

#[test]
fn an_older_program_elsewhere_counts_as_a_waiting_update() {
    let world = World::new();
    world.icm(&manifest("0.2.0"));
    world.fakecli(&world.legacy_dir(), "twentycrm", "twentycrm 0.1.0");
    let status = world.app().status().unwrap();
    assert!(status.tools[0].update_waits);
    let newer = World::new();
    newer.icm(&manifest("0.2.0"));
    newer.fakecli(&newer.legacy_dir(), "twentycrm", "twentycrm 0.2.0");
    assert!(!newer.app().status().unwrap().tools[0].update_waits);
}
