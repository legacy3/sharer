//! Files that somebody else has moved, records that an upload still needs, and unfinished checks.

use super::*;
use crate::app::{
    history::{FILE_NOT_FOUND, LocalFileAction, RECORD_IS_SENT},
    job::FailureStage,
    state::{Failure, Page, UploadWork, Work},
};

/// One capture that is saved here, and an uploaded one without its file.
fn with_two_records() -> (Fixture, HistoryEntry, HistoryEntry) {
    let mut fixture = Fixture::new();
    let storage = fixture.open_storage();
    let local = local_history_capture(fixture.directory.path(), &storage);
    let mut remote = HistoryEntry {
        link: "https://files.example/kept".to_owned(),
        ..HistoryEntry::local("kept.png".to_owned(), 1, Path::new(""))
    };

    remote.id = storage.insert_history(&remote).unwrap();
    open_history(&mut fixture);
    fixture.desktop.show_page(Page::History);

    (fixture, local, remote)
}

fn token_of(desktop: &Desktop, entry: &HistoryEntry) -> RowToken {
    desktop
        .state
        .history
        .rows
        .iter()
        .map(|row| row.token)
        .find(|token| token.entry_id == entry.id)
        .expect("the record must be on the page")
}

/// Pretend that the worker is sending the file of `entry`.
fn send(desktop: &mut Desktop, entry: &HistoryEntry) {
    desktop.state.latest.receipt = entry.clone().into();
    desktop.state.latest.is_source = true;
    desktop.state.work = Work::Uploading(UploadWork::default());
}

#[test]
fn a_record_without_file_and_link_stays_in_the_history() {
    let (mut fixture, local, _) = with_two_records();
    let desktop = &mut fixture.desktop;

    // The row still claims the file, because nobody has looked since.
    take_away(&local.local_path);
    let token = token_of(desktop, &local);

    desktop.open_recent(token);
    assert_eq!(desktop.state.page, Page::History);
    assert!(desktop.state.latest.receipt.is_empty());
    assert_eq!(history_notice(desktop).text, FILE_NOT_FOUND);
    desktop.wait_for_history();
    assert_eq!(
        history_notice(desktop).text,
        FILE_NOT_FOUND,
        "the new page does not tell it a second time in other words"
    );
    let token = token_of(desktop, &local);

    assert!(!desktop.history_row(token).unwrap().has_local_file());

    desktop.open_recent(token);
    assert_eq!(desktop.state.page, Page::History);
    assert_eq!(stored(&fixture.open_storage(), local.id), local);
}

#[test]
fn other_missing_files_do_not_take_the_reason_away() {
    let (mut fixture, local, _) = with_two_records();
    let path = fixture.directory.path().join("other.png");
    let mut other = HistoryEntry::local("other.png".to_owned(), 1, &path);

    std::fs::write(&path, b"x").unwrap();
    other.id = fixture.open_storage().insert_history(&other).unwrap();
    fixture.desktop.retry_history();
    fixture.desktop.wait_for_history();

    let desktop = &mut fixture.desktop;

    // A whole folder was cleaned up.
    take_away(&local.local_path);
    take_away(&path);
    desktop.run_file_action(
        CaptureTarget::Row(token_of(desktop, &local)),
        LocalFileAction::Open,
    );
    desktop.wait_for_history();

    assert_eq!(history_notice(desktop).text, FILE_NOT_FOUND);
    assert!(history_notice(desktop).failed);

    let row = desktop.history_row(token_of(desktop, &other)).unwrap();

    assert!(!row.has_local_file());
}

/// Nobody did anything wrong, and there is nothing that could be done about it.
#[test]
fn a_path_that_leads_to_something_else_is_no_message() {
    let mut fixture = Fixture::new();
    let folder = fixture.directory.path().join("capture.png");

    std::fs::create_dir(&folder).unwrap();
    fixture
        .open_storage()
        .insert_history(&HistoryEntry::local("capture.png".to_owned(), 1, &folder))
        .unwrap();
    open_history(&mut fixture);

    // Every new capture looks at the newest records again.
    fixture.desktop.retry_history();
    fixture.desktop.wait_for_history();

    let state = &fixture.desktop.state;

    assert_eq!(state.history.recent.len(), 1);
    assert!(state.notice.is_none());
    assert!(state.latest.ended.is_none());
}

#[test]
fn the_newest_records_still_work_after_a_cancelled_check() {
    let (mut fixture, local, _) = with_two_records();
    let desktop = &mut fixture.desktop;

    desktop.retry_history();
    desktop.cancel_history_check();
    let recent = desktop
        .state
        .history
        .recent
        .iter()
        .map(|row| row.token)
        .find(|token| token.entry_id == local.id)
        .expect("the newest records stay on screen");

    desktop.ask_delete_local_file(recent);
    assert!(desktop.state.confirmation.is_some());
    desktop.answer_confirmation(true);
    assert!(!Path::new(&local.local_path).exists());
}

#[test]
fn a_record_with_a_link_can_be_shown_without_its_file() {
    let (mut fixture, _, remote) = with_two_records();
    let token = token_of(&fixture.desktop, &remote);

    fixture.desktop.open_recent(token);
    assert_eq!(fixture.desktop.state.page, Page::Capture);
    assert_eq!(fixture.desktop.state.latest.receipt.link, remote.link);
}

#[test]
fn every_file_action_notices_that_the_file_is_gone() {
    for action in [
        LocalFileAction::Open,
        LocalFileAction::Reveal,
        LocalFileAction::CopyFile,
        LocalFileAction::CopyPath,
    ] {
        let (mut fixture, entry, _) = with_two_records();
        let desktop = &mut fixture.desktop;

        take_away(&entry.local_path);
        let token = token_of(desktop, &entry);

        desktop.run_file_action(CaptureTarget::Row(token), action);
        assert_eq!(history_notice(desktop).text, FILE_NOT_FOUND, "{action:?}");
        assert!(history_notice(desktop).failed);
        desktop.wait_for_history();
        let token = token_of(desktop, &entry);

        assert!(!desktop.history_row(token).unwrap().has_local_file());
        assert_eq!(stored(&fixture.open_storage(), entry.id), entry);
    }
}

#[test]
fn deleting_a_file_that_is_already_gone_corrects_the_list() {
    let (mut fixture, entry, _) = with_two_records();
    let desktop = &mut fixture.desktop;
    let token = token_of(desktop, &entry);

    desktop.ask_delete_local_file(token);
    take_away(&entry.local_path);
    desktop.answer_confirmation(true);
    assert_eq!(history_notice(desktop).text, FILE_NOT_FOUND);
    desktop.wait_for_history();
    assert!(!first_row(desktop).has_local_file());
}

#[test]
fn a_record_on_its_way_to_the_host_cannot_lose_its_file_or_itself() {
    let (mut fixture, local, remote) = with_two_records();
    let desktop = &mut fixture.desktop;
    let token = token_of(desktop, &local);

    desktop.ask_delete_local_file(token);
    assert!(desktop.state.confirmation.is_some());
    send(desktop, &local);
    // The question was there first, and the answer comes too late.
    desktop.answer_confirmation(true);
    assert!(Path::new(&local.local_path).is_file());
    assert_eq!(history_notice(desktop).text, RECORD_IS_SENT);

    for ask in [
        Desktop::ask_delete_local_file,
        Desktop::ask_remove_history_entry,
    ] {
        desktop.dismiss_notice();
        ask(desktop, token);
        assert!(desktop.state.confirmation.is_none());
        assert_eq!(history_notice(desktop).text, RECORD_IS_SENT);
    }

    // Other records have nothing to do with it.
    let other = token_of(desktop, &remote);

    desktop.ask_remove_history_entry(other);
    assert!(desktop.state.confirmation.is_some());
}

#[test]
fn a_running_upload_is_shown_and_everything_else_says_why_it_waits() {
    let (mut fixture, local, remote) = with_two_records();
    let desktop = &mut fixture.desktop;

    send(desktop, &local);
    let other = token_of(desktop, &remote);

    desktop.open_recent(other);
    assert_eq!(desktop.state.page, Page::History);
    assert_eq!(
        history_notice(desktop).text,
        "Wait until the upload is finished"
    );

    let own = token_of(desktop, &local);

    desktop.open_recent(own);
    assert_eq!(desktop.state.page, Page::Capture);
    assert!(desktop.state.work.is_uploading());
}

#[test]
fn rows_keep_working_while_the_list_is_checked() {
    let (mut fixture, local, _) = with_two_records();
    let desktop = &mut fixture.desktop;
    let menu = token_of(desktop, &local);

    desktop.retry_history();
    assert!(desktop.state.history.is_checking());
    assert!(
        desktop.history_row(menu).is_none(),
        "an open menu belongs to the previous list"
    );
    desktop.copy_link(CaptureTarget::Row(menu));
    assert_eq!(history_notice(desktop).text, HISTORY_CHANGED);

    let token = token_of(desktop, &local);

    desktop.ask_delete_local_file(token);
    assert!(desktop.state.confirmation.is_some());
    // The answer arrives with the page, and it is about the same unchanged record.
    desktop.wait_for_history();
    desktop.answer_confirmation(true);
    assert!(!Path::new(&local.local_path).exists());
}

#[test]
fn a_failed_upload_is_remembered_until_the_next_attempt() {
    let (mut fixture, local, _) = with_two_records();
    let finish = |fixture: &mut Fixture, failure: Option<FailureStage>| {
        fixture.desktop.handle(
            DesktopEvent::Job(JobResult::Success(Box::new(ProcessedUpload {
                was_unwanted: false,
                was_rescued: false,
                entry: local.clone(),
                history_warning: None,
                clipboard_warning: None,
                copied: None,
                local_copy: Some(PathBuf::from(&local.local_path)),
                capture_warnings: Vec::new(),
                refused_folder: None,
                lost_copy: None,
                upload_failure: failure.map(|stage| Failure::new(stage, "the host is asleep")),
                undecided: None,
                unsaved: None,
                original: None,
            }))),
            Instant::now(),
        );

        let failure = fixture.desktop.state.failed_uploads.get(&local.id);

        failure.map(|failure| failure.reason.clone())
    };

    assert_eq!(
        finish(&mut fixture, Some(FailureStage::Upload)).as_deref(),
        Some("the host is asleep")
    );
    assert_eq!(
        finish(&mut fixture, Some(FailureStage::UploadCancelled)),
        None,
        "whoever cancels an upload knows why there is no link"
    );

    // The record itself knows of an upload that nobody has confirmed.
    finish(&mut fixture, Some(FailureStage::UploadTimedOut));
    assert_eq!(
        finish(&mut fixture, Some(FailureStage::UploadUnanswered)),
        None
    );

    finish(&mut fixture, Some(FailureStage::UploadTimedOut));
    assert_eq!(finish(&mut fixture, None), None);

    // The worker can also fail before it has read the file.
    send(&mut fixture.desktop, &local);
    fixture.desktop.handle(
        DesktopEvent::Job(JobResult::Error {
            failure: Failure::new(FailureStage::Upload, "the file cannot be read"),
            payload: None,
        }),
        Instant::now(),
    );
    assert!(fixture.desktop.state.failed_uploads.contains_key(&local.id));
}

#[test]
fn a_failed_check_keeps_the_technical_words_apart() {
    let (mut fixture, ..) = with_two_records();
    let desktop = &mut fixture.desktop;

    desktop.dismiss_notice();
    desktop.retry_history();
    desktop.apply_history_reply(Reply {
        generation: desktop.history.generation,
        page: Err(anyhow::anyhow!("disk I/O error")),
    });
    assert_eq!(desktop.state.history.load, HistoryLoad::Failed);
    assert_eq!(desktop.state.history.failure, "disk I/O error");
    assert_eq!(
        desktop.state.notice, None,
        "the page tells it in plain words"
    );
    desktop.retry_history();
    assert_eq!(desktop.state.history.failure, "");
}
