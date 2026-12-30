//! Deferred destructive actions validate the original selection and its database record.

use super::*;
use crate::app::{desktop::LOCK_WAIT, history::FILE_NOT_FOUND};

/// Let the database refuse to forget where a local file was.
fn refuse_cleanup(fixture: &Fixture) -> rusqlite::Connection {
    let connection =
        rusqlite::Connection::open(fixture.directory.path().join("sharer.sqlite3")).unwrap();

    connection
        .execute_batch(
            "CREATE TRIGGER refuse_cleanup BEFORE DELETE ON upload_history
             BEGIN SELECT RAISE(ABORT, 'injected database cleanup failure'); END;",
        )
        .unwrap();

    connection
}

#[test]
fn cancellation_preserves_local_file_and_history_record() {
    let (mut fixture, entry) = with_local_capture();
    let token = first_row(&fixture.desktop).token;

    fixture.desktop.ask_delete_local_file(token);
    let question = fixture
        .desktop
        .state
        .confirmation
        .as_ref()
        .expect("a permanent deletion must be confirmed");

    assert_eq!(question.target, entry.local_path);
    fixture.desktop.answer_confirmation(false);
    assert!(fixture.desktop.state.confirmation.is_none());
    fixture.desktop.answer_confirmation(true);
    assert!(Path::new(&entry.local_path).is_file());
    assert_eq!(stored(&fixture.open_storage(), entry.id), entry);
}

#[test]
fn deleting_a_file_tells_what_is_left_of_it() {
    let mut fixture = Fixture::new();
    let now = chrono::Utc::now().timestamp();
    let storage = fixture.open_storage();

    for (filename, link, uploaded_at) in [
        ("private.png", "", 0),
        ("ended.png", "https://files.example/ended", 1),
        ("public.png", "https://files.example/public", now),
    ] {
        let path = fixture.directory.path().join(filename);

        std::fs::write(&path, "synthetic capture").unwrap();
        storage
            .insert_history(&HistoryEntry {
                link: link.to_owned(),
                uploaded_at,
                expires_at: "3 hours (host policy)".to_owned(),
                ..HistoryEntry::local(filename.to_owned(), 17, &path)
            })
            .unwrap();
    }

    open_history(&mut fixture);
    let rows = fixture.desktop.state.history.rows.clone();

    assert_eq!(rows.len(), 3);

    for row in rows {
        fixture.desktop.ask_delete_local_file(row.token);
        let question = fixture.desktop.state.confirmation.take().unwrap();

        let expected = match row.filename.as_ref() {
            "private.png" => "The file and its history entry are deleted right away",
            "ended.png" => "restored. The history entry is kept.",
            _ => "The public link keeps working, and the history entry is kept.",
        };

        assert!(
            question.description.contains(expected),
            "{}: {}",
            row.filename,
            question.description
        );
    }
}

#[test]
fn removing_an_entry_speaks_only_of_the_links_that_it_has() {
    let mut fixture = Fixture::new();
    let storage = fixture.open_storage();
    let link = "https://files.example/private";

    for (filename, link, delete_url) in [
        ("local.png", "", ""),
        ("public.png", link, ""),
        (
            "deletable.png",
            link,
            "https://delete.example/private-token",
        ),
    ] {
        let path = fixture.directory.path().join(filename);

        std::fs::write(&path, b"synthetic capture").unwrap();
        storage
            .insert_history(&HistoryEntry {
                link: link.to_owned(),
                delete_url: delete_url.to_owned(),
                ..HistoryEntry::local(filename.to_owned(), 17, &path)
            })
            .unwrap();
    }

    open_history(&mut fixture);
    let rows = fixture.desktop.state.history.rows.clone();

    assert_eq!(rows.len(), 3);

    for row in rows {
        fixture.desktop.ask_remove_history_entry(row.token);
        let question = fixture.desktop.state.confirmation.take().unwrap();
        let named = |words| question.description.contains(words);
        let (has_link, can_be_deleted) = match row.filename.as_ref() {
            "local.png" => (false, false),
            "public.png" => (true, false),
            _ => (true, true),
        };

        assert_eq!(named("link"), has_link, "{}", question.description);
        assert_eq!(
            named("deletion link"),
            can_be_deleted,
            "{}",
            question.description
        );
        assert!(named("not deleted"), "{}", question.description);
    }
}

#[test]
fn accepting_stale_selection_cannot_remove_history_or_local_file() {
    for ask in [
        Desktop::ask_delete_local_file,
        Desktop::ask_remove_history_entry,
    ] {
        let (mut fixture, entry) = with_local_capture();
        let token = first_row(&fixture.desktop).token;

        ask(&mut fixture.desktop, token);
        assert!(fixture.desktop.state.confirmation.is_some());
        fixture
            .desktop
            .search_history("different search".to_owned(), HistoryFilter::All);
        // Until the answer is there, the record is still one of the newest ones.
        tick_until_idle(&mut fixture.desktop);
        fixture.desktop.answer_confirmation(true);
        assert!(Path::new(&entry.local_path).is_file());
        assert_eq!(stored(&fixture.open_storage(), entry.id), entry);
        let notice = history_notice(&fixture.desktop);

        assert!(notice.failed);
        assert!(notice.text.contains("history has changed"));
    }
}

#[test]
fn accepting_changed_database_record_preserves_replacement_record_and_file() {
    let (mut fixture, entry) = with_local_capture();
    let storage = fixture.open_storage();
    let token = first_row(&fixture.desktop).token;

    fixture.desktop.ask_remove_history_entry(token);
    change_record(fixture.directory.path(), entry.id);
    let replacement = stored(&storage, entry.id);

    assert_ne!(replacement, entry);
    fixture.desktop.answer_confirmation(true);
    assert_eq!(stored(&storage, entry.id), replacement);
    assert!(Path::new(&entry.local_path).is_file());
    let notice = history_notice(&fixture.desktop);

    assert!(notice.failed);
    assert!(notice.text.contains("history has changed"));
}

#[test]
fn a_changed_record_never_opens_its_deletion_page() {
    let mut fixture = Fixture::new();
    let storage = fixture.open_storage();
    let path = fixture.directory.path().join("capture.png");

    std::fs::write(&path, b"synthetic capture").unwrap();
    storage
        .insert_history(&HistoryEntry {
            link: "https://public.example/capture".to_owned(),
            delete_url: "https://delete.example/private-token".to_owned(),
            ..HistoryEntry::local("capture.png".to_owned(), 17, &path)
        })
        .unwrap();

    open_history(&mut fixture);
    let token = first_row(&fixture.desktop).token;

    fixture.desktop.ask_deletion_page(CaptureTarget::Row(token));
    let question = fixture
        .desktop
        .state
        .confirmation
        .as_ref()
        .expect("the page may delete the upload at once");

    assert_eq!(question.target, "capture.png");
    storage
        .forget_deleted_file(&path.to_string_lossy())
        .unwrap();
    fixture.desktop.answer_confirmation(true);
    let notice = history_notice(&fixture.desktop);

    assert!(notice.failed);
    assert!(notice.text.contains("history has changed"));
}

#[test]
fn a_capture_that_was_never_uploaded_is_deleted_with_its_entry() {
    let (mut fixture, entry) = with_local_capture();

    // The latest result offers the same file on the capture page.
    finish_job(&mut fixture, entry.clone());
    fixture.desktop.wait_for_history();
    let token = first_row(&fixture.desktop).token;

    fixture.desktop.ask_delete_local_file(token);
    fixture.desktop.answer_confirmation(true);
    assert!(!history_notice(&fixture.desktop).failed);
    fixture.desktop.wait_for_history();
    let state = &fixture.desktop.state;

    assert!(!Path::new(&entry.local_path).exists());
    assert_eq!(state.history.total, 0);
    assert_eq!(state.history.recent, []);
    assert!(!state.latest.receipt.history_saved);
    assert!(state.latest.file_is_gone);
    assert_eq!(
        fixture.open_storage().history_entry(entry.id).unwrap(),
        None
    );
}

/// The list shows every state in between, so none of them may say that a file is missing.
#[test]
fn a_deleted_file_is_never_shown_as_a_missing_one() {
    for link in ["", "https://files.example/public"] {
        let mut fixture = Fixture::new();
        let storage = fixture.open_storage();

        for name in ["other.png", "deleted.png"] {
            let path = fixture.directory.path().join(name);

            std::fs::write(&path, "synthetic capture").unwrap();
            storage
                .insert_history(&HistoryEntry {
                    link: link.to_owned(),
                    uploaded_at: i64::from(!link.is_empty()),
                    ..HistoryEntry::local(name.to_owned(), 17, &path)
                })
                .unwrap();
        }

        open_history(&mut fixture);
        let row = fixture
            .desktop
            .state
            .history
            .rows
            .iter()
            .find(|row| row.filename == "deleted.png")
            .unwrap()
            .clone();

        fixture.desktop.ask_delete_local_file(row.token);
        fixture.desktop.answer_confirmation(true);

        // The page has not been read again yet.
        let history = &fixture.desktop.state.history;

        assert!(history.is_checking());

        for rows in [&history.rows, &history.recent] {
            let deleted = rows
                .iter()
                .find(|other| other.token.entry_id == row.token.entry_id);

            assert_eq!(deleted.is_some(), !link.is_empty());
            assert!(rows.iter().all(|row| row.file == LocalFile::Present));
            assert!(deleted.is_none_or(|row| row.local_path.is_empty()));
            assert!(rows.iter().any(|row| row.filename == "other.png"));
        }

        let before = history.rows.clone();

        fixture.desktop.wait_for_history();
        assert_eq!(fixture.desktop.state.history.rows, before);
    }
}

#[test]
fn a_removed_entry_leaves_the_list_at_once() {
    let (mut fixture, _) = with_local_capture();

    fixture
        .desktop
        .ask_remove_history_entry(first_row(&fixture.desktop).token);
    fixture.desktop.answer_confirmation(true);
    let history = &fixture.desktop.state.history;

    assert!(history.is_checking());
    assert_eq!(history.rows, []);
    assert_eq!(history.recent, []);
}

/// Another program can still read the records, or it cannot even do that.
#[test]
fn an_entry_that_cannot_be_removed_right_now_stays_with_its_links() {
    let mut fixture = Fixture::new();
    let mut entry = HistoryEntry {
        link: "https://public.example/capture".to_owned(),
        delete_url: "https://public.example/delete".to_owned(),
        uploaded_at: 1,
        ..HistoryEntry::default()
    };

    entry.id = fixture.open_storage().insert_history(&entry).unwrap();
    open_history(&mut fixture);
    let token = first_row(&fixture.desktop).token;
    let other =
        rusqlite::Connection::open(fixture.directory.path().join("sharer.sqlite3")).unwrap();

    for lock in ["BEGIN IMMEDIATE", "BEGIN EXCLUSIVE"] {
        fixture.desktop.ask_remove_history_entry(token);
        other.execute_batch(lock).unwrap();
        let began = Instant::now();

        fixture.desktop.answer_confirmation(true);
        assert!(began.elapsed() < 10 * LOCK_WAIT, "{lock}");
        other.execute_batch("COMMIT").unwrap();
        let notice = history_notice(&fixture.desktop);

        assert!(notice.failed);
        assert!(
            notice
                .text
                .ends_with("another program is using the ShareR database"),
            "{}",
            notice.text
        );
        assert_eq!(first_row(&fixture.desktop).token, token);
        assert_eq!(stored(&fixture.open_storage(), entry.id), entry);
    }

    fixture.desktop.ask_remove_history_entry(token);
    fixture.desktop.answer_confirmation(true);
    assert!(!history_notice(&fixture.desktop).failed);
    assert_eq!(entry_count(&fixture.open_storage()), 0);
}

#[test]
fn confirmed_local_delete_of_an_upload_only_clears_local_copy_and_runs_once() {
    let mut fixture = Fixture::new();
    let storage = fixture.open_storage();
    let path = fixture.directory.path().join("capture.png");
    let mut entry = HistoryEntry {
        link: "https://public.example/capture".to_owned(),
        uploaded_at: 1,
        ..HistoryEntry::local("capture.png".to_owned(), 17, &path)
    };

    std::fs::write(&path, b"synthetic capture").unwrap();
    entry.id = storage.insert_history(&entry).unwrap();
    open_history(&mut fixture);
    let token = first_row(&fixture.desktop).token;

    fixture.desktop.ask_delete_local_file(token);
    fixture.desktop.answer_confirmation(true);
    let answered = history_notice(&fixture.desktop).clone();

    assert_eq!(answered.text, "File deleted");
    assert!(!answered.failed);
    fixture.desktop.answer_confirmation(true);
    fixture.desktop.wait_for_history();
    assert_eq!(*history_notice(&fixture.desktop), answered);
    assert!(!Path::new(&entry.local_path).exists());
    assert_eq!(
        stored(&fixture.open_storage(), entry.id),
        HistoryEntry {
            local_path: String::new(),
            ..entry
        }
    );
}

/// The file is gone after the first click, so a second one could not forget its record.
#[test]
fn a_deleted_file_loses_its_record_although_another_program_is_writing() {
    let (mut fixture, entry) = with_local_capture();
    let token = first_row(&fixture.desktop).token;
    let other =
        rusqlite::Connection::open(fixture.directory.path().join("sharer.sqlite3")).unwrap();

    fixture.desktop.ask_delete_local_file(token);
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(3 * LOCK_WAIT);
        other.execute_batch("COMMIT").unwrap();

        other
    });

    fixture.desktop.answer_confirmation(true);
    let other = writer.join().unwrap();

    assert!(!Path::new(&entry.local_path).exists());
    assert_eq!(history_notice(&fixture.desktop).text, "File deleted");
    assert_eq!(entry_count(&fixture.open_storage()), 0);

    // Everything else can be repeated, and does not hold up the window for so long.
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let began = Instant::now();

    assert!(fixture.desktop.storage.insert_history(&entry).is_err());
    assert!(began.elapsed() < 10 * LOCK_WAIT);
}

#[test]
fn deleted_file_is_authoritative_when_database_cleanup_fails() {
    let (mut fixture, entry) = with_local_capture();

    // The latest result offers the same file on the capture page.
    finish_job(&mut fixture, entry.clone());
    fixture.desktop.wait_for_history();
    let database = refuse_cleanup(&fixture);
    let token = first_row(&fixture.desktop).token;

    fixture.desktop.ask_delete_local_file(token);
    fixture.desktop.answer_confirmation(true);
    assert!(!Path::new(&entry.local_path).exists());
    let row = first_row(&fixture.desktop);

    assert_eq!(row.token, token);
    assert!(!row.has_local_file());
    assert_eq!(fixture.desktop.state.latest.receipt.local_path, "");
    let notice = history_notice(&fixture.desktop);

    assert!(notice.failed);
    assert!(
        notice
            .text
            .starts_with("The file is deleted, but its history entry")
    );
    assert!(notice.text.contains("injected database"));

    // Its record still names the file, but no later look at the list offers it.
    assert_eq!(stored(&fixture.open_storage(), entry.id), entry);
    drop(database);
    fixture.desktop.retry_history();
    fixture.desktop.wait_for_history();
    assert!(!first_row(&fixture.desktop).has_local_file());
}

#[test]
fn a_folder_with_the_name_of_the_file_is_not_deleted() {
    let (mut fixture, entry) = with_local_capture();
    let path = Path::new(&entry.local_path);
    let token = first_row(&fixture.desktop).token;

    fixture.desktop.ask_delete_local_file(token);
    take_away(path);
    std::fs::create_dir(path).unwrap();
    fixture.desktop.answer_confirmation(true);
    assert_eq!(history_notice(&fixture.desktop).text, FILE_NOT_FOUND);
    assert!(path.is_dir());
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_deleted_keeps_its_actions_and_its_record() {
    use std::os::unix::fs::PermissionsExt as _;

    let (mut fixture, entry) = with_local_capture();
    let folder = Path::new(&entry.local_path).parent().unwrap().to_owned();
    let allow = |mode| {
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
    };

    finish_job(&mut fixture, entry.clone());
    fixture.desktop.wait_for_history();
    let row = first_row(&fixture.desktop);

    fixture.desktop.ask_delete_local_file(row.token);
    allow(0o500);
    fixture.desktop.answer_confirmation(true);
    allow(0o700);
    let notice = history_notice(&fixture.desktop);

    assert!(notice.failed);
    assert!(notice.text.starts_with("Could not delete the file: "));
    assert_eq!(fixture.desktop.state.history.rows, [row]);
    assert_eq!(
        fixture.desktop.state.latest.receipt.local_path,
        entry.local_path
    );
    assert_eq!(stored(&fixture.open_storage(), entry.id), entry);
}

/// Everything a row offers that needs its file.
const FILE_ACTIONS: [fn(&mut Desktop, RowToken); 5] = [
    |desktop, token| desktop.run_file_action(CaptureTarget::Row(token), LocalFileAction::Open),
    |desktop, token| desktop.run_file_action(CaptureTarget::Row(token), LocalFileAction::Reveal),
    |desktop, token| desktop.run_file_action(CaptureTarget::Row(token), LocalFileAction::CopyFile),
    |desktop, token| desktop.upload(CaptureTarget::Row(token)),
    |desktop, token| {
        desktop.ask_delete_local_file(token);
        desktop.answer_confirmation(true);
    },
];

#[test]
fn a_file_action_withdraws_the_file_that_is_gone() {
    for act in FILE_ACTIONS {
        let (mut fixture, entry) = with_local_capture();

        finish_job(&mut fixture, entry.clone());
        fixture.desktop.wait_for_history();
        take_away(&entry.local_path);
        let token = first_row(&fixture.desktop).token;

        act(&mut fixture.desktop, token);
        let state = &fixture.desktop.state;

        assert!(history_notice(&fixture.desktop).failed);
        assert_eq!(state.latest.receipt.local_path, "");

        for row in state.history.rows.iter().chain(&state.history.recent) {
            assert!(!row.has_local_file());
        }

        // Looking at a record does not change it. The rest of the menu goes on working.
        assert_eq!(stored(&fixture.open_storage(), entry.id), entry);
        let token = first_row(&fixture.desktop).token;

        fixture.desktop.ask_remove_history_entry(token);
        assert!(fixture.desktop.state.confirmation.is_some());
    }
}

#[test]
fn a_file_that_could_not_be_checked_is_still_offered() {
    for act in FILE_ACTIONS {
        let mut fixture = Fixture::new();
        let storage = fixture.open_storage();
        let mut entry = local_history_capture(fixture.directory.path(), &storage);
        let blocked = Path::new(&entry.local_path).join("inside-a-file.png");

        // The path leads through a regular file, so nobody can tell what is there.
        entry.local_path = blocked.display().to_string();
        entry.id = storage.insert_history(&entry).unwrap();
        finish_job(&mut fixture, entry.clone());
        open_history(&mut fixture);
        let row = first_row(&fixture.desktop);

        assert_eq!(row.token.entry_id, entry.id);
        act(&mut fixture.desktop, row.token);
        assert!(history_notice(&fixture.desktop).failed);
        assert_eq!(first_row(&fixture.desktop), row);
        assert_eq!(
            fixture.desktop.state.latest.receipt.local_path,
            entry.local_path
        );
        assert_eq!(stored(&storage, entry.id), entry);
    }
}

#[test]
fn only_a_file_that_is_certainly_gone_leaves_the_capture_page() {
    for (filename, is_gone) in [("missing.png", true), ("unreachable.png", false)] {
        let mut fixture = Fixture::new();
        let storage = fixture.open_storage();
        let directory = fixture.directory.path();
        let entries = [
            directory.join("missing.png"),
            directory.join("unplugged").join("unreachable.png"),
        ]
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let mut entry = HistoryEntry::local(name, 1, &path);

            entry.id = storage.insert_history(&entry).unwrap();
            entry
        });
        let latest = entries
            .iter()
            .find(|entry| entry.filename == filename)
            .unwrap();

        finish_job(&mut fixture, latest.clone());
        open_history(&mut fixture);
        let state = &fixture.desktop.state;

        assert_eq!(state.latest.receipt.local_path.is_empty(), is_gone);
        assert_eq!(state.notice, None, "the rows say it, and nobody has asked");

        for entry in &entries {
            assert_eq!(stored(&storage, entry.id), *entry);
        }
    }
}

#[test]
fn files_are_back_as_soon_as_their_folder_is() {
    let (mut fixture, entry) = with_local_capture();
    let folder = Path::new(&entry.local_path).parent().unwrap().to_owned();
    let elsewhere = fixture.directory.path().join("unplugged");
    let desktop = &mut fixture.desktop;

    // The drive with the captures is removed while the list is open, and then looked at.
    move_folder(&folder, &elsewhere);
    desktop.run_file_action(
        CaptureTarget::Row(first_row(desktop).token),
        LocalFileAction::Open,
    );
    assert_eq!(
        history_notice(desktop).text,
        "Could not open the file: its folder cannot be reached right now"
    );
    assert_eq!(first_row(desktop).file, LocalFile::Present);
    desktop.retry_history();
    desktop.wait_for_history();
    assert_eq!(first_row(desktop).file, LocalFile::Unreachable);
    assert!(first_row(desktop).has_local_file(), "it is only away");

    move_folder(&elsewhere, &folder);
    // Nothing has to be loaded again before the file can be used.
    desktop.ask_delete_local_file(first_row(desktop).token);
    assert!(desktop.state.confirmation.take().is_some());
    desktop.retry_history();
    desktop.wait_for_history();
    assert_eq!(first_row(desktop).file, LocalFile::Present);
    assert_eq!(stored(&fixture.open_storage(), entry.id), entry);
}

#[test]
fn a_missing_file_only_withdraws_the_answer_about_that_file() {
    for (area, is_kept) in [
        (NoticeArea::Latest, false),
        (NoticeArea::History, true),
        (NoticeArea::Application, true),
    ] {
        let mut fixture = Fixture::new();
        let storage = fixture.open_storage();
        let entry = local_history_capture(fixture.directory.path(), &storage);

        finish_job(&mut fixture, entry.clone());
        take_away(&entry.local_path);
        let desktop = &mut fixture.desktop;

        desktop.window_shown();
        desktop.notify(area, "synthetic answer", false);
        desktop.wait_for_history();
        assert_eq!(desktop.state.latest.receipt.local_path, "");
        assert_eq!(desktop.state.notice.is_some(), is_kept, "{area:?}");
    }
}

#[test]
fn a_question_belongs_to_the_list_that_was_shown() {
    let (mut fixture, entry) = with_local_capture();
    let token = first_row(&fixture.desktop).token;

    fixture.desktop.ask_remove_history_entry(token);
    fixture.desktop.retry_history();
    fixture.desktop.wait_for_history();

    // The same record is there, but the user has seen another list since.
    assert_eq!(first_row(&fixture.desktop).token.entry_id, entry.id);
    fixture.desktop.answer_confirmation(true);
    assert_eq!(stored(&fixture.open_storage(), entry.id), entry);

    let notice = history_notice(&fixture.desktop);

    assert!(notice.failed);
    assert!(notice.text.contains("history has changed"));
}
