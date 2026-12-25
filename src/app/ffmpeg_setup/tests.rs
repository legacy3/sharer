//! The dialog that offers the optional MP4 encoder never claims more than the worker did.

use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

use anyhow::{Result, anyhow};
use sharer::{config::RecordingFormat, presentation::format_size};

use super::{EncoderEvent, MIB, finish_download};
use crate::app::{
    desktop::{DesktopEvent, Effect},
    state::{EncoderPhase, EncoderSetup, Page, SelectionPurpose, Tone, Work},
    tests::support::Fixture,
};
use crate::tray::TrayAction;

fn setup(fixture: &Fixture) -> &EncoderSetup {
    fixture
        .desktop
        .state
        .encoder
        .as_ref()
        .expect("the encoder dialog must be open")
}

/// Offer the encoder and start its download, but without a worker behind it.
fn downloading() -> Fixture {
    let mut fixture = Fixture::new();

    fixture.desktop.offer_encoder();
    assert!(fixture.desktop.begin_encoder_download());
    assert_eq!(
        setup(&fixture).phase,
        EncoderPhase::Downloading { progress: None }
    );

    fixture
}

fn report(fixture: &mut Fixture, event: EncoderEvent) {
    fixture
        .desktop
        .handle(DesktopEvent::Encoder(event), Instant::now());
}

fn report_progress(fixture: &mut Fixture, downloaded: u64) {
    report(
        fixture,
        EncoderEvent::Progress {
            downloaded,
            total: Some(4 * MIB),
        },
    );
}

fn finish(fixture: &mut Fixture, cancelled: bool, result: Result<PathBuf>) {
    report(fixture, EncoderEvent::Finished { cancelled, result });
}

/// A finished setup waits for the user instead of starting to record.
fn assert_nothing_started(fixture: &mut Fixture) {
    assert_eq!(fixture.desktop.state.work, Work::Idle);
    assert!(fixture.jobs.try_recv().is_err());
    assert!(
        fixture
            .effects()
            .iter()
            .all(|effect| matches!(effect, Effect::ShowWindow))
    );
}

#[test]
fn a_fault_during_the_download_ends_the_setup_instead_of_leaving_it_open() {
    let mut fixture = downloading();
    let finished = finish_download(&AtomicBool::new(false), || panic!("a fault of the archive"));

    report(&mut fixture, finished);

    assert_eq!(setup(&fixture).phase, EncoderPhase::Failed);
    assert!(setup(&fixture).message.contains("unexpected problem"));
    fixture.desktop.cancel_encoder_setup();
    assert_eq!(fixture.desktop.state.work, Work::Idle);
}

#[test]
fn missing_encoder_can_be_cancelled_without_changing_the_recording_preference() {
    let mut fixture = Fixture::with_config(|config| {
        config.recording_format = RecordingFormat::Mp4;
    });

    fixture.desktop.offer_encoder();
    assert_eq!(setup(&fixture).phase, EncoderPhase::Offered);
    assert!(setup(&fixture).download_available);
    assert!(
        setup(&fixture)
            .message
            .contains("ShareR downloads this free video tool from")
    );
    assert_eq!(fixture.desktop.state.work, Work::EncoderSetup);
    assert!(fixture.desktop.state.work.is_busy());
    assert!(matches!(fixture.effects()[..], [Effect::ShowWindow]));

    fixture.desktop.cancel_encoder_setup();
    assert!(fixture.desktop.state.encoder.is_none());
    assert!(!fixture.desktop.state.work.is_busy());
    assert_eq!(
        fixture.desktop.state.status.headline,
        "FFmpeg setup canceled"
    );
    assert_eq!(
        fixture.desktop.config().recording_format,
        RecordingFormat::Mp4
    );
    assert_eq!(
        fixture.desktop.state.settings.draft.recording_format,
        RecordingFormat::Mp4
    );
    assert_eq!(
        fixture.saved_config().recording_format,
        RecordingFormat::Mp4
    );
}

#[test]
fn cancelling_an_active_download_waits_for_worker_cleanup() {
    let mut fixture = downloading();

    fixture.desktop.cancel_encoder_setup();
    assert!(
        fixture.desktop.encoder_cancelled.load(Ordering::Acquire),
        "the worker has to learn that it should stop"
    );
    assert_eq!(
        setup(&fixture).phase,
        EncoderPhase::Cancelling { progress: None }
    );
    assert!(fixture.desktop.state.work.is_busy());

    finish(&mut fixture, true, Err(anyhow!("cancelled")));
    assert!(fixture.desktop.state.encoder.is_none());
    assert!(!fixture.desktop.state.work.is_busy());
    assert_eq!(
        fixture.desktop.state.status.headline,
        "FFmpeg setup canceled"
    );

    fixture.desktop.offer_encoder();
    assert!(fixture.desktop.begin_encoder_download());
    assert!(
        !fixture.desktop.encoder_cancelled.load(Ordering::Acquire),
        "the next attempt must not inherit the cancellation"
    );
}

#[test]
fn success_waits_for_an_answer_and_failure_keeps_retry_available() {
    let mut fixture = downloading();

    finish(&mut fixture, false, Err(anyhow!("checksum mismatch")));
    assert_eq!(setup(&fixture).phase, EncoderPhase::Failed);
    assert!(setup(&fixture).download_available);
    assert!(setup(&fixture).message.contains("checksum mismatch"));
    assert!(fixture.desktop.state.work.is_busy());
    assert_eq!(fixture.desktop.state.status.tone, Tone::Failure);
    assert_eq!(fixture.desktop.state.status.headline, "FFmpeg setup failed");

    assert!(
        fixture.desktop.begin_encoder_download(),
        "the user can retry"
    );
    assert!(!setup(&fixture).message.contains("checksum mismatch"));
    finish(&mut fixture, false, Ok(PathBuf::from("ffmpeg")));
    assert_eq!(setup(&fixture).phase, EncoderPhase::Ready);
    assert_eq!(fixture.desktop.state.status.tone, Tone::Success);
    assert_eq!(fixture.desktop.state.status.headline, "FFmpeg ready");
    assert_nothing_started(&mut fixture);
}

#[test]
fn only_cancel_works_while_a_download_is_running() {
    let mut fixture = Fixture::new();

    fixture.desktop.offer_encoder();
    assert!(fixture.desktop.begin_encoder_download());
    report_progress(&mut fixture, MIB);
    let running = setup(&fixture).clone();

    assert!(!fixture.desktop.begin_encoder_download());
    assert_eq!(*setup(&fixture), running);
    assert!(!fixture.desktop.encoder_cancelled.load(Ordering::Acquire));

    fixture.desktop.cancel_encoder_setup();
    let cancelling = setup(&fixture).clone();

    assert!(!fixture.desktop.begin_encoder_download());
    assert_eq!(*setup(&fixture), cancelling);
    assert!(
        fixture.desktop.encoder_cancelled.load(Ordering::Acquire),
        "a second download must not revoke the cancellation"
    );
    assert_eq!(fixture.desktop.state.page, Page::Capture);
}

#[test]
fn unavailable_download_never_starts_a_worker() {
    let mut fixture = Fixture::new();

    fixture.desktop.offer_encoder_from(None);
    let offered = setup(&fixture).clone();

    assert!(!offered.download_available);
    assert!(offered.message.contains("record as WebP"));
    assert_eq!(offered.phase, EncoderPhase::Offered);
    // Checked first, because the action itself would download something without this guard.
    assert!(!fixture.desktop.begin_encoder_download());
    fixture.desktop.download_encoder();
    assert_eq!(*setup(&fixture), offered);
    assert!(fixture.events.is_empty());

    fixture.desktop.cancel_encoder_setup();
    assert!(fixture.desktop.state.encoder.is_none());
    assert_eq!(fixture.desktop.state.page, Page::Capture);
    assert_nothing_started(&mut fixture);
}

#[test]
fn queued_progress_cannot_overwrite_cancelling_or_closed_setup() {
    let mut fixture = downloading();

    report_progress(&mut fixture, MIB);
    assert_eq!(
        setup(&fixture).phase,
        EncoderPhase::Downloading {
            progress: Some(0.25)
        }
    );
    assert!(setup(&fixture).message.contains(&format_size(MIB)));

    fixture.desktop.cancel_encoder_setup();
    let cancelling = setup(&fixture).clone();

    assert_eq!(
        cancelling.phase,
        EncoderPhase::Cancelling {
            progress: Some(0.25)
        }
    );
    report_progress(&mut fixture, 3 * MIB);
    assert_eq!(*setup(&fixture), cancelling);
    fixture.desktop.cancel_encoder_setup();
    assert_eq!(*setup(&fixture), cancelling);

    finish(&mut fixture, true, Err(anyhow!("cancelled")));
    report_progress(&mut fixture, 4 * MIB);
    assert!(fixture.desktop.state.encoder.is_none());
    assert!(!fixture.desktop.state.work.is_busy());
    assert_eq!(
        fixture.desktop.state.status.headline,
        "FFmpeg setup canceled"
    );
}

#[test]
fn late_cancel_does_not_hide_a_successfully_published_encoder() {
    let mut fixture = downloading();

    fixture.desktop.cancel_encoder_setup();
    finish(&mut fixture, true, Ok(PathBuf::from("published-ffmpeg")));
    assert_eq!(fixture.desktop.state.status.headline, "FFmpeg ready");
    assert!(fixture.desktop.state.encoder.is_none());
    assert_nothing_started(&mut fixture);
}

#[test]
fn a_finished_setup_blocks_nothing_and_closes_with_every_answer() {
    let ready = || {
        let mut fixture = downloading();

        finish(&mut fixture, false, Ok(PathBuf::from("ffmpeg")));
        fixture.effects();
        fixture
    };

    // "Record region" goes on with what had to wait.
    let mut fixture = ready();

    fixture.desktop.record_with_encoder();
    assert!(fixture.desktop.state.encoder.is_none());
    assert!(matches!(
        fixture.desktop.state.work,
        Work::Selecting(SelectionPurpose::Recording) | Work::Idle
    ));

    let mut fixture = ready();

    fixture.desktop.cancel_encoder_setup();
    assert!(fixture.desktop.state.encoder.is_none());
    assert_nothing_started(&mut fixture);

    // A shortcut does not leave the dialog behind.
    let mut fixture = ready();

    fixture.desktop.run(TrayAction::Region);
    assert!(fixture.desktop.state.encoder.is_none());
    assert!(fixture.desktop.state.work.is_busy());

    let mut fixture = ready();

    fixture.desktop.quit_requested();
    assert!(matches!(fixture.effects()[..], [Effect::Quit]));

    // It answers nothing before the encoder is there.
    let mut fixture = downloading();

    fixture.desktop.record_with_encoder();
    assert!(matches!(
        setup(&fixture).phase,
        EncoderPhase::Downloading { .. }
    ));
}

#[test]
fn recording_as_webp_needs_no_encoder() {
    let mut fixture = Fixture::with_config(|config| {
        config.recording_format = RecordingFormat::Mp4;
    });

    fixture.desktop.offer_encoder();
    fixture.desktop.record_as_webp();
    assert!(fixture.desktop.state.encoder.is_none());
    assert_eq!(
        fixture.saved_config().recording_format,
        RecordingFormat::Webp
    );
    assert!(matches!(
        fixture.desktop.state.work,
        Work::Selecting(SelectionPurpose::Recording) | Work::Idle
    ));

    let mut fixture = downloading();
    let format = fixture.saved_config().recording_format;

    fixture.desktop.record_as_webp();
    assert_eq!(fixture.saved_config().recording_format, format);
    assert!(fixture.desktop.state.encoder.is_some());
}

#[test]
fn recording_as_webp_keeps_an_unsaved_draft() {
    let mut fixture = Fixture::with_config(|config| {
        config.recording_format = RecordingFormat::Mp4;
    });

    fixture
        .desktop
        .edit_settings(|draft| draft.lifetime_seconds = 3600);
    fixture.desktop.offer_encoder();
    fixture.desktop.record_as_webp();
    let settings = &fixture.desktop.state.settings;

    assert_eq!(
        settings.draft.lifetime_seconds, 3600,
        "the unsaved change is gone"
    );
    assert!(settings.dirty);
}

#[test]
fn a_failure_names_no_address() {
    let mut fixture = downloading();
    let reason = anyhow!("error sending request for url (https://files.example/ffmpeg.zip)");

    finish(&mut fixture, false, Err(reason));
    let message = &setup(&fixture).message;

    assert!(!message.contains("files.example"));
    assert_eq!(message, "FFmpeg could not be installed. Try again.");

    assert!(fixture.desktop.begin_encoder_download());
    finish(
        &mut fixture,
        false,
        Err(refused_request().context("download")),
    );
    assert_eq!(
        setup(&fixture).message,
        "FFmpeg could not be downloaded. Check your internet connection and try again."
    );
}

/// What the library reports when nobody answers, without asking any network.
fn refused_request() -> anyhow::Error {
    // The download does the same before its first request.
    sharer::upload::ensure_tls_provider();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    // Nothing ever listens on the port of an address that was closed again.
    let address = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .unwrap();

    runtime
        .block_on(reqwest::get(format!("http://{address}/ffmpeg.zip")))
        .unwrap_err()
        .into()
}
