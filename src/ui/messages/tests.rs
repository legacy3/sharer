//! What becomes a message, and where it stands.

use std::time::Instant;

use super::*;
use crate::app::{
    desktop::DesktopEvent,
    history::{HistoryRow, RowToken},
    job::{FailureStage, JobResult},
    shell::testing::LoneDesktop,
    state::{
        Failure, HistoryLoad, NoticeArea, SettingsRefusal, Status, StatusKind, UploadWork, Work,
    },
};

fn on(page: Page) -> LoneDesktop {
    let mut fixture = LoneDesktop::new();

    fixture.desktop().show_page(page);
    fixture.desktop().state.history.load = HistoryLoad::Loaded;
    fixture
}

fn uploaded() -> Status {
    Status::new(Tone::Success, "Uploaded", "Link copied to clipboard")
}

fn shown(change: &Change) -> Option<&str> {
    match change {
        Change::Show(message) => Some(&message.headline),
        Change::Keep | Change::Remove => None,
    }
}

#[test]
fn a_result_is_announced_once_on_a_page_that_does_not_show_it() {
    let mut fixture = on(Page::History);
    let mut announced = Announced::default();

    fixture.desktop().tell(uploaded());
    let state = &mut fixture.desktop().state;

    state.latest.outcome = uploaded();
    let first = announced.status_change(state);
    let second = announced.status_change(state);

    assert_eq!(shown(&first), Some("Uploaded"));
    assert!(matches!(&first, Change::Show(message) if message.leads_to_capture));
    assert_eq!(second, Change::Keep);
}

#[test]
fn an_upload_that_the_page_shows_needs_no_message() {
    let mut fixture = on(Page::History);
    let row = |entry_id| HistoryRow {
        token: RowToken {
            generation: 1,
            entry_id,
        },
        ..HistoryRow::default()
    };

    fixture.desktop().tell(uploaded());
    let state = &mut fixture.desktop().state;

    state.latest.outcome = uploaded();
    state.latest.receipt.entry_id = 7;
    state.history.rows = vec![row(7)];

    assert_eq!(Announced::default().status_change(state), Change::Remove);

    // Its row disappears, so somebody has to say what happened.
    state.history.filter = HistoryFilter::LocalOnly;
    assert_eq!(
        shown(&Announced::default().status_change(state)),
        Some("Uploaded")
    );

    state.history.filter = HistoryFilter::All;
    state.history.rows = vec![row(8)];
    assert_eq!(
        shown(&Announced::default().status_change(state)),
        Some("Uploaded")
    );
}

#[test]
fn good_news_wait_for_the_row_that_may_tell_them() {
    let mut fixture = on(Page::History);
    let mut announced = Announced::default();
    let row = HistoryRow {
        token: RowToken {
            generation: 1,
            entry_id: 7,
        },
        ..HistoryRow::default()
    };

    fixture.desktop().tell(uploaded());
    let state = &mut fixture.desktop().state;

    state.latest.outcome = uploaded();
    state.latest.receipt.entry_id = 7;
    state.history.load = HistoryLoad::Checking;
    assert_eq!(announced.status_change(state), Change::Keep);

    state.history.load = HistoryLoad::Loaded;
    state.history.rows = vec![row];
    assert_eq!(announced.status_change(state), Change::Remove);

    // Another capture lands on a page that does not list it.
    fixture.desktop().tell(uploaded());
    let state = &mut fixture.desktop().state;

    state.latest.receipt.entry_id = 8;
    state.history.load = HistoryLoad::Checking;
    assert_eq!(announced.status_change(state), Change::Keep);
    state.history.load = HistoryLoad::Loaded;
    assert_eq!(shown(&announced.status_change(state)), Some("Uploaded"));

    // What went wrong does not wait.
    fixture
        .desktop()
        .tell(Status::new(Tone::Failure, "Upload failed", ""));
    let state = &mut fixture.desktop().state;

    state.latest.outcome = Status::clone(&state.status);
    state.history.load = HistoryLoad::Checking;
    assert_eq!(
        shown(&announced.status_change(state)),
        Some("Upload failed")
    );
}

#[test]
fn a_failed_capture_leads_to_the_page_that_knows_why() {
    let mut fixture = on(Page::History);
    let desktop = fixture.desktop();
    let failure = Failure::new(FailureStage::Capture, "no screen was found");

    desktop.handle(
        DesktopEvent::Job(JobResult::Error {
            failure,
            payload: None,
        }),
        Instant::now(),
    );

    let Change::Show(message) = Announced::default().status_change(&desktop.state) else {
        panic!("the failure happened behind another page");
    };

    assert!(message.leads_to_capture);
    assert_eq!(message.detail, "");
}

#[test]
fn the_settings_say_themselves_what_an_upload_needs() {
    let mut fixture = on(Page::Settings);
    let desktop = fixture.desktop();

    desktop.tell(Status::setup_required());
    let state = &mut desktop.state;

    assert_eq!(Announced::default().status_change(state), Change::Remove);

    state.page = Page::History;
    assert_eq!(
        shown(&Announced::default().status_change(state)),
        Some("Setup required")
    );
}

#[test]
fn what_the_capture_page_has_told_is_not_repeated_elsewhere() {
    let mut fixture = on(Page::Capture);
    let mut announced = Announced::default();

    fixture.desktop().tell(uploaded());

    assert_eq!(
        announced.status_change(&fixture.desktop().state),
        Change::Remove
    );
    fixture.desktop().show_page(Page::History);
    assert_eq!(
        announced.status_change(&fixture.desktop().state),
        Change::Keep
    );
}

#[test]
fn a_running_job_takes_the_last_message_away() {
    let mut fixture = on(Page::History);
    let mut announced = Announced::default();

    fixture
        .desktop()
        .tell(Status::new(Tone::Working, "Uploading", ""));

    assert_eq!(
        announced.status_change(&fixture.desktop().state),
        Change::Remove
    );
}

#[test]
fn a_message_about_the_setup_leaves_once_the_settings_are_complete() {
    let mut fixture = on(Page::History);
    let mut announced = Announced::default();
    let mut tell = |status| {
        fixture.desktop().tell(status);

        announced.status_change(&fixture.desktop().state)
    };
    let required = tell(Status::setup_required());

    assert_eq!(shown(&required), Some("Setup required"));
    assert_eq!(tell(Status::settings_saved()), Change::Remove);
}

#[test]
fn a_page_that_shows_the_reason_gets_no_message_about_it() {
    let mut fixture = on(Page::Settings);
    let desktop = fixture.desktop();

    let refused = Status::new(
        Tone::Failure,
        "Settings not saved",
        "The folder does not exist",
    )
    .of_kind(StatusKind::SettingsRefused);

    desktop.state.settings.error = Some(SettingsRefusal {
        reason: refused.detail.clone(),
        ..SettingsRefusal::default()
    });
    desktop.tell(refused);
    assert_eq!(
        Announced::default().status_change(&desktop.state),
        Change::Remove
    );

    // The reason leaves the page with the next change of the draft.
    desktop.state.settings.error = None;
    assert_eq!(
        shown(&Announced::default().status_change(&desktop.state)),
        Some("Settings not saved")
    );
}

#[test]
fn only_failed_actions_become_messages_and_each_attempt_counts() {
    let mut fixture = on(Page::History);
    let mut announced = Announced::default();
    let desktop = fixture.desktop();
    let attempt = |desktop: &mut Desktop, failed| {
        desktop.notify(
            NoticeArea::History,
            "Could not open the file: it no longer exists",
            failed,
        );
    };
    let mut change = |desktop: &Desktop| announced.notice_change(&desktop.state, &Change::Keep);

    attempt(desktop, false);
    assert_eq!(change(desktop), Change::Remove);

    for _ in 0..2 {
        attempt(desktop, true);
        assert_eq!(shown(&change(desktop)), Some("Could not open the file"));
        assert_eq!(change(desktop), Change::Keep);
    }
}

fn message() -> Message {
    Message {
        tone: Tone::Failure,
        headline: "Upload failed".into(),
        detail: SharedString::default(),
        leads_to_capture: true,
        is_brief: false,
    }
}

#[test]
fn a_reason_to_wait_is_no_failure_and_ends_with_the_job() {
    let mut fixture = on(Page::History);
    let mut announced = Announced::default();

    let desktop = fixture.desktop();

    desktop.state.work = Work::Uploading(UploadWork::default());
    desktop.ask_to_wait(NoticeArea::History, "or cancel it first");
    let state = &mut desktop.state;

    let Change::Show(message) = announced.notice_change(state, &Change::Keep) else {
        panic!("the user has to know why nothing happens");
    };

    assert_eq!(message.headline, "Wait until the upload is finished");
    assert_eq!(message.detail, "Or cancel it first.");
    assert_eq!(message.tone, Tone::Caution);
    assert!(message.is_brief);
    assert!(!announced.has_waited(state));

    state.work = Work::Idle;
    assert!(announced.has_waited(state));
}

/// The numbers of the messages that float, from the oldest to the newest.
fn numbers(announced: &Announced) -> Vec<u64> {
    announced
        .floating()
        .into_iter()
        .map(|(_, number, _)| number)
        .collect()
}

#[test]
fn the_newest_message_comes_last_and_the_same_words_are_new_again() {
    let mut announced = Announced::default();
    let show = || Change::Show(message());

    announced.settle(Topic::Status, Change::Remove, true);
    assert_eq!(numbers(&announced), Vec::<u64>::new());

    announced.settle(Topic::Notice, show(), true);
    announced.settle(Topic::Status, show(), true);
    assert_eq!(numbers(&announced), [2, 3]);

    // Nothing is new about them.
    announced.settle(Topic::Status, Change::Keep, true);
    announced.settle(Topic::Notice, Change::Keep, true);
    assert_eq!(numbers(&announced), [2, 3]);

    announced.settle(Topic::Notice, show(), true);
    assert_eq!(numbers(&announced), [3, 6]);
    assert!(matches!(
        announced.floating().last(),
        Some((Topic::Notice, ..))
    ));

    announced.settle(Topic::Status, Change::Remove, true);
    assert_eq!(numbers(&announced), [6]);
}

#[test]
fn an_unread_message_moves_between_the_settings_and_the_other_pages() {
    let mut announced = Announced::default();

    announced.settle(Topic::Status, Change::Show(message()), false);
    assert_eq!(numbers(&announced), Vec::<u64>::new());
    assert_eq!(announced.about_status.unread, Some(message()));

    announced.settle(Topic::Status, Change::Keep, true);
    assert_eq!(numbers(&announced), [2]);

    announced.settle(Topic::Status, Change::Keep, false);
    assert_eq!(numbers(&announced), Vec::<u64>::new());
    assert_eq!(announced.about_status.unread, Some(message()));
}

#[test]
fn the_same_sentence_does_not_come_twice_at_once() {
    let mut fixture = on(Page::History);
    let desktop = fixture.desktop();
    let mut announced = Announced::default();

    desktop.tell(Status::new(
        Tone::Failure,
        "Upload failed",
        "Worker stopped",
    ));
    desktop.notify(NoticeArea::Latest, "Worker stopped", true);
    let status = announced.status_change(&desktop.state);

    assert_eq!(
        announced.notice_change(&desktop.state, &status),
        Change::Keep
    );
}
