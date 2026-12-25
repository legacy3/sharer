//! Deletion links and header values stay out of everything that can end up in a log.

use std::{fmt::Debug, sync::Arc};

use sharer::{
    config::AppConfig,
    history::HistoryEntry,
    upload::{UploadClient, UploadPayload, UploadReceipt, UploadRoute, UploaderKind},
};

use super::support::{custom_upload, history_upload_job, processed};
use crate::app::{
    desktop::DesktopEvent,
    history::HistoryRow,
    job::{JobResult, JobSource, UploadOptions},
    state::{
        Confirmation, ConfirmedAction, HistorySelection, HistoryState, JobFile, Latest, Receipt,
    },
};

/// Part of every deletion link and header value of these tests, and of nothing else.
const SECRET: &str = "c0nfidential";
const ENDPOINT: &str = "https://files.example/upload";

fn deletion_link() -> String {
    format!("https://files.example/delete/{SECRET}")
}

fn entry() -> HistoryEntry {
    HistoryEntry {
        link: "https://files.example/a.png".to_owned(),
        delete_url: deletion_link(),
        ..HistoryEntry::local("a.png".to_owned(), 3, "/captures/a.png".as_ref())
    }
}

fn selection() -> Box<HistorySelection> {
    Box::new(HistorySelection {
        row: row(),
        entry: entry(),
    })
}

fn row() -> HistoryRow {
    HistoryRow {
        delete_link: deletion_link(),
        ..HistoryRow::default()
    }
}

fn upload() -> UploadOptions {
    let mut options = custom_upload(ENDPOINT.to_owned());

    options.uploader.header_name = "X-Token".to_owned();
    options.uploader.header_value = SECRET.to_owned();
    ENDPOINT.clone_into(&mut options.uploader.header_endpoint);
    options
}

/// Fails for a value that shows the secret, in either layout.
fn check(value: &dyn Debug) {
    let output = format!("{value:?} {value:#?}");

    assert!(!output.contains(SECRET), "{output}");
}

#[test]
fn debug_output_leaves_out_deletion_links() {
    let latest = Latest {
        receipt: Receipt::from(entry()),
        ..Latest::default()
    };
    let history = HistoryState {
        rows: vec![row()],
        recent: vec![row()],
        ..HistoryState::default()
    };
    let receipt = UploadReceipt {
        original_name: "a.png".to_owned(),
        size_bytes: 3,
        link: "https://files.example/a.png".to_owned(),
        delete_url: deletion_link(),
        expires_at: String::new(),
    };

    check(&receipt);
    check(&entry());
    check(&latest);
    check(&history);
    check(&JobSource::ExistingLocal(entry()));
    check(&history_upload_job(
        entry(),
        ENDPOINT.to_owned(),
        Arc::default(),
    ));
    check(&DesktopEvent::Job(JobResult::Success(Box::new(processed(
        entry(),
    )))));
    check(&DesktopEvent::Job(JobResult::FileReady {
        file: JobFile::default(),
        saved: Some(Box::new(entry())),
    }));
}

#[test]
fn debug_output_of_questions_leaves_out_deletion_links() {
    let actions = [
        ConfirmedAction::UploadAsItIs {
            file: Box::new(UploadPayload::from_bytes(
                Vec::new(),
                "a.png".to_owned(),
                "image/png".to_owned(),
            )),
            capture: Some(Box::new(entry())),
            options: Box::new(upload()),
        },
        ConfirmedAction::OpenLatestDeletionPage {
            name: "a.png".to_owned(),
            receipt: Box::new(Receipt::from(entry())),
        },
        ConfirmedAction::OpenHistoryDeletionPage(selection()),
        ConfirmedAction::RemoveHistoryEntry(selection()),
        ConfirmedAction::DeleteLocalFile(selection()),
    ];

    for action in actions {
        check(&Confirmation {
            title: "Open the deletion page?",
            description: "It can delete the upload.".into(),
            target: "a.png".to_owned(),
            action_label: "Open",
            action,
        });
    }
}

#[test]
fn debug_output_leaves_out_header_values() {
    let options = upload();
    let config = AppConfig {
        uploader_kind: UploaderKind::Custom,
        upload_header_name: "X-Token".to_owned(),
        upload_header_value: SECRET.to_owned(),
        ..AppConfig::default()
    };
    let client = UploadClient::for_target(&options.uploader, &UploadRoute::Direct).unwrap();
    let mut job = history_upload_job(entry(), ENDPOINT.to_owned(), Arc::default());

    job.upload = Some(options.clone());

    check(&options.uploader);
    check(&options);
    check(&config);
    check(&client);
    check(&job);
}
