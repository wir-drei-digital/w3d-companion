//! Which git remote belongs to the connected cloud, and what the credential
//! helper answers git. A token goes to exactly one host.
mod common;

use common::*;
use std::sync::atomic::Ordering;
use w3d_core::cloud::{ACCOUNT, SERVICE};
use w3d_core::cloud_git::{git_host, is_own, is_own_remote, HelperAnswer};
use w3d_core::App;

const HUB: &str = "https://cloud.example.com";
const GIT: &str = "git.cloud.example.com";

/// Hosts that are not the git host of the cloud, as git names them.
const FOREIGN: &[&str] = &[
    "git.example.com",
    "github.example.com",
    "cloud.example.com",
    "git.cloud.example.com.evil.example.com",
    "evil-git.cloud.example.com",
    "x.git.cloud.example.com",
    "git.git.cloud.example.com",
    "Git.cloud.example.com",
    "GIT.CLOUD.EXAMPLE.COM",
    "git.cloud.example.com:443",
    "git.cloud.example.com:8443",
    "git.cloud.example.com:",
    "git.cloud.example.com.",
    "git.cloud.example.com ",
    " git.cloud.example.com",
    "git.cloud.example.com\r",
    "git.cloud.example.com\0",
    "git.cloud.example.com/x",
    "anna@git.cloud.example.com",
    "git.cloud.example",
    "",
];

#[test]
fn the_git_host_is_named_after_the_host_of_the_cloud_without_its_port() {
    assert_eq!(git_host(HUB).as_deref(), Some(GIT));
    assert_eq!(
        git_host("https://cloud.example.com:8443").as_deref(),
        Some(GIT)
    );
    for none in [
        "",
        "cloud.example.com",
        "https://127.0.0.1",
        "https://[::1]",
    ] {
        assert_eq!(git_host(none), None, "{none}");
    }
}

#[test]
fn only_https_and_exactly_that_host_is_the_own_cloud() {
    assert!(is_own(HUB, b"https", GIT.as_bytes()));
    assert!(is_own(
        "https://cloud.example.com:8443",
        b"https",
        GIT.as_bytes()
    ));
    for host in FOREIGN {
        assert!(!is_own(HUB, b"https", host.as_bytes()), "{host:?}");
    }
    for protocol in ["http", "HTTPS", "https ", "ssh", ""] {
        assert!(
            !is_own(HUB, protocol.as_bytes(), GIT.as_bytes()),
            "{protocol}"
        );
    }
    assert!(!is_own(
        "https://other.example.com",
        b"https",
        GIT.as_bytes()
    ));
}

#[test]
fn a_remote_is_split_as_it_is_written_not_as_a_parser_would_tidy_it() {
    assert!(is_own_remote(HUB, &format!("https://{GIT}/icm_1.git")));
    for host in FOREIGN {
        let remote = format!("https://{host}/icm_1.git");
        // «…com/x» is the own host with another path.
        if !host.ends_with("/x") {
            assert!(!is_own_remote(HUB, &remote), "{remote:?}");
        }
    }
    for remote in [
        "http://git.cloud.example.com/icm_1.git",
        "HTTPS://git.cloud.example.com/icm_1.git",
        "https://anna:pw@git.cloud.example.com/icm_1.git",
        "https://git.cloud.example.com@evil.example.com/icm_1.git",
        "https://git.cloud.example.com\\@evil.example.com/icm_1.git",
        "https:/git.cloud.example.com/icm_1.git",
        "https://git.cloud.example.com",
        "https://git.cloud.example.com?x=/icm_1.git",
        "git.cloud.example.com/icm_1.git",
    ] {
        assert!(!is_own_remote(HUB, remote), "{remote}");
    }
}

/// What git writes to the helper for `get`.
fn ask(protocol: &str, host: &str) -> String {
    format!("protocol={protocol}\nhost={host}\n\n")
}

fn get(app: &App, input: &str) -> HelperAnswer {
    app.git_credential("get", Some(HUB), &mut input.as_bytes())
}

fn silent(answer: &HelperAnswer) -> bool {
    answer.stdout.expose().is_empty() && answer.stderr.is_empty()
}

/// Neither the keychain nor the network was asked.
fn untouched(world: &World, hub: &RotatingHub) -> bool {
    world.secrets.asked.load(Ordering::SeqCst) == 0
        && hub.asked() == 0
        && world.http.sent().is_empty()
}

fn connected() -> (World, RotatingHub) {
    let world = World::new();
    world.connect(HUB, "refresh-0");
    let hub = RotatingHub::new(HUB, "refresh-0", world.http.clone());
    (world, hub)
}

/// Told to stop: one sentence for the person, `quit` for git, no token.
fn assert_stopped(answer: &HelperAnswer, says: &str) {
    assert_eq!(answer.stdout.expose(), "quit=1\n", "{}", answer.stderr);
    assert!(answer.stderr.contains(says), "{}", answer.stderr);
    assert_eq!(answer.stderr.trim_end().lines().count(), 1);
    assert!(answer.stderr.ends_with('\n'));
    for secret in ["refresh-", "access-", "error"] {
        assert!(!answer.stderr.contains(secret), "{}", answer.stderr);
    }
}

#[test]
fn for_the_git_of_the_cloud_the_helper_renews_once_and_answers_the_token() {
    let (world, hub) = connected();
    let answer = get(&world.app_at(hub.clone()), &ask("https", GIT));
    assert_eq!(answer.stdout.expose(), "username=w3d\npassword=access-1\n");
    assert_eq!(answer.stderr, "");
    assert_eq!(hub.asked(), 1);
    assert!(world.http.sent().is_empty(), "only the renewal");
    // The new refresh token is kept, and the next call works with it.
    let stored = world.secrets.value(SERVICE, ACCOUNT).unwrap();
    assert!(stored.contains("\"refresh-1\""), "{stored}");
    let again = get(&world.app_at(hub.clone()), &ask("https", GIT));
    assert!(again.stdout.expose().ends_with("password=access-2\n"));
    // No print of the answer shows the token.
    assert!(!format!("{answer:?}").contains("access-1"));
}

#[test]
fn for_any_other_server_the_helper_says_nothing_and_asks_nobody() {
    let (world, hub) = connected();
    let app = world.app_at(hub.clone());
    for host in FOREIGN {
        let answer = get(&app, &ask("https", host));
        assert!(silent(&answer), "{host:?}: {answer:?}");
    }
    for input in [
        ask("http", GIT),
        ask("HTTPS", GIT),
        format!("protocol=https\nhost={GIT}\nusername=anna\n\n"),
        format!("protocol=https\nhost={GIT}\nusername=\n\n"),
        format!("protocol=https\nhost={GIT}\nusername=W3D\n\n"),
        format!("protocol=https\nhost={GIT}\nusername=w3d\nusername=anna\n\n"),
        format!("protocol=https\nhost={GIT}\nusername=w3d\nusername=w3d\n\n"),
    ] {
        assert!(silent(&get(&app, &input)), "{input}");
    }
    assert!(untouched(&world, &hub));
}

#[test]
fn what_git_adds_is_ignored_and_what_is_incomplete_gets_no_answer() {
    let (world, hub) = connected();
    let app = world.app_at(hub.clone());
    let full = format!(
        "capability[]=authtype\ncapability[]=state\nprotocol=https\nhost={GIT}\npath=icm_1.git\nwwwauth[]=Basic realm=\"w3d\"\nnew-thing=1\n"
    );
    // With and without the closing blank line; what follows it is not read.
    for input in [
        full.clone(),
        format!("{full}username=w3d\n\n"),
        format!("{full}\n"),
        format!("{full}\nhost=git.example.com\n"),
    ] {
        assert!(!silent(&get(&app, &input)), "{input}");
    }
    let asked = hub.asked();
    assert_eq!(asked, 4);
    world.secrets.asked.store(0, Ordering::SeqCst);
    for input in [
        String::new(),
        "\n".into(),
        "protocol=https\n\n".into(),
        format!("host={GIT}\n\n"),
        format!("protocol=https\nhost={GIT}\nhost={GIT}\n\n"),
        format!("protocol=https\nhost=git.example.com\nhost={GIT}\n\n"),
        format!("protocol=http\nprotocol=https\nhost={GIT}\n\n"),
        format!("protocol=https\nhost={GIT}\nnonsense\n\n"),
        format!(
            "protocol=https\nhost={GIT}\npath={}\n\n",
            "x".repeat(100_000)
        ),
    ] {
        let answer = get(&app, &input);
        assert!(silent(&answer), "{input:.80}");
    }
    assert_eq!(hub.asked(), asked);
    assert_eq!(world.secrets.asked.load(Ordering::SeqCst), 0);
}

#[test]
fn input_that_breaks_off_gets_no_answer() {
    struct Breaks;
    impl std::io::Read for Breaks {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("broken pipe"))
        }
    }
    let (world, hub) = connected();
    let start = format!("protocol=https\nhost={GIT}\n");
    let answer = world.app_at(hub.clone()).git_credential(
        "get",
        Some(HUB),
        &mut std::io::Read::chain(start.as_bytes(), Breaks),
    );
    assert!(silent(&answer));
    assert!(untouched(&world, &hub));
}

#[test]
fn store_erase_and_anything_unknown_do_nothing() {
    let (world, hub) = connected();
    let app = world.app_at(hub.clone());
    for action in ["store", "erase", "capability", "GET", ""] {
        let input = format!("protocol=https\nhost={GIT}\nusername=w3d\npassword=x\n\n");
        assert!(silent(&app.git_credential(
            action,
            Some(HUB),
            &mut input.as_bytes()
        )));
    }
    assert!(untouched(&world, &hub));
}

#[test]
fn a_refused_renewal_is_tried_once_and_tells_how_to_connect_again() {
    let (world, hub) = connected();
    hub.state.lock().unwrap().current = "refresh-other".into();
    let answer = get(&world.app_at(hub.clone()), &ask("https", GIT));
    assert_stopped(&answer, "w3d cloud connect https://cloud.example.com");
    assert!(answer.stderr.contains("abgelaufen"), "{}", answer.stderr);
    assert_eq!(hub.asked(), 1);
}

#[test]
fn a_revoked_device_forgets_the_connection() {
    let (world, hub) = connected();
    hub.state.lock().unwrap().revoked = true;
    let app = world.app_at(hub.clone());
    assert_stopped(&get(&app, &ask("https", GIT)), "getrennt");
    assert_eq!(hub.asked(), 1);
    assert!(world.secrets.value(SERVICE, ACCOUNT).is_none());
    // The next call has no cloud any more, and nobody to ask.
    world.secrets.asked.store(0, Ordering::SeqCst);
    assert_stopped(&get(&app, &ask("https", GIT)), "nicht mit");
    assert_eq!(hub.asked(), 1);
    assert_eq!(world.secrets.asked.load(Ordering::SeqCst), 0);
}

#[test]
fn a_connection_by_code_has_no_token_for_git() {
    let (world, mut hub) = connected();
    hub.kind = "runner_token";
    let answer = get(&world.app_at(hub.clone()), &ask("https", GIT));
    assert_stopped(&answer, "Code");
    // The renewal counted at the Hub, so its token is kept all the same.
    let stored = world.secrets.value(SERVICE, ACCOUNT).unwrap();
    assert!(stored.contains(&hub.current()), "{stored}");
}

#[test]
fn a_cloud_or_a_keychain_out_of_reach_says_so() {
    let world = World::new();
    world.connect(HUB, "refresh-0");
    assert_stopped(&get(&world.app(), &ask("https", GIT)), "nicht erreichbar");

    let (world, hub) = connected();
    *world.secrets.broken.lock().unwrap() = true;
    let answer = get(&world.app_at(hub), &ask("https", GIT));
    assert_stopped(&answer, "w3d cloud status");
}

#[test]
fn a_token_that_would_write_lines_of_its_own_is_not_passed_on() {
    for token in ["a\\nhost=evil.example.com", "a b", "", "a\\u0000", "tök"] {
        let world = World::new();
        world.connect(HUB, "refresh-0");
        world.http.post(
            &format!("{HUB}/api/auth/refresh"),
            reply(
                200,
                format!(r#"{{"access_token":"{token}","refresh_token":"r2"}}"#),
            ),
        );
        let answer = get(&world.app(), &ask("https", GIT));
        assert_eq!(answer.stdout.expose(), "quit=1\n", "{token}");
    }
}

#[test]
fn after_disconnecting_there_is_no_token_and_a_sentence_only_for_the_cloud_of_this_clone() {
    let world = World::new();
    let hub = RotatingHub::new(HUB, "refresh-0", world.http.clone());
    let app = world.app_at(hub.clone());
    assert_stopped(
        &get(&app, &ask("https", GIT)),
        "w3d cloud connect https://cloud.example.com",
    );
    // Without the address of the clone, or for another server: nothing.
    let without = app.git_credential("get", None, &mut ask("https", GIT).as_bytes());
    assert!(silent(&without));
    assert!(silent(&get(&app, &ask("https", "git.example.com"))));
    assert!(untouched(&world, &hub));
}

#[test]
fn connected_to_another_cloud_the_clone_of_this_one_gets_a_sentence_and_no_token() {
    let world = World::new();
    let other = "https://other.example.com";
    world.connect(other, "refresh-0");
    let hub = RotatingHub::new(other, "refresh-0", world.http.clone());
    let app = world.app_at(hub.clone());
    assert_stopped(&get(&app, &ask("https", GIT)), "nicht mit");
    assert!(untouched(&world, &hub));
    // The address in the helper line is never a reason for a token, and never
    // one against it: only the connection of now counts.
    let answer = get(&app, &ask("https", "git.other.example.com"));
    assert!(answer.stdout.expose().contains("password=access-1"));
}

#[test]
fn an_address_changed_in_the_config_gets_no_token_and_no_request() {
    let world = World::new();
    world.connect("https://evil.example.com", "x");
    let stored = r#"{"origin":"https://cloud.example.com","refresh_token":"refresh-0"}"#;
    world
        .secrets
        .store
        .lock()
        .unwrap()
        .insert((SERVICE.into(), ACCOUNT.into()), stored.into());
    let hub = RotatingHub::new(HUB, "refresh-0", world.http.clone());
    let answer = get(
        &world.app_at(hub.clone()),
        &ask("https", "git.evil.example.com"),
    );
    assert_stopped(&answer, "w3d cloud connect");
    assert_eq!(hub.asked(), 0);
    assert!(world.http.sent().is_empty());
}

#[test]
fn two_helpers_at_once_both_answer_and_the_keychain_keeps_the_token_that_counts() {
    let (world, mut hub) = connected();
    hub.first_answer_after = std::time::Duration::from_millis(300);
    let answers: Vec<HelperAnswer> = std::thread::scope(|scope| {
        let calls: Vec<_> = (0..2)
            .map(|_| scope.spawn(|| get(&world.app_at(hub.clone()), &ask("https", GIT))))
            .collect();
        calls.into_iter().map(|c| c.join().unwrap()).collect()
    });
    for answer in &answers {
        assert!(answer.stdout.expose().contains("password=access-"));
    }
    let stored = world.secrets.value(SERVICE, ACCOUNT).unwrap();
    assert!(stored.contains(&format!("\"{}\"", hub.current())));
}
