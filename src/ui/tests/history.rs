//! The History page over a real archive.

use gpui_kit::ElementId;
use sharer::history::HistoryEntry;

use super::harness::TestApp;
use crate::app::{desktop::Desktop, state::Page};

mod actions;
mod list;
mod moving;
mod search;
mod states;

/// Midday in the past, so that days follow each other in every time zone.
const NOON: i64 = 1_700_000_000;
const DAY: i64 = 86_400;
/// Capability URL of an upload. It must never reach the screen.
const DELETION_LINK: &str = "https://files.example/delete/secret";

/// A capture that was only saved.
fn saved(app: &TestApp<'_>, name: &str, created_at: i64) -> HistoryEntry {
    const SIZE: u64 = 2048;

    let path = app.test.file(name);
    let file = std::fs::File::options().write(true).open(&path).unwrap();

    // The history tells how large the file itself is.
    file.set_len(SIZE).unwrap();

    HistoryEntry {
        created_at,
        ..HistoryEntry::local(name.to_owned(), SIZE, &path)
    }
}

/// A capture with a file and a link that works.
fn shared(app: &TestApp<'_>, name: &str, created_at: i64) -> HistoryEntry {
    HistoryEntry {
        uploaded_at: created_at,
        link: format!("https://files.example/{name}"),
        delete_url: DELETION_LINK.to_owned(),
        expires_at: "Never".to_owned(),
        ..saved(app, name, created_at)
    }
}

/// So many saved captures, one per day. The last one is the newest.
fn many(app: &TestApp<'_>, count: i64) -> Vec<HistoryEntry> {
    (0..count)
        .map(|index| {
            saved(
                app,
                &format!("capture-{index}.png"),
                NOON - (count - index) * DAY,
            )
        })
        .collect()
}

/// List these records and open the page.
fn open(app: &mut TestApp<'_>, records: &[HistoryEntry]) -> Vec<i64> {
    let ids = app.test.archive(records);

    app.change(Desktop::retry_history);
    app.answer_history();
    app.change(|desktop| desktop.show_page(Page::History));

    ids
}

/// The element of a record in the list, or its button of this kind.
fn at(kind: &'static str, id: i64) -> ElementId {
    (kind, id.unsigned_abs()).into()
}

fn is_selected(app: &mut TestApp<'_>, id: i64) -> bool {
    app.find(at("history-row", id)).selected() == Some(true)
}
