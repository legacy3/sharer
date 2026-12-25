//! Pages, searches, and the identity of the rows they show.

use super::*;

/// What the footer below the rows is made of.
#[derive(Debug, Eq, PartialEq)]
struct Footer {
    total: u64,
    /// Whether the total counts all items instead of matches.
    unfiltered: bool,
    page: usize,
    pages: usize,
}

fn footer(desktop: &Desktop) -> Footer {
    let history = &desktop.state.history;

    Footer {
        total: history.total,
        unfiltered: history.is_unfiltered(),
        page: history.page,
        pages: history.page_count(),
    }
}

fn search(desktop: &mut Desktop, query: &str, filter: HistoryFilter) {
    desktop.search_history(query.to_owned(), filter);
    desktop.wait_for_history();
}

fn next_page(desktop: &mut Desktop) {
    desktop.next_history_page();
    desktop.wait_for_history();
}

/// Sixty records, every other one with a public link.
fn with_uploads() -> Fixture {
    let mut fixture = Fixture::new();
    let storage = fixture.open_storage();

    for index in 0..60 {
        storage
            .insert_history(&HistoryEntry {
                id: 0,
                created_at: index + 1,
                uploaded_at: 0,
                filename: format!("capture-{index}.png"),
                size_bytes: 42,
                link: if index % 2 == 0 {
                    format!("https://public.example/{index}")
                } else {
                    String::new()
                },
                delete_url: "https://delete.example/private-token".to_owned(),
                local_path: String::new(),
                expires_at: String::new(),
            })
            .unwrap();
    }

    open_history(&mut fixture);

    fixture
}

#[test]
fn search_and_filter_reset_pages_and_expire_old_action_tokens() {
    let mut fixture = with_uploads();
    let desktop = &mut fixture.desktop;

    next_page(desktop);
    assert_eq!(desktop.state.history.page, 1);
    let previous = first_row(desktop);

    search(desktop, "", HistoryFilter::All);
    assert_eq!(
        desktop.state.history.page, 1,
        "reopening an unchanged search retains its page"
    );
    assert_eq!(desktop.history_row(previous.token), Some(&previous));

    search(desktop, "capture", HistoryFilter::Uploaded);
    assert_eq!(
        footer(desktop),
        Footer {
            total: 30,
            unfiltered: false,
            page: 0,
            pages: 2,
        }
    );
    assert_eq!(desktop.state.history.rows.len(), 25);
    assert!(!desktop.state.history.has_previous());
    assert!(desktop.state.history.has_next());
    assert!(desktop.history_row(previous.token).is_none());
    assert!(
        desktop
            .state
            .history
            .rows
            .iter()
            .all(HistoryRow::is_uploaded)
    );

    next_page(desktop);
    assert_eq!(desktop.state.history.rows.len(), 5);
    assert!(desktop.state.history.has_previous());
    desktop.sort_history(HistorySortColumn::Filename);
    desktop.wait_for_history();
    assert_eq!(desktop.state.history.page, 0);
    assert_eq!(desktop.state.history.filter, HistoryFilter::Uploaded);
    assert_eq!(desktop.state.history.query, "capture");
    assert_eq!(first_row(desktop).filename, "capture-0.png");
}

#[test]
fn deletion_links_are_not_searchable_and_every_filter_counts_its_own_items() {
    let mut fixture = with_uploads();
    let desktop = &mut fixture.desktop;

    next_page(desktop);
    search(desktop, "private-token", HistoryFilter::All);
    assert_eq!(
        footer(desktop),
        Footer {
            total: 0,
            unfiltered: false,
            page: 0,
            pages: 1,
        }
    );
    assert_eq!(desktop.state.history.rows.len(), 0);
    assert!(!desktop.state.history.has_next());

    search(desktop, "", HistoryFilter::LocalOnly);
    assert_eq!(desktop.state.history.total, 30);
    assert_eq!(desktop.state.history.rows.len(), 25);
    assert!(
        desktop
            .state
            .history
            .rows
            .iter()
            .all(|row| !row.is_uploaded())
    );

    search(desktop, "", HistoryFilter::All);
    assert_eq!(
        footer(desktop),
        Footer {
            total: 60,
            unfiltered: true,
            page: 0,
            pages: 3,
        }
    );
}

#[test]
fn a_record_is_shown_on_its_page_of_the_whole_archive() {
    let mut fixture = with_uploads();
    let oldest = fixture
        .open_storage()
        .history_page(59, 1)
        .unwrap()
        .remove(0);

    search(
        &mut fixture.desktop,
        "matches nothing",
        HistoryFilter::LocalOnly,
    );
    fixture.desktop.show_history_entry(oldest.id);
    fixture.desktop.wait_for_history();

    assert_eq!(
        footer(&fixture.desktop),
        Footer {
            total: 60,
            unfiltered: true,
            page: 2,
            pages: 3,
        }
    );
    assert_eq!(
        fixture
            .desktop
            .state
            .history
            .rows
            .last()
            .unwrap()
            .token
            .entry_id,
        oldest.id
    );
}

#[test]
fn a_new_receipt_reloads_the_page_without_changing_the_search() {
    let mut fixture = with_uploads();
    let newest = fixture.open_storage().history_page(0, 1).unwrap().remove(0);

    // The interface may hold newer text back until the user stops typing. The reload must
    // neither apply nor forget anything on its own.
    finish_job(&mut fixture, newest.clone());
    assert!(fixture.desktop.state.history.is_checking());
    fixture.desktop.wait_for_history();
    assert_eq!(fixture.desktop.state.history.query, "");
    assert_eq!(fixture.desktop.state.history.total, 60);

    search(&mut fixture.desktop, "capture-5", HistoryFilter::All);
    assert_eq!(fixture.desktop.state.history.page, 0);
    assert_eq!(fixture.desktop.state.history.total, 11);

    finish_job(&mut fixture, newest);
    fixture.desktop.wait_for_history();
    assert_eq!(fixture.desktop.state.history.query, "capture-5");
    assert_eq!(fixture.desktop.state.history.total, 11);
}

#[test]
fn records_are_still_found_by_the_folder_that_is_away() {
    let mut fixture = Fixture::new();
    let storage = fixture.open_storage();
    let folder = fixture.directory.path().join("unplugged");

    for index in 0..61 {
        let name = format!("capture-{index}.png");

        storage
            .insert_history(&HistoryEntry::local(name.clone(), 1, &folder.join(name)))
            .unwrap();
    }

    open_history(&mut fixture);
    let desktop = &mut fixture.desktop;

    search(desktop, "unplugged", HistoryFilter::LocalOnly);
    assert_eq!(desktop.state.history.total, 61);
    assert_eq!(desktop.state.history.rows.len(), 25);
    assert!(
        desktop
            .state
            .history
            .rows
            .iter()
            .all(HistoryRow::is_out_of_reach)
    );
}

#[test]
fn refreshing_after_local_deletion_recounts_search_and_clamps_page() {
    let mut fixture = Fixture::new();
    let storage = fixture.open_storage();
    let captures = fixture.directory.path().join("searchable-parent");

    std::fs::create_dir(&captures).unwrap();

    for index in 0..26 {
        let path = captures.join(format!("{index}.png"));

        std::fs::write(&path, b"synthetic capture").unwrap();
        storage
            .insert_history(&HistoryEntry::local(
                format!("capture-{index}.png"),
                17,
                &path,
            ))
            .unwrap();
    }

    let desktop = &mut fixture.desktop;

    desktop.window_shown();
    search(desktop, "searchable-parent", HistoryFilter::LocalOnly);
    next_page(desktop);
    assert_eq!(desktop.state.history.page, 1);
    let row = first_row(desktop);

    desktop.ask_delete_local_file(row.token);
    desktop.answer_confirmation(true);
    desktop.wait_for_history();
    assert!(!Path::new(&row.local_path).exists());
    assert_eq!(desktop.state.history.page, 0);
    assert_eq!(desktop.state.history.total, 25);
    assert_eq!(desktop.state.history.rows.len(), 25);
    assert!(!desktop.state.history.has_next());
    assert!(desktop.history_row(row.token).is_none());
    assert_eq!(entry_count(&storage), 25);
}

#[test]
fn action_tokens_survive_reorder_and_reject_missing_rows() {
    let row = |entry_id, path: &str| HistoryRow {
        token: RowToken {
            generation: 1,
            entry_id,
        },
        local_path: path.to_owned(),
        ..HistoryRow::default()
    };
    let original = row(2, "original.png");
    let replacement = row(42, "replacement.png");
    let mut fixture = Fixture::new();
    let desktop = &mut fixture.desktop;

    // Menus capture this token when they open, before a possible change of the list.
    let menu = original.token;

    desktop.state.history.rows = vec![replacement.clone(), original.clone()];
    assert_eq!(desktop.history_row(menu), Some(&original));
    desktop.withdraw_file(Path::new("original.png"));
    assert_eq!(desktop.state.history.rows[0], replacement);
    assert!(!desktop.state.history.rows[1].has_local_file());

    desktop.state.history.rows = vec![replacement.clone()];
    assert!(desktop.history_row(menu).is_none());
    desktop.withdraw_file(Path::new("original.png"));
    assert_eq!(desktop.state.history.rows, [replacement]);
}

#[test]
fn a_reused_record_id_does_not_revive_an_old_menu() {
    let (mut fixture, removed) = with_local_capture();
    let menu = first_row(&fixture.desktop).token;

    fixture.desktop.ask_remove_history_entry(menu);
    fixture.desktop.answer_confirmation(true);
    fixture.desktop.wait_for_history();
    assert_eq!(fixture.desktop.state.history.rows.len(), 0);
    let path = fixture.directory.path().join("reused-id.png");

    std::fs::write(&path, b"synthetic capture").unwrap();
    let reused = fixture
        .open_storage()
        .insert_history(&HistoryEntry::local("reused-id.png".to_owned(), 17, &path))
        .unwrap();

    assert_eq!(reused, removed.id, "SQLite is expected to reuse this ID");
    fixture.desktop.retry_history();
    fixture.desktop.wait_for_history();
    let row = first_row(&fixture.desktop);

    assert_eq!(row.token.entry_id, menu.entry_id);
    assert_eq!(Path::new(&row.local_path), path);
    assert_eq!(fixture.desktop.history_row(row.token), Some(&row));
    assert!(fixture.desktop.history_row(menu).is_none());
    fixture.desktop.ask_delete_local_file(menu);
    assert!(fixture.desktop.state.confirmation.is_none());
}

#[test]
fn a_page_arrives_with_the_ticks_of_the_running_application() {
    let mut fixture = Fixture::new();
    let entry = local_history_capture(fixture.directory.path(), &fixture.open_storage());

    assert!(!fixture.desktop.needs_tick(), "nobody looks at the history");
    fixture.desktop.window_shown();
    assert!(fixture.desktop.needs_tick());
    tick_until_idle(&mut fixture.desktop);
    assert_eq!(fixture.desktop.state.history.load, HistoryLoad::Loaded);
    assert_eq!(fixture.desktop.state.history.total, 1);
    assert_eq!(first_row(&fixture.desktop).local_path, entry.local_path);
}

#[test]
fn a_cancelled_search_rejects_its_answer() {
    let mut fixture = Fixture::new();
    let storage = fixture.open_storage();

    open_history(&mut fixture);

    for name in ["retained.png", "other.png"] {
        storage
            .insert_history(&HistoryEntry::local(name.to_owned(), 1, Path::new("")))
            .unwrap();
    }

    let desktop = &mut fixture.desktop;

    // The answer is already on its way when the user cancels.
    desktop.search_history("retained".to_owned(), HistoryFilter::All);
    let answer = next_reply(desktop);

    assert!(matches!(&answer.page, Ok(page) if page.entries.len() == 1));
    assert!(desktop.state.history.is_checking());
    desktop.cancel_history_check();
    assert!(!desktop.state.history.is_checking());
    desktop.apply_history_reply(answer);
    assert_eq!(desktop.state.history.load, HistoryLoad::Cancelled);
    assert_eq!(desktop.state.history.rows.len(), 0);

    // Identical text is retryable after cancellation, and only the newest query can finish.
    desktop.search_history("retained".to_owned(), HistoryFilter::All);
    assert!(desktop.state.history.is_checking());
    search(desktop, "no-match", HistoryFilter::All);
    assert_eq!(desktop.state.history.rows.len(), 0);
    assert_eq!(
        footer(desktop),
        Footer {
            total: 0,
            unfiltered: false,
            page: 0,
            pages: 1,
        }
    );
    assert_eq!(desktop.state.history.load, HistoryLoad::Loaded);
    search(desktop, "retained", HistoryFilter::All);
    assert_eq!(first_row(desktop).filename, "retained.png");
    assert_eq!(desktop.state.history.rows.len(), 1);
    assert_eq!(entry_count(&storage), 2);
}
