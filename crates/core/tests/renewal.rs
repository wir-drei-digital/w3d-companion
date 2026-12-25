//! The refresh token rotates: two renewals at once must never leave the dead
//! one in the keychain. Each `App` here stands for a process of its own.
mod common;

use common::*;
use std::time::Duration;
use w3d_core::cloud::{CloudStatus, ACCOUNT, SERVICE};

const HUB: &str = "https://cloud.example.com";

fn status_of(world: &World, hub: &RotatingHub) -> CloudStatus {
    world.app_at(hub.clone()).cloud_status().unwrap()
}

#[test]
fn two_renewals_at_once_leave_the_token_that_counts_in_the_keychain() {
    let world = World::new();
    world.connect(HUB, "refresh-0");
    let mut hub = RotatingHub::new(HUB, "refresh-0", world.http.clone());
    // The first answer is slow: without a lock the second renewal overtakes
    // it, kills it at the Hub, and the slow one then overwrites the good one.
    hub.first_answer_after = Duration::from_millis(400);
    std::thread::scope(|scope| {
        let first = scope.spawn(|| status_of(&world, &hub));
        while hub.asked() == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        let second = scope.spawn(|| status_of(&world, &hub));
        for status in [first.join().unwrap(), second.join().unwrap()] {
            assert!(
                matches!(status, CloudStatus::Connected { .. })
                    || matches!(status, CloudStatus::Unreachable { .. }),
                "{status:?}"
            );
        }
    });
    assert_eq!(hub.asked(), 2);
    let stored = world.secrets.value(SERVICE, ACCOUNT).unwrap();
    assert!(
        stored.contains(&format!("\"{}\"", hub.current())),
        "in the keychain: {stored}, at the Hub: {}",
        hub.current()
    );
}

/// Holds the lock file as another process would, from its own open file.
fn lock_file(world: &World) -> std::fs::File {
    let path = world.env.home.join("config/w3d/cloud.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .unwrap();
    file.lock().unwrap();
    file
}

#[test]
fn while_another_program_holds_the_lock_nothing_touches_the_token() {
    let world = World::new();
    world.connect(HUB, "refresh-0");
    let hub = RotatingHub::new(HUB, "refresh-0", world.http.clone());
    let _held = lock_file(&world);
    let app = || {
        world
            .app_at(hub.clone())
            .with_lock_wait(Duration::from_millis(50))
    };
    for error in [
        app().cloud_status().unwrap_err(),
        app().cloud_disconnect().unwrap_err(),
    ] {
        assert!(
            error.to_string().contains("Ein anderes Programm"),
            "{error}"
        );
    }
    assert_eq!(hub.asked(), 0);
    assert!(world.http.sent().is_empty());
    assert_eq!(
        world
            .secrets
            .asked
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
}

#[test]
fn a_new_connection_waits_for_a_renewal_that_still_runs() {
    let world = World::new();
    world.connect(HUB, "refresh-0");
    let mut hub = RotatingHub::new(HUB, "refresh-0", world.http.clone());
    hub.first_answer_after = Duration::from_millis(300);
    world.http.post(
        &format!("{HUB}/api/auth/device/start"),
        reply(200, r#"{"user_code":"ABCD-EFGH","device_code":"dev-123"}"#),
    );
    world.http.post(
        &format!("{HUB}/api/auth/device/poll"),
        reply(
            200,
            r#"{"runner_token":"rt","refresh_token":"refresh-new"}"#,
        ),
    );
    std::thread::scope(|scope| {
        let renewing = scope.spawn(|| status_of(&world, &hub));
        while hub.asked() == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        let app = world.app();
        app.cloud_connect(HUB).unwrap();
        app.cloud_poll().unwrap();
        renewing.join().unwrap();
    });
    let stored = world.secrets.value(SERVICE, ACCOUNT).unwrap();
    assert!(stored.contains("refresh-new"), "{stored}");
}

#[test]
fn a_revoked_renewal_forgets_the_connection_without_locking_twice() {
    let world = World::new();
    world.connect(HUB, "refresh-0");
    let hub = RotatingHub::new(HUB, "refresh-0", world.http.clone());
    hub.state.lock().unwrap().revoked = true;
    let app = world
        .app_at(hub.clone())
        .with_lock_wait(Duration::from_millis(50));
    assert!(matches!(
        app.cloud_status().unwrap(),
        CloudStatus::Revoked { .. }
    ));
    assert!(world.secrets.value(SERVICE, ACCOUNT).is_none());
    assert_eq!(app.cloud_status().unwrap(), CloudStatus::NotConnected);
}

#[test]
fn an_answer_lost_on_the_way_is_asked_for_once_more() {
    for lost in [
        Lost::Connection,
        Lost::Body,
        Lost::Proxy(502),
        Lost::Proxy(504),
    ] {
        let world = World::new();
        world.connect(HUB, "refresh-0");
        let mut hub = RotatingHub::new(HUB, "refresh-0", world.http.clone());
        hub.lost = vec![lost];
        let status = status_of(&world, &hub);
        assert!(
            matches!(status, CloudStatus::Connected { .. })
                || matches!(status, CloudStatus::Unreachable { .. }),
            "{status:?}"
        );
        assert_eq!(hub.asked(), 2, "{lost:?}");
        let stored = world.secrets.value(SERVICE, ACCOUNT).unwrap();
        assert!(
            stored.contains(&format!("\"{}\"", hub.current())),
            "{lost:?}: in the keychain: {stored}, at the Hub: {}",
            hub.current()
        );
        // And the next renewal works with it.
        status_of(&world, &hub);
        assert_eq!(hub.asked(), 3);
        assert_eq!(hub.state.lock().unwrap().access.len(), 3);
    }
}

#[test]
fn after_two_lost_answers_it_gives_up_and_keeps_what_it_has() {
    for lost in [
        [Lost::Connection, Lost::Body],
        [Lost::Proxy(502), Lost::Proxy(502)],
        [Lost::Proxy(504), Lost::Connection],
    ] {
        let world = World::new();
        world.connect(HUB, "refresh-0");
        let mut hub = RotatingHub::new(HUB, "refresh-0", world.http.clone());
        hub.lost = lost.to_vec();
        let status = status_of(&world, &hub);
        assert!(
            matches!(status, CloudStatus::Unreachable { .. }),
            "{lost:?}: {status:?}"
        );
        assert_eq!(hub.asked(), 2, "{lost:?}");
        let stored = world.secrets.value(SERVICE, ACCOUNT).unwrap();
        assert!(stored.contains("\"refresh-0\""), "{lost:?}: {stored}");
    }
}

/// All but 502 and 504, which come from a proxy before the Hub.
#[test]
fn a_whole_answer_of_the_hub_is_asked_for_once() {
    let url = format!("{HUB}/api/auth/refresh");
    for (status, body) in [
        (401, r#"{"error":"refused"}"#),
        (401, r#"{"error":"revoked"}"#),
        (401, ""),
        (429, "busy"),
        (500, ""),
        (503, "busy"),
        (200, "not json"),
        (200, r#"{"access_token":"at"}"#),
    ] {
        let world = World::new();
        world.connect(HUB, "refresh-0");
        world.http.post(&url, reply(status, body));
        world.app().cloud_status().unwrap();
        assert_eq!(world.http.count(&url), 1, "{status} {body}");
    }
}

/// The limits of both tries together stay below the time others wait for the
/// lock, and well below the minute the Hub still takes the token before. The
/// lookup of the name has no limit in ureq and comes on top.
#[test]
fn both_tries_fit_into_the_wait_for_the_lock() {
    let world = World::new();
    world.connect(HUB, "refresh-0");
    world.app().cloud_status().unwrap();
    let sent = world.http.sent();
    assert_eq!(sent.len(), 2);
    let all: Duration = sent.iter().map(|s| s.timeout.unwrap()).sum();
    assert_eq!(all, Duration::from_secs(40));
    assert!(all < w3d_core::lock::LOCK_WAIT);
}
