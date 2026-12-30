use std::{
    mem,
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
    time::Instant,
};

use image::RgbaImage;
use sharer::{
    capture::CapturedScreen,
    config::AppConfig,
    history::HistoryEntry,
    presentation::by_system,
    storage::PlatformStorage,
    upload::{UploadCancellation, UploadPayload, UploaderKind},
};

use crate::{
    app::{
        desktop::{DesktopEvent, Effect, Restart},
        ffmpeg_setup::EncoderEvent,
        job::{
            FailureStage, JobCallbacks, JobResult, JobSource, ProcessedUpload, UploadProgress,
            history_writer, process_job_with_history,
        },
        quitting::{LAST_MOMENTS, Quitting},
        region::RegionRequest,
        result::SAVED,
        state::{EncoderPhase, Failure, SelectionPurpose, WindowPresence, Work},
        tests::support::{Fixture, UNSAVED, custom_upload, prepared_capture, processed},
    },
    cli::Task,
    single_instance::Request,
};

const NONE: [&str; 0] = [];
const HOST: &str = "https://private.example/upload";

/// The drive is full, and the worker gives the capture back.
fn refuse(fixture: &mut Fixture, name: &str) {
    give_back(fixture, name, FailureStage::Save);
}

/// Nothing has taken the capture. `stage` is where the worker has given up.
fn give_back(fixture: &mut Fixture, name: &str, stage: FailureStage) {
    let capture = UploadPayload::from_bytes(
        name.as_bytes().to_vec(),
        name.to_owned(),
        "image/png".to_owned(),
    );

    give_payload_back(fixture, capture, stage);
}

fn give_payload_back(fixture: &mut Fixture, payload: UploadPayload, stage: FailureStage) {
    fixture.desktop.handle(
        DesktopEvent::Job(JobResult::Error {
            failure: Failure::new(stage, "This drive is full"),
            payload: Some(Box::new(payload)),
        }),
        Instant::now(),
    );
}

fn with_held_captures(names: &[&str]) -> Fixture {
    let mut fixture = Fixture::new();

    for name in names {
        refuse(&mut fixture, name);
    }

    assert_eq!(held(&fixture), names);
    fixture.effects();

    fixture
}

fn with_held_capture() -> Fixture {
    with_held_captures(&["capture.png"])
}

/// The names of the captures in memory. The bytes of each of them belong to its name.
fn held(fixture: &Fixture) -> Vec<&str> {
    let names = fixture.desktop.state.held.iter();
    let names = names.map(|file| file.name.as_str()).collect::<Vec<_>>();
    let captures = fixture.desktop.held.iter();

    assert_eq!(
        captures
            .map(|file| file.payload.filename.as_str())
            .collect::<Vec<_>>(),
        names
    );

    names
}

/// The capture that the worker has got, and that is not in memory twice.
fn sent(fixture: &Fixture) -> UploadPayload {
    match fixture.jobs.try_recv().unwrap().source {
        // The user knows by now what went wrong before.
        JobSource::Prepared {
            payload,
            warning: None,
            ..
        } => payload,
        source => panic!("the capture is there already, and not {source:?}"),
    }
}

/// New captures go to the host of this test.
fn use_host(config: &mut AppConfig) {
    config.uploader_kind = UploaderKind::Custom;
    config.uploader_url = HOST.to_owned();
    config.behavior.auto_upload_captures = true;
}

/// Neither that host nor any folder has taken this capture.
fn refuse_upload(fixture: &mut Fixture, name: &str) {
    send_to_host(fixture);
    refuse(fixture, name);
}

/// A capture is on its way to that host.
fn send_to_host(fixture: &mut Fixture) {
    let folder = fixture.directory.path().to_owned();

    fixture.desktop.send_capture(prepared_capture(
        &folder,
        custom_upload(HOST.to_owned()),
        Arc::new(UploadCancellation::new()),
    ));
    fixture.jobs.try_recv().unwrap();
}

/// The host and the folder that the worker has got for the next capture.
fn destination(fixture: &Fixture) -> (Option<String>, Option<PathBuf>) {
    let job = fixture.jobs.try_recv().unwrap();
    let JobSource::Prepared { save_directory, .. } = job.source else {
        panic!("the capture is there already");
    };

    (
        job.upload.map(|options| options.uploader.custom_url),
        save_directory,
    )
}

/// Let the worker do the next job, and return the record that it has made.
fn work_off(fixture: &mut Fixture) -> HistoryEntry {
    let job = fixture.jobs.try_recv().unwrap();
    let storage = fixture.open_storage();
    let persist_history = history_writer(&job.source, || Ok(fixture.open_storage()));
    let result = process_job_with_history(
        job,
        &Arc::new(UploadProgress::new()),
        JobCallbacks {
            refuges: &[],
            persist_history,
            capture_complete: || {},
            file_ready: |_, _| {},
        },
    )
    .unwrap();
    let id = result.entry.id;

    fixture.finish_job(result);
    storage.history_entry(id).unwrap().unwrap()
}

fn asked(fixture: &Fixture) -> Option<[&str; 3]> {
    let question = fixture.desktop.state.confirmation.as_ref()?;

    Some([question.title, &question.description, &question.target])
}

#[test]
fn a_capture_without_a_folder_is_saved_with_the_second_attempt() {
    let mut fixture = with_held_capture();

    fixture.desktop.retry_held();
    assert_eq!(fixture.desktop.state.work, Work::Saving);
    assert_eq!(held(&fixture), NONE);

    let JobSource::Prepared {
        mut payload,
        // The user knows by now what went wrong before.
        warning: None,
        save_directory,
        is_unanswered: false,
    } = fixture.jobs.try_recv().unwrap().source
    else {
        panic!("the capture is there already");
    };
    let path = payload
        .save_generated_copy(&save_directory.unwrap())
        .unwrap();

    assert_eq!(std::fs::read(path).unwrap(), b"capture.png");
}

#[test]
fn a_capture_that_was_to_stay_here_is_not_uploaded_by_the_second_attempt() {
    let mut fixture = with_held_capture();
    let folder = PathBuf::from(&fixture.desktop.config.capture_directory);

    use_host(&mut fixture.desktop.config);
    fixture.desktop.retry_held();
    assert_eq!(destination(&fixture), (None, Some(folder.clone())));

    // It keeps that when it fails again, and it needs a folder in any case.
    refuse(&mut fixture, "capture.png");
    fixture.desktop.config.behavior.save_captures = false;
    fixture.desktop.retry_held();
    assert_eq!(destination(&fixture), (None, Some(folder)));
}

#[test]
fn a_second_attempt_uploads_only_what_still_goes_to_the_same_host() {
    type Change = fn(&mut AppConfig);

    let changes: [(Change, bool); 4] = [
        (|_| {}, true),
        // Another key is why the second attempt can work.
        (
            |config| {
                config.upload_header_name = "Authorization".to_owned();
                config.upload_header_value = "Bearer example".to_owned();
                config.upload_header_endpoint = Some(HOST.to_owned());
            },
            true,
        ),
        (|config| config.behavior.auto_upload_captures = false, false),
        (
            |config| config.uploader_kind = UploaderKind::Litterbox,
            false,
        ),
    ];

    for (index, (change, is_uploaded)) in changes.into_iter().enumerate() {
        let mut fixture = Fixture::with_config(use_host);
        let folder = PathBuf::from(&fixture.desktop.config.capture_directory);

        refuse_upload(&mut fixture, "capture.png");
        change(&mut fixture.desktop.config);
        fixture.desktop.retry_held();
        assert_eq!(
            destination(&fixture),
            (is_uploaded.then(|| HOST.to_owned()), Some(folder)),
            "change {index}"
        );
    }
}

#[test]
fn a_capture_whose_upload_was_canceled_is_only_saved_by_the_second_attempt() {
    for stage in [
        FailureStage::UploadCancelled,
        // The host has everything already, and nobody waits for its answer any more.
        FailureStage::UploadUnanswered,
    ] {
        let mut fixture = Fixture::with_config(use_host);
        let folder = PathBuf::from(&fixture.desktop.config.capture_directory);

        send_to_host(&mut fixture);
        fixture.begin_sending("capture.png", None);
        fixture.desktop.cancel_upload();
        give_back(&mut fixture, "capture.png", stage);
        fixture.desktop.retry_held();
        assert_eq!(destination(&fixture), (None, Some(folder)), "{stage:?}");
    }
}

#[test]
fn every_capture_goes_where_it_was_to_go_when_it_was_made() {
    let mut fixture = with_held_capture();

    use_host(&mut fixture.desktop.config);
    refuse_upload(&mut fixture, "second.png");
    fixture.desktop.retry_held();
    assert_eq!(destination(&fixture).0, None);
    fixture.finish_job(processed(HistoryEntry::default()));
    assert_eq!(destination(&fixture).0.as_deref(), Some(HOST));
}

#[test]
fn another_capture_does_not_replace_the_one_without_a_folder() {
    let mut fixture = with_held_capture();

    fixture.finish_job(processed(HistoryEntry::default()));
    assert_eq!(held(&fixture), ["capture.png"]);
    assert!(fixture.jobs.try_recv().is_err(), "nobody has asked for it");

    refuse(&mut fixture, "second.png");
    assert_eq!(held(&fixture), ["capture.png", "second.png"]);
}

#[test]
fn a_second_attempt_saves_every_capture_and_tells_it_once() {
    let mut fixture = with_held_captures(&["first.png", "second.png", "third.png"]);

    fixture.desktop.retry_held();

    for (name, rest) in [
        ("first.png", &["second.png", "third.png"][..]),
        ("second.png", &["third.png"]),
        ("third.png", &[]),
    ] {
        assert_eq!(sent(&fixture).filename, name);
        assert_eq!(held(&fixture), rest);
        assert_eq!(fixture.desktop.state.work, Work::Saving);
        assert!(fixture.effects().is_empty());
        fixture.finish_job(processed(HistoryEntry::default()));
    }

    assert_eq!(fixture.desktop.state.work, Work::Idle);
    assert_eq!(fixture.desktop.state.status.headline, SAVED);
    assert!(matches!(fixture.effects()[..], [Effect::ShowSlip]));

    // The next capture has nothing to do with them.
    refuse(&mut fixture, "fourth.png");
    fixture.finish_job(processed(HistoryEntry::default()));
    assert!(fixture.jobs.try_recv().is_err());
}

#[test]
fn a_second_attempt_stops_where_something_goes_wrong() {
    let names = ["first.png", "second.png"];
    let mut fixture = with_held_captures(&names);

    // The one that has failed again is not in the way of the other one.
    fixture.desktop.retry_held();
    let capture = sent(&fixture);

    refuse(&mut fixture, &capture.filename);
    assert!(fixture.jobs.try_recv().is_err());
    assert_eq!(held(&fixture), ["second.png", "first.png"]);

    // A result that somebody has to read stays where it is.
    fixture.desktop.retry_held();
    assert_eq!(sent(&fixture).filename, "second.png");
    fixture.finish_job(ProcessedUpload {
        history_warning: Some(UNSAVED.to_owned()),
        ..processed(HistoryEntry::default())
    });
    assert!(fixture.jobs.try_recv().is_err());
    assert_eq!(held(&fixture), ["first.png"]);

    // Whoever cancels an upload does not want the next one.
    let mut fixture = with_held_captures(&names);

    fixture.desktop.retry_held();
    sent(&fixture);
    fixture.finish_job(ProcessedUpload {
        upload_failure: Some(Failure::new(FailureStage::UploadCancelled, "Canceled")),
        ..processed(HistoryEntry::default())
    });
    assert!(fixture.jobs.try_recv().is_err());
    assert_eq!(held(&fixture), ["second.png"]);
}

#[test]
fn quitting_waits_for_every_capture_that_is_tried_again() {
    let mut fixture = with_held_captures(&["first.png", "second.png"]);

    fixture.desktop.retry_held();
    fixture.desktop.quit_requested();

    for name in ["first.png", "second.png"] {
        assert_eq!(sent(&fixture).filename, name);
        assert!(fixture.effects().is_empty());
        fixture.finish_job(processed(HistoryEntry::default()));
    }

    assert_eq!(asked(&fixture), None);
    assert!(matches!(fixture.effects()[..], [Effect::Quit]));
}

fn fail_window(fixture: &mut Fixture) -> Vec<Effect> {
    fixture
        .desktop
        .window_failed(anyhow::anyhow!("no graphics adapter"));

    fixture.effects()
}

/// Nothing on the screen can ask what to do with it.
#[test]
fn a_window_that_never_opens_ends_nothing_before_every_capture_is_saved() {
    for (has_icon, restart) in [
        (true, Restart::Possible),
        (true, Restart::Useless),
        (false, Restart::Possible),
        (false, Restart::Useless),
    ] {
        let names = ["first.png", "second.png"];
        let mut fixture = with_held_captures(&names);

        fixture.desktop.state.tray_available = has_icon;
        fixture.desktop.pending.restart = restart;

        // The drive is still full. The next attempt waits until somebody asks for the window.
        assert!(fail_window(&mut fixture).is_empty());
        assert_eq!(sent(&fixture).filename, "first.png");
        refuse(&mut fixture, "first.png");
        fixture.effects();
        assert!(matches!(fail_window(&mut fixture)[..], [Effect::Report(_)]));
        assert!(fixture.jobs.try_recv().is_err());
        assert_eq!(held(&fixture), ["second.png", "first.png"]);

        fixture
            .desktop
            .handle(DesktopEvent::Asked(Request::Show), Instant::now());
        assert!(matches!(fixture.effects()[..], [Effect::ShowWindow]));
        assert!(fail_window(&mut fixture).is_empty());

        for name in ["second.png", "first.png"] {
            assert_eq!(sent(&fixture).filename, name);
            fixture.finish_job(processed(HistoryEntry::default()));
        }

        assert_eq!(held(&fixture), NONE);
        assert!(matches!(fixture.effects()[..], [Effect::OfferWindow]));
        assert!(matches!(fail_window(&mut fixture)[..], [Effect::Abort(_)]));
    }
}

#[test]
fn quitting_without_a_window_saves_the_capture_instead_of_asking() {
    let mut fixture = with_held_capture();

    fixture.desktop.quit_requested();
    assert!(matches!(fixture.effects()[..], [Effect::ShowWindow]));
    assert!(fail_window(&mut fixture).is_empty());
    assert_eq!(asked(&fixture), None);
    assert_eq!(sent(&fixture).filename, "capture.png");
    fixture.finish_job(processed(HistoryEntry::default()));
    assert!(matches!(fixture.effects()[..], [Effect::Quit]));
}

/// Recordings in the profile that the last session had no time to save.
fn left_behind(fixture: &Fixture) -> [PathBuf; 2] {
    ["a", "b"].map(|name| {
        let path = fixture
            .directory
            .path()
            .join(format!("{name}.recording.webp"));

        std::fs::write(&path, name).unwrap();
        path
    })
}

fn take_up(fixture: &mut Fixture, recordings: &[PathBuf]) {
    let recordings = recordings
        .iter()
        .map(|path| UploadPayload::from_recording(path, "recording.webp".to_owned()).unwrap())
        .collect();

    fixture
        .desktop
        .handle(DesktopEvent::LeftBehind(recordings), Instant::now());
}

#[test]
fn recordings_that_the_last_session_has_left_behind_are_saved_but_not_uploaded() {
    let mut fixture = Fixture::with_config(use_host);
    let recordings = left_behind(&fixture);

    take_up(&mut fixture, &recordings);

    for _ in 0..2 {
        assert!(matches!(destination(&fixture), (None, Some(_))));
        fixture.finish_job(processed(HistoryEntry::default()));
    }

    assert_eq!(held(&fixture), NONE);
    assert_eq!(fixture.desktop.state.status.headline, SAVED);
    assert!(fixture.jobs.try_recv().is_err());
}

#[test]
fn what_the_app_was_started_for_comes_before_the_recordings_of_the_last_session() {
    let mut fixture = Fixture::with_config(use_host);
    let recordings = left_behind(&fixture);

    send_to_host(&mut fixture);
    take_up(&mut fixture, &recordings[..1]);
    assert!(fixture.jobs.try_recv().is_err());

    fixture.finish_job(processed(HistoryEntry::default()));
    assert_eq!(sent(&fixture).filename, "recording.webp");
}

/// The first window comes while they are saved, or after no folder has taken them.
#[test]
fn recordings_of_the_last_session_do_not_keep_another_start_from_opening_the_window() {
    for has_icon in [true, false] {
        for is_saved in [true, false] {
            let mut fixture = Fixture::with_config(use_host);
            let recordings = left_behind(&fixture);

            fixture.desktop.pending.restart = Restart::Possible;
            fixture.desktop.state.tray_available = has_icon;
            take_up(&mut fixture, &recordings[..1]);
            assert!(fail_window(&mut fixture).is_empty());

            let recording = sent(&fixture);

            if is_saved {
                fixture.finish_job(processed(HistoryEntry::default()));
            } else {
                give_payload_back(&mut fixture, recording, FailureStage::Save);
            }

            assert!(
                fixture
                    .effects()
                    .iter()
                    .any(|effect| matches!(effect, Effect::OfferWindow))
            );
            assert!(matches!(fail_window(&mut fixture)[..], [Effect::Abort(_)]));
            assert_eq!(held(&fixture).is_empty(), is_saved);
        }
    }
}

/// How `ShareR` comes to try a capture again without being asked, after its upload has failed.
type Recovery = fn(&mut Fixture, FailureStage);

/// The host can have the capture already, and nobody has seen what became of it.
#[test]
fn a_recovery_that_nobody_has_asked_for_saves_a_capture_but_never_uploads_it() {
    let ways: [Recovery; 4] = [
        |fixture, stage| {
            send_to_host(fixture);
            give_back(fixture, "new.png", stage);
            fixture.effects();
            assert!(fail_window(fixture).is_empty());
        },
        |fixture, stage| {
            send_to_host(fixture);
            give_back(fixture, "new.png", stage);
            fixture.desktop.quit_requested();
            fixture.effects();
            assert!(fail_window(fixture).is_empty());
        },
        // It has its turn behind a recording of the last session.
        |fixture, stage| {
            let recordings = left_behind(fixture);

            send_to_host(fixture);
            take_up(fixture, &recordings[..1]);
            give_back(fixture, "new.png", stage);
            assert_eq!(sent(fixture).filename, "recording.webp");
            fixture.finish_job(processed(HistoryEntry::default()));
        },
        // So it is after the next capture, if nobody quits after all.
        |fixture, stage| {
            let recordings = left_behind(fixture);

            send_to_host(fixture);
            give_back(fixture, "new.png", stage);
            fixture.desktop.pending.quit = Some(Quitting::WhenDone);
            take_up(fixture, &recordings[..1]);
            fixture.desktop.stay_open();
            send_to_host(fixture);
            fixture.finish_job(processed(HistoryEntry::default()));
        },
    ];

    for (index, recover) in ways.into_iter().enumerate() {
        for stage in [FailureStage::Upload, FailureStage::UploadUnanswered] {
            let mut fixture = Fixture::with_config(use_host);
            let folder = PathBuf::from(&fixture.desktop.config.capture_directory);

            recover(&mut fixture, stage);
            assert_eq!(
                destination(&fixture),
                (None, Some(folder.clone())),
                "way {index}, {stage:?}"
            );

            // It is still not saved, and a click asks for everything that was to happen to it.
            refuse(&mut fixture, "new.png");
            assert!(fixture.jobs.try_recv().is_err());
            fixture.desktop.retry_held();

            // The recording has its turn before it.
            if !held(&fixture).is_empty() {
                assert_eq!(sent(&fixture).filename, "recording.webp");
                fixture.finish_job(processed(HistoryEntry::default()));
            }

            assert_eq!(
                destination(&fixture),
                (Some(HOST.to_owned()), Some(folder)),
                "way {index}, {stage:?}"
            );
        }
    }
}

/// `ShareR` was started for a region, and has found recordings of the last session.
fn select_with_left_behind(fixture: &mut Fixture, recordings: &[PathBuf]) -> Box<RegionRequest> {
    fixture
        .desktop
        .handle(DesktopEvent::Started(Task::Region), Instant::now());
    take_up(fixture, recordings);
    assert!(fixture.jobs.try_recv().is_err(), "the selection is running");

    let Some(Effect::SelectRegion(request)) = fixture.effects().pop() else {
        panic!("no region is asked for");
    };

    request
}

#[test]
fn recordings_of_the_last_session_are_saved_after_a_capture_that_was_canceled() {
    let mut fixture = Fixture::new();
    let recordings = left_behind(&fixture);
    let request = select_with_left_behind(&mut fixture, &recordings);

    fixture.desktop.region_cancelled(&request);

    for _ in 0..2 {
        assert_eq!(sent(&fixture).filename, "recording.webp");
        fixture.finish_job(processed(HistoryEntry::default()));
    }

    assert_eq!(held(&fixture), NONE);
    assert_eq!(fixture.desktop.state.status.headline, SAVED);

    // Every other capture that is canceled has nothing to do with them.
    let request = select_with_left_behind(&mut fixture, &[]);

    fixture.desktop.region_cancelled(&request);
    assert!(fixture.jobs.try_recv().is_err());
}

#[test]
fn recordings_of_the_last_session_are_saved_after_a_question_was_declined() {
    let mut fixture = Fixture::with_config(use_host);
    let recordings = left_behind(&fixture);
    let text = UploadPayload::from_bytes(
        b"a password".to_vec(),
        "clipboard.txt".to_owned(),
        "text/plain".to_owned(),
    );

    fixture
        .desktop
        .handle(DesktopEvent::Started(Task::Clipboard), Instant::now());
    fixture.jobs.try_recv().unwrap();
    take_up(&mut fixture, &recordings[..1]);
    fixture.desktop.handle(
        DesktopEvent::Job(JobResult::Error {
            failure: Failure::new(FailureStage::Unseen, ""),
            payload: Some(Box::new(text)),
        }),
        Instant::now(),
    );
    assert_eq!(asked(&fixture).unwrap()[0], "Upload this text?");
    assert!(fixture.jobs.try_recv().is_err(), "the question comes first");

    fixture.desktop.answer_confirmation(false);
    assert_eq!(sent(&fixture).filename, "recording.webp");
}

/// The recordings are older, so they do not take the place of what has just happened.
#[test]
fn a_failed_capture_is_told_again_after_the_recordings_of_the_last_session() {
    const REASON: &str = "no display was found";

    let mut fixture = Fixture::new();
    let recordings = left_behind(&fixture);
    let request = select_with_left_behind(&mut fixture, &recordings);

    fixture
        .desktop
        .region_failed(&request, &anyhow::anyhow!(REASON));

    for _ in 0..2 {
        assert_eq!(fixture.desktop.state.work, Work::Saving);
        assert_eq!(sent(&fixture).filename, "recording.webp");
        fixture.finish_job(processed(HistoryEntry::default()));
    }

    let state = &fixture.desktop.state;

    assert_eq!(state.status.detail, REASON);
    assert_eq!(state.latest.ended.as_ref().unwrap().reason, REASON);
    assert!(matches!(fixture.effects().last(), Some(Effect::ShowSlip)));

    // It is told only once more, and the next capture is not about it.
    fixture.finish_job(processed(HistoryEntry::default()));
    assert_eq!(fixture.desktop.state.status.headline, SAVED);
}

#[test]
fn recordings_of_the_last_session_wait_while_a_chosen_file_can_be_sent_again() {
    let mut fixture = Fixture::with_config(use_host);
    let recordings = left_behind(&fixture);

    send_to_host(&mut fixture);
    take_up(&mut fixture, &recordings[..1]);
    // Somebody has to read this result, so nothing follows it.
    fixture.finish_job(ProcessedUpload {
        history_warning: Some(UNSAVED.to_owned()),
        ..processed(HistoryEntry::default())
    });
    fixture.desktop.upload_file(PathBuf::from("photo.png"));
    fixture.jobs.try_recv().unwrap();
    fixture.fail_job(FailureStage::Upload, "No connection");
    assert!(fixture.jobs.try_recv().is_err());

    fixture.desktop.retry_unsent();
    fixture.jobs.try_recv().unwrap();
    fixture.finish_job(processed(HistoryEntry::default()));
    assert_eq!(sent(&fixture).filename, "recording.webp");
}

#[test]
fn a_new_capture_without_a_folder_waits_behind_the_recordings_of_the_last_session() {
    let mut fixture = Fixture::with_config(use_host);
    let recordings = left_behind(&fixture);

    send_to_host(&mut fixture);
    take_up(&mut fixture, &recordings[..1]);
    refuse(&mut fixture, "new.png");
    assert_eq!(sent(&fixture).filename, "recording.webp");
    fixture.finish_job(processed(HistoryEntry::default()));
    assert_eq!(sent(&fixture).filename, "new.png");

    // The drive is as full as before, so somebody has to do something first.
    refuse(&mut fixture, "new.png");
    assert!(fixture.jobs.try_recv().is_err());
    assert_eq!(
        fixture.desktop.state.status.headline,
        FailureStage::Save.status()
    );
}

/// It is saved without a link, so somebody has to read why.
#[test]
fn a_failed_upload_is_told_after_the_capture_was_saved_without_being_asked() {
    let mut fixture = Fixture::with_config(use_host);
    let recordings = left_behind(&fixture);

    send_to_host(&mut fixture);
    take_up(&mut fixture, &recordings[..1]);
    give_back(&mut fixture, "new.png", FailureStage::UploadUnanswered);

    for name in ["recording.webp", "new.png"] {
        assert_eq!(sent(&fixture).filename, name);
        fixture.finish_job(processed(HistoryEntry::default()));
    }

    let state = &fixture.desktop.state;

    assert_eq!(held(&fixture), NONE);
    assert_eq!(
        state.status.headline,
        FailureStage::UploadUnanswered.status()
    );
    assert_eq!(
        state.latest.ended.as_ref().unwrap().stage,
        FailureStage::UploadUnanswered
    );
}

/// Nobody may read "Not public" about a file that the host has.
#[test]
fn a_held_capture_that_the_host_may_have_is_recorded_as_perhaps_public() {
    type Attempt = fn(&mut Fixture);

    let ways: [Attempt; 4] = [
        |fixture| assert!(fail_window(fixture).is_empty()),
        |fixture| {
            fixture.desktop.quit_requested();
            fixture.effects();
            assert!(fail_window(fixture).is_empty());
        },
        // The drive is still full at first, and the last failure is not about the host.
        |fixture| {
            assert!(fail_window(fixture).is_empty());
            let capture = sent(fixture);

            refuse(fixture, &capture.filename);
            fixture.desktop.window_shown();
            // By now somebody has asked for captures without a link.
            fixture.desktop.config.behavior.auto_upload_captures = false;
            fixture.desktop.retry_held();
        },
        // Uploads go somewhere else by now, so a click only saves it as well.
        |fixture| {
            fixture.desktop.config.uploader_kind = UploaderKind::Litterbox;
            fixture.desktop.retry_held();
        },
    ];

    for (index, attempt) in ways.into_iter().enumerate() {
        for (stage, may_be_public) in [
            (FailureStage::Upload, false),
            (FailureStage::UploadUnanswered, true),
        ] {
            let mut fixture = Fixture::with_config(use_host);

            send_to_host(&mut fixture);
            give_back(&mut fixture, "capture.png", stage);
            fixture.effects();
            attempt(&mut fixture);
            assert_eq!(
                fixture
                    .desktop
                    .state
                    .status
                    .detail
                    .contains("The host may have it already"),
                may_be_public,
                "way {index}"
            );
            let saved = work_off(&mut fixture);

            assert_eq!(saved.is_unanswered(), may_be_public, "way {index}");
            assert_eq!(
                fixture.desktop.state.latest.receipt.is_unanswered, may_be_public,
                "way {index}"
            );
        }
    }
}

#[test]
fn every_held_capture_keeps_what_is_known_about_its_own_upload() {
    let mut fixture = Fixture::with_config(use_host);

    for (name, stage) in [
        ("first.png", FailureStage::UploadUnanswered),
        ("second.png", FailureStage::Upload),
        ("third.png", FailureStage::UploadUnanswered),
    ] {
        send_to_host(&mut fixture);
        give_back(&mut fixture, name, stage);
    }

    fixture.effects();
    assert!(fail_window(&mut fixture).is_empty());

    for (name, may_be_public) in [
        ("first.png", true),
        ("second.png", false),
        ("third.png", true),
    ] {
        let saved = work_off(&mut fixture);

        assert!(saved.local_path.ends_with(name), "{}", saved.local_path);
        assert_eq!(saved.is_unanswered(), may_be_public, "{name}");
    }

    // Nothing of that is about the next capture.
    fixture.desktop.window_shown();
    fixture.desktop.capture_region();
    let Some(Effect::SelectRegion(mut request)) = fixture.effects().pop() else {
        panic!("no region is asked for");
    };
    let screen = CapturedScreen::from_preview(RgbaImage::new(64, 48), (0, 0));

    request.purpose = SelectionPurpose::Recording;
    fixture.choose(&request, screen, [0.25, 0.25, 0.5, 0.5]);
    fixture.jobs.try_recv().unwrap();
    refuse(&mut fixture, "recording.webp");
    fixture.desktop.config.behavior.auto_upload_captures = false;
    fixture.desktop.retry_held();
    assert!(!work_off(&mut fixture).is_unanswered());
}

/// The next start finds only the file, and would call it "Not public".
#[test]
fn quitting_waits_for_a_recording_that_the_host_may_have() {
    let mut fixture = Fixture::with_config(use_host);
    let [path, _] = left_behind(&fixture);
    let recording = UploadPayload::from_recording(&path, "recording.webp".to_owned()).unwrap();

    refuse(&mut fixture, "capture.png");
    send_to_host(&mut fixture);
    fixture.begin_sending("recording.webp", None);
    fixture.desktop.cancel_upload();
    fixture.desktop.handle(
        DesktopEvent::Job(JobResult::Error {
            failure: Failure::new(FailureStage::UploadUnanswered, "No answer"),
            payload: Some(Box::new(recording)),
        }),
        Instant::now(),
    );
    fixture.desktop.retry_held();
    fixture.desktop.quit_requested();
    fixture.effects();

    assert!(!work_off(&mut fixture).is_unanswered());
    assert!(fixture.effects().is_empty());
    assert!(work_off(&mut fixture).is_unanswered());
    assert!(matches!(fixture.effects()[..], [Effect::Quit]));
}

#[test]
fn a_recording_that_is_given_up_does_not_come_back_with_the_next_start() {
    let mut fixture = Fixture::with_config(use_host);
    let recordings = left_behind(&fixture);

    send_to_host(&mut fixture);
    take_up(&mut fixture, &recordings);
    fixture.desktop.let_go();
    assert_eq!(held(&fixture), NONE);
    assert!(!recordings.iter().any(|path| path.exists()));
}

#[test]
fn a_capture_without_a_folder_is_only_given_up_on_purpose() {
    let mut fixture = with_held_capture();

    fixture.desktop.ask_discard_held();
    fixture.desktop.answer_confirmation(false);
    assert_eq!(held(&fixture), ["capture.png"]);

    fixture.desktop.ask_discard_held();
    fixture.desktop.answer_confirmation(true);
    assert_eq!(held(&fixture), NONE);

    fixture.desktop.retry_held();
    assert!(fixture.jobs.try_recv().is_err());
}

#[test]
fn quitting_asks_about_every_capture_without_a_folder() {
    for (names, question) in [
        (
            &["capture.png"][..],
            [
                "Quit without this capture?",
                by_system(
                    "No folder has taken it, so this Mac has no other copy.",
                    "No folder has taken it, so this PC has no other copy.",
                ),
                "capture.png",
            ],
        ),
        (
            &["first.png", "second.png"],
            [
                "Quit without these captures?",
                by_system(
                    "No folder has taken them, so this Mac has no other copies.",
                    "No folder has taken them, so this PC has no other copies.",
                ),
                "2 captures",
            ],
        ),
    ] {
        let mut fixture = with_held_captures(names);

        fixture.desktop.quit_requested();
        assert!(matches!(fixture.effects()[..], [Effect::ShowWindow]));
        assert_eq!(asked(&fixture), Some(question));

        fixture.desktop.answer_confirmation(true);
        assert!(matches!(fixture.effects()[..], [Effect::Quit]));
        assert_eq!(held(&fixture), NONE);
    }
}

/// The next start finds them in their files.
#[test]
fn quitting_neither_asks_about_recordings_with_a_file_nor_gives_them_up() {
    let mut fixture = Fixture::new();
    let recordings = left_behind(&fixture);
    let request = select_with_left_behind(&mut fixture, &recordings);

    fixture.desktop.quit_requested();
    fixture.effects();
    fixture.desktop.region_cancelled(&request);
    assert!(matches!(fixture.effects()[..], [Effect::Quit]));
    assert!(fixture.jobs.try_recv().is_err(), "nobody waits for them");

    // Of a capture in memory nothing is left, so that one needs an answer.
    let mut fixture = with_held_capture();
    let recordings = left_behind(&fixture);
    let request = select_with_left_behind(&mut fixture, &recordings);

    fixture.desktop.quit_requested();
    fixture.desktop.region_cancelled(&request);
    assert_eq!(asked(&fixture).unwrap()[2], "capture.png");
    fixture.desktop.answer_confirmation(true);
    assert!(matches!(fixture.effects()[..], [.., Effect::Quit]));
    assert_eq!(held(&fixture), ["recording.webp"; 2]);
    assert!(recordings.iter().all(|path| path.exists()));
}

#[test]
fn an_older_failure_keeps_nobody_who_quits_while_recordings_are_saved() {
    for window in [WindowPresence::Shown, WindowPresence::Closed] {
        let mut fixture = Fixture::new();
        let recordings = left_behind(&fixture);
        let request = select_with_left_behind(&mut fixture, &recordings[..1]);

        fixture.desktop.state.window = window;
        fixture
            .desktop
            .region_failed(&request, &anyhow::anyhow!("no display was found"));
        sent(&fixture);
        fixture.effects();

        fixture.desktop.quit_requested();
        fixture.finish_job(processed(HistoryEntry::default()));
        assert!(
            matches!(fixture.effects()[..], [Effect::Quit]),
            "{window:?}"
        );
    }
}

/// Each of them can take long on another drive, and the next start saves the others as well.
#[test]
fn quitting_waits_only_for_the_recording_that_is_being_saved() {
    let mut fixture = Fixture::new();
    let recordings = left_behind(&fixture);
    let request = select_with_left_behind(&mut fixture, &recordings);

    fixture.desktop.region_cancelled(&request);
    sent(&fixture);
    fixture.effects();

    fixture.desktop.quit_requested();
    fixture.finish_job(processed(HistoryEntry::default()));
    assert!(fixture.jobs.try_recv().is_err());
    assert!(matches!(fixture.effects()[..], [Effect::Quit]));
    assert_eq!(held(&fixture), ["recording.webp"]);
    assert!(recordings[1].exists());
}

#[test]
fn quitting_still_waits_for_a_capture_in_memory_behind_the_recordings() {
    let mut fixture = Fixture::with_config(use_host);
    let recordings = left_behind(&fixture);

    send_to_host(&mut fixture);
    take_up(&mut fixture, &recordings);
    refuse(&mut fixture, "new.png");
    sent(&fixture);
    assert_eq!(held(&fixture), ["recording.webp", "new.png"]);
    fixture.effects();

    fixture.desktop.quit_requested();
    fixture.finish_job(processed(HistoryEntry::default()));
    assert_eq!(sent(&fixture).filename, "new.png");
    assert!(fixture.effects().is_empty());

    fixture.finish_job(processed(HistoryEntry::default()));
    assert!(matches!(fixture.effects()[..], [Effect::Quit]));
    assert_eq!(held(&fixture), ["recording.webp"]);
}

#[test]
fn recordings_of_the_last_session_are_saved_after_quitting_was_called_off() {
    let mut fixture = Fixture::with_config(use_host);
    let recordings = left_behind(&fixture);

    send_to_host(&mut fixture);
    take_up(&mut fixture, &recordings);
    fixture
        .desktop
        .edit_settings(|draft| draft.lifetime_seconds = 3600);

    // The first time for the capture of the start, and then for one of them.
    for _ in 0..2 {
        fixture.desktop.quit_requested();
        fixture.finish_job(processed(HistoryEntry::default()));
        assert!(fixture.jobs.try_recv().is_err(), "nobody waits for them");
        assert_eq!(asked(&fixture).unwrap()[2], "Unsaved settings");

        fixture.desktop.answer_confirmation(false);
        assert_eq!(sent(&fixture).filename, "recording.webp");
    }

    fixture.finish_job(processed(HistoryEntry::default()));
    assert_eq!(held(&fixture), NONE);
}

/// `ShareR` was started for a recording as MP4, and has no encoder yet.
fn set_up_with_left_behind(phase: EncoderPhase) -> Fixture {
    let mut fixture = Fixture::new();
    let recordings = left_behind(&fixture);

    fixture.desktop.offer_encoder_from(None);
    take_up(&mut fixture, &recordings[..1]);

    match phase {
        EncoderPhase::Offered | EncoderPhase::Failed => {}

        EncoderPhase::Ready => end_setup(&mut fixture, false, true),

        EncoderPhase::Downloading { .. } | EncoderPhase::Cancelling { .. } => {
            fixture.desktop.state.encoder.as_mut().unwrap().phase = phase;
        }
    }

    assert!(fixture.jobs.try_recv().is_err(), "the setup comes first");
    fixture.effects();

    fixture
}

/// The download thread has ended, with an encoder or without one.
fn end_setup(fixture: &mut Fixture, cancelled: bool, is_installed: bool) {
    let result = if is_installed {
        Ok(PathBuf::from("ffmpeg"))
    } else {
        Err(anyhow::anyhow!("canceled"))
    };

    fixture.desktop.handle(
        DesktopEvent::Encoder(EncoderEvent::Finished { cancelled, result }),
        Instant::now(),
    );
}

#[test]
fn recordings_of_the_last_session_are_saved_after_the_encoder_setup_was_closed() {
    type Close = fn(&mut Fixture);

    let cancelling = EncoderPhase::Cancelling { progress: None };
    let ways: [(EncoderPhase, Close); 5] = [
        (EncoderPhase::Offered, |fixture| {
            fixture.desktop.cancel_encoder_setup();
        }),
        (EncoderPhase::Ready, |fixture| {
            fixture.desktop.cancel_encoder_setup();
        }),
        (EncoderPhase::Ready, |fixture| {
            fixture.desktop.window_closed();
        }),
        (cancelling, |fixture| end_setup(fixture, true, false)),
        // It came too late, so the encoder is there.
        (cancelling, |fixture| end_setup(fixture, true, true)),
    ];

    for (index, (phase, close)) in ways.into_iter().enumerate() {
        let mut fixture = set_up_with_left_behind(phase);

        close(&mut fixture);
        assert_eq!(fixture.desktop.state.work, Work::Saving, "way {index}");
        assert_eq!(sent(&fixture).filename, "recording.webp", "way {index}");
    }

    // What the user goes on to record comes first.
    let mut fixture = set_up_with_left_behind(EncoderPhase::Offered);

    fixture.desktop.record_as_webp();
    assert!(matches!(fixture.desktop.state.work, Work::Selecting(_)));
    assert!(fixture.jobs.try_recv().is_err());
}

/// Whoever closes the window does not answer any more, and has read what it was about.
#[test]
fn recordings_of_the_last_session_are_saved_after_the_window_was_closed_on_a_question() {
    // Whether there is a draft, for which the window is only hidden, and whether it was closed
    // without asking `ShareR`.
    let ways = [
        (FailureStage::Unseen, false, false),
        (FailureStage::Unseen, true, false),
        (FailureStage::Unseen, false, true),
        (FailureStage::Metadata, false, false),
        (FailureStage::Metadata, false, true),
    ];

    for (index, (stage, has_draft, vanishes)) in ways.into_iter().enumerate() {
        let mut fixture = Fixture::with_config(use_host);
        let recordings = left_behind(&fixture);

        fixture.desktop.state.tray_available = true;
        fixture
            .desktop
            .handle(DesktopEvent::Started(Task::Clipboard), Instant::now());
        fixture.jobs.try_recv().unwrap();
        take_up(&mut fixture, &recordings[..1]);
        give_back(&mut fixture, "copied", stage);
        fixture.desktop.window_shown();

        if has_draft {
            fixture
                .desktop
                .edit_settings(|draft| draft.lifetime_seconds = 3600);
        }

        assert!(asked(&fixture).is_some(), "way {index}");
        assert!(fixture.jobs.try_recv().is_err(), "way {index}");
        fixture.effects();

        if !vanishes {
            fixture.desktop.close_requested();
        }

        if has_draft {
            assert!(matches!(fixture.effects()[..], [Effect::HideWindow]));
            fixture.desktop.window_hidden();
        } else {
            fixture.desktop.window_closed();
        }

        assert_eq!(sent(&fixture).filename, "recording.webp", "way {index}");
        fixture.effects();

        fixture.finish_job(processed(HistoryEntry::default()));
        assert_eq!(asked(&fixture), None);
        assert_eq!(fixture.desktop.state.status.headline, SAVED, "way {index}");
        assert!(
            matches!(fixture.effects()[..], [Effect::ShowSlip]),
            "way {index}"
        );
    }
}

/// Somebody has to read why there is no link, and can try again there.
#[test]
fn a_failed_upload_stays_in_view_before_the_recordings_of_the_last_session() {
    let mut fixture = Fixture::with_config(use_host);
    let recordings = left_behind(&fixture);

    send_to_host(&mut fixture);
    take_up(&mut fixture, &recordings[..1]);
    fixture.finish_job(ProcessedUpload {
        upload_failure: Some(Failure::new(FailureStage::Upload, "No connection")),
        ..processed(HistoryEntry {
            local_path: "capture.png".to_owned(),
            ..HistoryEntry::default()
        })
    });
    assert!(fixture.jobs.try_recv().is_err());
    assert_eq!(held(&fixture), ["recording.webp"]);

    // The next capture takes its place, and they follow.
    send_to_host(&mut fixture);
    fixture.finish_job(processed(HistoryEntry::default()));
    assert_eq!(sent(&fixture).filename, "recording.webp");
}

/// The history has refused the link, so another result would make the user lose it.
#[test]
fn recordings_of_the_last_session_wait_for_a_link_that_only_the_page_has() {
    let mut fixture = Fixture::new();
    let recordings = left_behind(&fixture);
    let mut shared = HistoryEntry {
        link: "https://files.example/region.png".to_owned(),
        delete_url: "https://files.example/delete".to_owned(),
        uploaded_at: 1,
        ..HistoryEntry::default()
    };
    let other =
        rusqlite::Connection::open(fixture.directory.path().join("sharer.sqlite3")).unwrap();

    fixture.finish_job(ProcessedUpload {
        history_warning: Some(UNSAVED.to_owned()),
        ..processed(shared.clone())
    });
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    take_up(&mut fixture, &recordings);
    other.execute_batch("COMMIT").unwrap();
    let latest = &fixture.desktop.state.latest;

    assert!(fixture.jobs.try_recv().is_err());
    assert_eq!(latest.receipt.delete_url, shared.delete_url);
    assert_eq!(latest.ended, None, "nobody has asked for the recordings");

    fixture.desktop.turn_to_left_behind();
    assert!(matches!(destination(&fixture), (None, Some(_))));
    shared.id = fixture.desktop.state.latest.receipt.entry_id;
    assert_eq!(
        fixture.open_storage().history_entry(shared.id).unwrap(),
        Some(shared)
    );
}

/// Let a worker do everything that it gets until the session ends, and return the records.
fn end_session(fixture: &mut Fixture) -> Vec<HistoryEntry> {
    let jobs = mem::replace(&mut fixture.jobs, mpsc::channel().1);
    let profile = fixture.directory.path().to_owned();
    let (at_work, worker_end) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _at_work = at_work;

        jobs.iter()
            .map(|job| {
                assert_eq!(job.upload, None, "nobody would get a link");
                assert!(!job.copy_image);
                assert!(
                    job.cancellation.is_abandoned(),
                    "the job before it has the same cancellation"
                );
                let open = || PlatformStorage::open_in(&profile);
                let persist_history = history_writer(&job.source, open);

                process_job_with_history(
                    job,
                    &Arc::new(UploadProgress::new()),
                    JobCallbacks {
                        refuges: &[],
                        persist_history,
                        capture_complete: || {},
                        file_ready: |_, _| {},
                    },
                )
                .unwrap()
                .entry
            })
            .collect()
    });

    fixture.desktop.worker_end = worker_end;
    fixture.desktop.finish_before_the_end();
    worker.join().unwrap()
}

/// There is room again by now, and nobody can be asked any more.
#[test]
fn the_end_of_the_session_saves_every_capture_that_would_be_gone() {
    let mut fixture = Fixture::with_config(use_host);
    let [path, _] = left_behind(&fixture);
    let recording = UploadPayload::from_recording(&path, "recording.webp".to_owned()).unwrap();

    send_to_host(&mut fixture);
    give_back(&mut fixture, "first.png", FailureStage::UploadUnanswered);
    give_payload_back(&mut fixture, recording, FailureStage::Save);
    refuse_upload(&mut fixture, "second.png");

    let saved = end_session(&mut fixture);

    assert_eq!(
        saved
            .iter()
            .map(|entry| (entry.filename.as_str(), entry.is_unanswered()))
            .collect::<Vec<_>>(),
        [("first.png", true), ("second.png", false)]
    );

    for entry in &saved {
        assert_eq!(
            std::fs::read(&entry.local_path).unwrap(),
            entry.filename.as_bytes()
        );
        assert_eq!(
            fixture
                .open_storage()
                .history_entry(entry.id)
                .unwrap()
                .as_ref(),
            Some(entry)
        );
    }

    // The next start finds this one.
    assert_eq!(held(&fixture), ["recording.webp"]);
    assert!(path.exists());
}

#[test]
fn the_end_of_the_session_saves_nothing_that_was_given_up() {
    let mut fixture = with_held_captures(&["first.png", "second.png"]);

    fixture.desktop.quit_requested();
    fixture.desktop.answer_confirmation(true);
    assert!(matches!(fixture.effects()[..], [.., Effect::Quit]));
    assert_eq!(end_session(&mut fixture), []);
}

/// The system does not wait longer because there is more to save.
#[test]
fn a_worker_that_is_stuck_does_not_hold_up_the_end_of_the_session() {
    let mut fixture = with_held_captures(&["first.png", "second.png"]);
    let (_at_work, worker_end) = mpsc::channel();
    let began = Instant::now();

    fixture.desktop.worker_end = worker_end;
    fixture.desktop.finish_before_the_end();
    assert!(began.elapsed() < 2 * LAST_MOMENTS);
    assert_eq!(fixture.jobs.iter().count(), 2);
}
