mod common;

use common::*;
use w3d_core::path::{ensure, PathChange, MARKER};
use w3d_core::ports::Os;

#[test]
fn mac_adds_one_marked_line_to_the_profile() {
    let world = World::new();
    let profile = world.env.home.join(".zprofile");
    std::fs::write(&profile, "export EDITOR=vim").unwrap();
    assert_eq!(
        ensure(&world.env),
        PathChange::AddedToProfile {
            file: profile.clone()
        }
    );
    let text = std::fs::read_to_string(&profile).unwrap();
    assert!(text.starts_with("export EDITOR=vim\n"), "{text}");
    assert!(text.contains(MARKER));
    assert!(text.contains("export PATH=\"$HOME/.icm/bin:$PATH\""));

    assert_eq!(
        ensure(&world.env),
        PathChange::AlreadyInProfile {
            file: profile.clone()
        }
    );
    assert_eq!(
        std::fs::read_to_string(&profile)
            .unwrap()
            .matches(MARKER)
            .count(),
        1
    );
}

#[test]
fn a_missing_profile_is_created() {
    let world = World::new();
    assert!(matches!(
        ensure(&world.env),
        PathChange::AddedToProfile { .. }
    ));
    assert!(world.env.home.join(".zprofile").is_file());
}

#[test]
fn nothing_is_added_when_the_folder_is_already_in_the_path() {
    let world = World::new();
    world.env.path.lock().unwrap().push(world.env.bin_dir());
    assert_eq!(ensure(&world.env), PathChange::AlreadyThere);
    assert!(!world.env.home.join(".zprofile").exists());
}

#[test]
fn windows_puts_the_folder_first_in_the_user_path_once() {
    let mut world = World::new();
    world.env.os = Os::Windows;
    *world.env.user_path.lock().unwrap() = vec!["C:\\Tools".into()];
    assert_eq!(ensure(&world.env), PathChange::AddedToUserPath);
    let entries = world.env.user_path.lock().unwrap().clone();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0], world.env.bin_dir().to_string_lossy());
    assert_eq!(entries[1], "C:\\Tools");

    assert_eq!(ensure(&world.env), PathChange::AlreadyThere);
    assert_eq!(world.env.user_path.lock().unwrap().len(), 2);
    assert!(!world.env.home.join(".zprofile").exists());
}

#[test]
fn a_marker_left_without_its_line_gets_the_line_again() {
    let world = World::new();
    let profile = world.env.home.join(".zprofile");
    let before = format!("export EDITOR=vim\n\n{MARKER}\n");
    std::fs::write(&profile, &before).unwrap();
    assert!(matches!(
        ensure(&world.env),
        PathChange::AddedToProfile { .. }
    ));
    let text = std::fs::read_to_string(&profile).unwrap();
    assert!(text.starts_with(&before), "appended, not rewritten: {text}");
    assert!(text.contains("export PATH=\"$HOME/.icm/bin:$PATH\""));
    assert_eq!(text.matches(MARKER).count(), 1, "one marker only: {text}");
    assert!(
        text.ends_with(&format!("{MARKER}\nexport PATH=\"$HOME/.icm/bin:$PATH\"\n")),
        "{text}"
    );
    assert!(matches!(
        ensure(&world.env),
        PathChange::AlreadyInProfile { .. }
    ));
}

#[cfg(unix)]
#[test]
fn a_read_only_profile_is_left_alone_with_a_reason() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new();
    let profile = world.env.home.join(".zprofile");
    std::fs::write(&profile, "export EDITOR=vim\n").unwrap();
    std::fs::set_permissions(&profile, std::fs::Permissions::from_mode(0o444)).unwrap();
    let change = ensure(&world.env);
    std::fs::set_permissions(&profile, std::fs::Permissions::from_mode(0o644)).unwrap();
    match change {
        PathChange::Failed { reason } => assert!(reason.contains("nicht schreibbar"), "{reason}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        std::fs::read_to_string(&profile).unwrap(),
        "export EDITOR=vim\n"
    );
}
