//! What a button puts on the clipboard, and how the user hears about it.
//!
//! Decoding a large image takes a moment, so its answer is collected by [`Desktop::tick`].

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError},
    },
};

use anyhow::{Context as _, Result};
use sharer::clipboard::{self, ImageSource};

use super::{desktop::Desktop, fault::FAULT, history::LocalFileAction, state::NoticeArea};

/// An image that is on its way to the clipboard.
#[derive(Debug)]
pub(super) struct Copying {
    area: NoticeArea,
    path: PathBuf,
    outcome: Receiver<Result<()>>,
    /// The image is only wanted for as long as this is there.
    _wish: Arc<()>,
}

impl Desktop {
    /// Whether the answer to something that the user has asked for is still to come.
    pub(crate) const fn expects_an_answer(&self) -> bool {
        self.copying.is_some() || self.is_asking_a_drive()
    }

    /// Copy a text and tell whether it has arrived. `what` begins with a capital letter.
    pub(super) fn copy_text(&mut self, area: NoticeArea, what: &str, text: &str) {
        self.copy_with(area, what, || clipboard::copy_text(text));
    }

    /// The same for a link of a host, in its safe spelling.
    pub(super) fn copy_web_link(&mut self, area: NoticeArea, what: &str, link: &str) {
        self.copy_with(area, what, || clipboard::copy_link(link));
    }

    /// Forget what is still on its way to the clipboard. It would replace something newer there.
    pub(super) fn withdraw_copies(&mut self) {
        self.copying = None;
        self.withdraw_file_copy();
    }

    /// Copy the image of a file. A newer wish takes the place of an earlier one.
    pub(super) fn copy_image(&mut self, area: NoticeArea, path: &Path) {
        self.withdraw_copies();
        let wish = Arc::new(());
        let mark = Arc::downgrade(&wish);

        self.copying = Some(Copying {
            area,
            path: path.to_owned(),
            outcome: clipboard::copy_image(ImageSource::File(path.to_owned()), move || {
                mark.strong_count() > 0
            }),
            _wish: wish,
        });
        self.poll_copying();
    }

    /// Tell how the last copy went. Returns whether there was something to tell.
    pub(super) fn poll_copying(&mut self) -> bool {
        let Some(copying) = &self.copying else {
            return false;
        };
        let result = match copying.outcome.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!(FAULT)),
            Err(TryRecvError::Empty) => return false,
        };
        let Some(Copying { area, path, .. }) = self.copying.take() else {
            return false;
        };
        let is_shown = Path::new(&self.state.latest.receipt.local_path) == path;
        // The latest result can be another one by now. This answer is not about it.
        let area = if area == NoticeArea::Latest && !is_shown {
            NoticeArea::Application
        } else {
            area
        };
        let action = LocalFileAction::CopyImage;

        self.answer_file_action(
            area,
            &path,
            result
                .map(|()| action.success().to_owned())
                .context(action.failure()),
        );

        true
    }

    fn copy_with(&mut self, area: NoticeArea, what: &str, copy: impl FnOnce() -> Result<()>) {
        self.withdraw_copies();
        let result = copy()
            .map(|()| format!("{what} copied to clipboard"))
            .with_context(|| format!("Could not copy the {}", what.to_ascii_lowercase()));

        self.notify_result(area, result);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use crate::app::{artifact::CaptureTarget, history::LocalFileAction, tests::support::Fixture};

    #[test]
    fn a_file_that_is_no_image_is_told_beside_its_button() {
        let mut fixture = Fixture::new();
        let path = fixture.directory.path().join("invoice.png");

        std::fs::write(&path, "<html>").unwrap();
        fixture.desktop.state.latest.receipt.local_path = path.to_string_lossy().into_owned();
        fixture
            .desktop
            .run_file_action(CaptureTarget::Latest, LocalFileAction::CopyImage);

        while fixture.desktop.expects_an_answer() {
            assert!(fixture.desktop.needs_tick());
            fixture.desktop.tick(Instant::now());
            std::thread::yield_now();
        }

        let notice = fixture.desktop.state.notice.take().unwrap();

        assert!(notice.failed);
        assert_eq!(
            notice.text,
            "Could not copy the image: it is damaged, or it is not an image"
        );
    }
}
