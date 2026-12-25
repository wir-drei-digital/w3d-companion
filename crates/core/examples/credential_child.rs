//! Only for the tests (`tests/git_https.rs`): the helper `w3d cloud
//! git-credential` as a process of its own, as git starts it, but with a home,
//! a keychain and a Hub of the test. Where they are stands in the file
//! `<program>.test` beside it: home, keychain and port, a line each.
#[cfg(unix)]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(unix)]
fn main() {
    use common::cloud::{FileSecrets, ToHub};
    use std::io::Write;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let ["cloud", "git-credential", "--cloud", cloud, action] = args[..] else {
        panic!("called with {args:?}");
    };
    let program = std::env::current_exe().unwrap();
    let place = std::fs::read_to_string(common::sidecar(&program, "test")).unwrap();
    let place: Vec<&str> = place.lines().collect();
    let app = w3d_core::App::new(
        Box::new(common::FakeEnv::new(place[0].as_ref())),
        Box::new(ToHub {
            port: place[2].parse().unwrap(),
        }),
        Box::new(common::RecordOnlyRunner::new("")),
        Box::new(FileSecrets(place[1].into())),
    );
    let answer = app.git_credential(action, Some(cloud), &mut std::io::stdin().lock());
    eprint!("{}", answer.stderr);
    let _ = std::io::stdout().write_all(answer.stdout.expose().as_bytes());
}

#[cfg(not(unix))]
fn main() {}
