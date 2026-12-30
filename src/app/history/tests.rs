//! What the history page promises about searching, row actions, and deleted files.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use sharer::{
    history::{HistoryEntry, HistoryFilter, HistorySort, HistorySortColumn, SortDirection},
    storage::{LocalFile, PlatformStorage},
};

use super::{
    HISTORY_CHANGED, HistoryRow, LocalFileAction, Reply, RowToken, page_count, row_from_entry,
};
use crate::app::{
    artifact::CaptureTarget,
    desktop::{Desktop, DesktopEvent},
    job::{JobResult, ProcessedUpload},
    state::{HistoryLoad, Notice, NoticeArea, UNNAMED},
    tests::support::{
        Fixture, change_record, entry_count, local_history_capture, move_folder, take_away,
    },
};

mod deletion;
mod search;
mod vanished;

/// Open the window and wait for the first page.
fn open_history(fixture: &mut Fixture) {
    fixture.desktop.window_shown();
    fixture.desktop.wait_for_history();
}

/// The history page with one capture that only exists on this computer.
fn with_local_capture() -> (Fixture, HistoryEntry) {
    let mut fixture = Fixture::new();
    let entry = local_history_capture(fixture.directory.path(), &fixture.open_storage());

    open_history(&mut fixture);

    (fixture, entry)
}

/// Make `entry` the latest result, as the capture worker would.
fn finish_job(fixture: &mut Fixture, entry: HistoryEntry) {
    let local_copy = (!entry.local_path.is_empty()).then(|| PathBuf::from(&entry.local_path));

    fixture.desktop.handle(
        DesktopEvent::Job(JobResult::Success(Box::new(ProcessedUpload {
            was_unwanted: false,
            was_rescued: false,
            entry,
            history_warning: None,
            clipboard_warning: None,
            copied: None,
            local_copy,
            capture_warnings: Vec::new(),
            refused_folder: None,
            upload_failure: None,
            undecided: None,
            unsaved: None,
            original: None,
            lost_copy: None,
        }))),
        Instant::now(),
    );
}

fn next_reply(desktop: &mut Desktop) -> Reply {
    desktop
        .history
        .loader
        .wait_for_reply(Duration::from_secs(10))
        .expect("the history worker must answer")
}

/// Collect the background work the way the running application does.
fn tick_until_idle(desktop: &mut Desktop) {
    let deadline = Instant::now() + Duration::from_secs(10);

    while desktop.needs_tick() {
        assert!(Instant::now() < deadline, "the background work never ended");
        desktop.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn first_row(desktop: &Desktop) -> HistoryRow {
    desktop
        .state
        .history
        .rows
        .first()
        .expect("the page must have a row")
        .clone()
}

fn history_notice(desktop: &Desktop) -> &Notice {
    let notice = desktop
        .state
        .notice
        .as_ref()
        .expect("the action must be answered");

    assert_eq!(notice.area, NoticeArea::History);

    notice
}

fn stored(storage: &PlatformStorage, id: i64) -> HistoryEntry {
    storage
        .history_entry(id)
        .unwrap()
        .expect("the record must be kept")
}

#[test]
fn uploaded_entries_without_an_expiry_show_the_host_retention() {
    let uploaded = HistoryEntry {
        id: 1,
        filename: "capture.png".to_owned(),
        size_bytes: 1,
        link: "https://files.example/capture.png".to_owned(),
        delete_url: String::new(),
        expires_at: String::new(),
        local_path: String::new(),
        created_at: 1,
        uploaded_at: 0,
    };
    let local = HistoryEntry {
        link: String::new(),
        ..uploaded.clone()
    };

    assert_eq!(
        row_from_entry(&uploaded, None, 0).expires,
        "Set by the host"
    );
    assert_eq!(row_from_entry(&local, None, 0).expires, "—");
}

/// Older versions have recorded files from the clipboard without a name.
#[test]
fn a_record_without_a_name_can_be_told_from_an_empty_line() {
    let mut fixture = Fixture::new();

    fixture
        .open_storage()
        .insert_history(&HistoryEntry {
            link: "https://files.example/noname".to_owned(),
            ..HistoryEntry::local(String::new(), 3, Path::new(""))
        })
        .unwrap();
    open_history(&mut fixture);

    let desktop = &mut fixture.desktop;
    let row = first_row(desktop);

    assert_eq!(row.filename, UNNAMED);
    desktop.ask_remove_history_entry(row.token);
    assert_eq!(desktop.state.confirmation.as_ref().unwrap().target, UNNAMED);
}

#[test]
fn page_count_always_has_a_visible_first_page() {
    assert_eq!(page_count(0), 1);
    assert_eq!(page_count(25), 1);
    assert_eq!(page_count(26), 2);
}

#[test]
fn history_presentation_retains_raw_action_values() {
    let entry = HistoryEntry {
        id: i64::MAX,
        created_at: 0,
        uploaded_at: 0,
        filename: "image\n\u{202e}gnp.exe".to_owned(),
        expires_at: "soon\u{1b}[2J".to_owned(),
        link: "https://public.example/\u{202e}link".to_owned(),
        delete_url: "https://files.example/delete/fake".to_owned(),
        local_path: "folder/image\n.png".to_owned(),
        size_bytes: 42,
    };
    let row = row_from_entry(&entry, None, 1);

    assert_eq!(
        row.token,
        RowToken {
            generation: 1,
            entry_id: i64::MAX,
        }
    );
    assert_eq!(row.filename, "image\\n\\u{202e}gnp.exe");
    assert_eq!(row.expires, "soon\\u{1b}[2J");
    assert_eq!(row.link, entry.link);
    assert_eq!(row.delete_link, entry.delete_url);
    assert_eq!(row.local_path, entry.local_path);
}

#[test]
fn clicking_headers_selects_and_toggles_each_sort() {
    let (mut fixture, _) = with_local_capture();
    let desktop = &mut fixture.desktop;
    let mut click = |column| {
        desktop.sort_history(column);

        let sort = desktop.state.history.sort;

        assert_eq!(sort.column, column);
        sort.direction
    };

    assert_eq!(
        HistorySort::default(),
        HistorySort {
            column: HistorySortColumn::CreatedAt,
            direction: SortDirection::Descending,
        }
    );

    // Every order starts with what people look for: the first letter, the link that ends
    // soonest, the largest file, and the newest capture.
    for (column, first, second) in [
        (
            HistorySortColumn::Filename,
            SortDirection::Ascending,
            SortDirection::Descending,
        ),
        (
            HistorySortColumn::ExpiresAt,
            SortDirection::Ascending,
            SortDirection::Descending,
        ),
        (
            HistorySortColumn::Size,
            SortDirection::Descending,
            SortDirection::Ascending,
        ),
        (
            HistorySortColumn::CreatedAt,
            SortDirection::Descending,
            SortDirection::Ascending,
        ),
    ] {
        assert_eq!(click(column), first);
        assert_eq!(click(column), second);
        assert_eq!(click(column), first);
    }
}

#[test]
fn a_row_has_its_link_as_soon_as_the_upload_ends() {
    let (mut fixture, local) = with_local_capture();

    finish_job(
        &mut fixture,
        HistoryEntry {
            uploaded_at: local.created_at,
            link: "https://files.example/map.png".to_owned(),
            ..local.clone()
        },
    );

    // The page is still on its way.
    let history = &fixture.desktop.state.history;

    assert!(history.is_checking());
    assert!(history.rows.iter().all(HistoryRow::is_uploaded));
    assert!(history.recent.iter().all(HistoryRow::is_uploaded));
    assert!(first_row(&fixture.desktop).has_local_file());
}
