use std::{
    fs, iter,
    path::Path,
    sync::{Arc, Barrier},
    thread,
    time::Instant,
};
#[cfg(unix)]
use std::{
    io::{Read as _, Write as _},
    os::unix::net::UnixListener,
};

use async_channel::Receiver;

use super::{
    Acquire, InstanceGuard, LOCK_FILE, OLD_ENDPOINT_FILE, RepeatLaunch, Request, Requests,
    STARTUP_TIMEOUT, acquire, platform::ask,
};
use crate::cli::Task;

const SHOW: RepeatLaunch = RepeatLaunch::Ask(Request::Show);

fn first(profile: &Path) -> (InstanceGuard, Receiver<Request>) {
    match acquire(profile, SHOW).unwrap() {
        Acquire::Primary { guard, requests } => (guard, requests),
        Acquire::AlreadyRunning => panic!("the first start should own the profile"),
    }
}

fn is_running(profile: &Path, repeat: RepeatLaunch) -> bool {
    matches!(acquire(profile, repeat).unwrap(), Acquire::AlreadyRunning)
}

#[test]
fn a_second_start_asks_the_first_one_until_that_ends() {
    let profile = tempfile::tempdir().unwrap();
    let (guard, requests) = first(profile.path());
    let recording = Request::Start(Task::Recording);

    for request in [Request::Show, recording] {
        assert!(is_running(profile.path(), RepeatLaunch::Ask(request)));
        assert_eq!(requests.recv_blocking(), Ok(request));
    }

    drop(guard);
    assert!(requests.is_closed(), "the listener has ended");
    assert!(ask(profile.path(), Request::Show).is_err());
    assert!(!is_running(profile.path(), SHOW));
}

#[test]
fn only_the_same_request_in_a_row_is_merged_and_never_a_recording() {
    let (queue, arrived) = async_channel::unbounded();
    let mut requests = Requests::new(queue);
    let recording = Request::Start(Task::Recording);
    let region = Request::Start(Task::Region);
    let asked = [Request::Show, region, region, recording, recording, region];
    let expected = [Request::Show, region, recording, recording, region];

    for request in asked {
        assert!(requests.pass_on(request));
    }

    assert_eq!(
        iter::from_fn(|| arrived.try_recv().ok()).collect::<Vec<_>>(),
        expected
    );

    // Whoever asks for the same later wants it once more.
    assert!(requests.pass_on(region));
    assert_eq!(arrived.try_recv(), Ok(region));
}

/// The address of a socket has only room for about a hundred bytes.
#[test]
fn a_profile_with_a_long_path_can_be_asked_as_well() {
    let folder = tempfile::tempdir().unwrap();
    let [profile, other] = ["a", "b"].map(|end| folder.path().join("long".repeat(50) + end));
    let (guard, requests) = first(&profile);
    let (_other_guard, other_requests) = first(&other);

    assert!(is_running(&profile, SHOW));
    assert_eq!(requests.recv_blocking(), Ok(Request::Show));
    assert!(other_requests.try_recv().is_err());

    drop(guard);
    assert!(requests.is_closed(), "the listener has ended");
    assert!(!is_running(&profile, SHOW));
}

#[test]
fn a_start_in_the_background_asks_for_nothing() {
    let profile = tempfile::tempdir().unwrap();
    let (_guard, requests) = first(profile.path());

    assert!(is_running(profile.path(), RepeatLaunch::KeepHidden));
    assert!(requests.try_recv().is_err());
}

#[test]
fn what_a_crash_or_an_older_version_left_behind_is_no_obstacle() {
    let profile = tempfile::tempdir().unwrap();

    for file in ["instance.sock", "instance.name", OLD_ENDPOINT_FILE] {
        fs::write(profile.path().join(file), []).unwrap();
    }

    let (_guard, requests) = first(profile.path());

    assert!(!profile.path().join(OLD_ENDPOINT_FILE).exists());
    assert!(is_running(profile.path(), SHOW));
    assert_eq!(requests.recv_blocking(), Ok(Request::Show));
}

/// It holds the same lock, but cannot understand any request.
#[test]
fn an_older_version_that_runs_is_named_at_once() {
    let profile = tempfile::tempdir().unwrap();
    let lock = fs::File::create(profile.path().join(LOCK_FILE)).unwrap();

    lock.lock().unwrap();
    fs::write(profile.path().join(OLD_ENDPOINT_FILE), []).unwrap();

    for repeat in [SHOW, RepeatLaunch::KeepHidden, RepeatLaunch::RequireProxy] {
        let started = Instant::now();
        let Err(error) = acquire(profile.path(), repeat) else {
            panic!("{repeat:?} should not go on");
        };

        assert!(
            error.to_string().contains("an older version of ShareR"),
            "{error}"
        );
        assert!(started.elapsed() < STARTUP_TIMEOUT);
    }
}

#[test]
fn simultaneous_launches_elect_exactly_one_primary() {
    let profile = tempfile::tempdir().unwrap();
    let barrier = Arc::new(Barrier::new(8));
    let results = thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let barrier = Arc::clone(&barrier);
                let path = profile.path();

                scope.spawn(move || {
                    barrier.wait();
                    acquire(path, SHOW).unwrap()
                })
            })
            .collect();

        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect::<Vec<_>>()
    });

    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, Acquire::Primary { .. }))
            .count(),
        1
    );
}

/// Of two starts, the second one ends the recording of the first one.
#[test]
fn every_one_of_simultaneous_starts_is_heard() {
    const STARTS: usize = 8;

    let profile = tempfile::tempdir().unwrap();
    let (_guard, requests) = first(profile.path());
    let recording = Request::Start(Task::Recording);
    let barrier = Barrier::new(STARTS);

    thread::scope(|scope| {
        for _ in 0..STARTS {
            scope.spawn(|| {
                barrier.wait();
                assert!(is_running(profile.path(), RepeatLaunch::Ask(recording)));
            });
        }
    });

    assert_eq!(
        iter::from_fn(|| requests.try_recv().ok()).collect::<Vec<_>>(),
        [recording; STARTS]
    );
}

/// The request can still be carried out, and a second one would undo or repeat it.
#[test]
#[cfg(unix)]
fn a_task_is_asked_for_only_once_if_no_answer_comes() {
    let profile = tempfile::tempdir().unwrap();
    let lock = fs::File::create(profile.path().join(LOCK_FILE)).unwrap();
    let socket = UnixListener::bind(profile.path().join("instance.sock")).unwrap();
    let recording = Request::Start(Task::Recording);
    let region = Request::Start(Task::Region);

    lock.lock().unwrap();

    let instance = thread::spawn(move || {
        [false, false, true, false, true].map(|answers| {
            let (mut start, _) = socket.accept().unwrap();
            let mut question = [0];

            start.read_exact(&mut question).unwrap();

            if answers {
                start.write_all(&question).unwrap();
            }

            // Closing the connection would say that nobody carries it out.
            (Request::from_code(question[0]).unwrap(), start)
        })
    });

    for request in [recording, region] {
        let Err(error) = acquire(profile.path(), RepeatLaunch::Ask(request)) else {
            panic!("nobody has confirmed {request:?}");
        };

        assert!(error.to_string().contains("has not confirmed"), "{error}");
    }

    // Another start is a wish of its own, and the window can be asked for twice.
    assert!(is_running(profile.path(), RepeatLaunch::Ask(region)));
    assert!(is_running(profile.path(), SHOW));
    assert_eq!(
        instance.join().unwrap().map(|(request, _)| request),
        [recording, region, region, Request::Show, Request::Show]
    );
}

#[test]
fn a_proxy_for_the_whole_session_is_never_silently_ignored() {
    let profile = tempfile::tempdir().unwrap();
    let (_guard, requests) = first(profile.path());

    assert!(acquire(profile.path(), RepeatLaunch::RequireProxy).is_err());
    assert!(requests.try_recv().is_err());
}
