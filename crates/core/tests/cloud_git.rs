//! Which git remote belongs to the connected cloud, and what the credential
//! helper answers git. A token goes to exactly one host.
mod common;

use w3d_core::cloud_git::{git_host, is_own, is_own_remote};

const HUB: &str = "https://cloud.example.com";
const GIT: &str = "git.cloud.example.com";

/// Hosts that are not the git host of the cloud, as git names them.
const FOREIGN: &[&str] = &[
    "git.example.com",
    "github.example.com",
    "cloud.example.com",
    "git.cloud.example.com.evil.example",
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
        "https://git.cloud.example.com@evil.example/icm_1.git",
        "https://git.cloud.example.com\\@evil.example/icm_1.git",
        "https:/git.cloud.example.com/icm_1.git",
        "https://git.cloud.example.com",
        "https://git.cloud.example.com?x=/icm_1.git",
        "git.cloud.example.com/icm_1.git",
    ] {
        assert!(!is_own_remote(HUB, remote), "{remote}");
    }
}
