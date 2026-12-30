//! How a running upload ends early, and what the host may have by then.

use std::{
    sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    time::Duration,
};

use super::problem::{Details, Kind, UploadProblem};

const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Cooperative cancellation handle for an in-flight upload.
#[derive(Debug, Default)]
pub struct UploadCancellation {
    stage: AtomicU8,
}

impl UploadCancellation {
    const IDLE: u8 = 0;
    const CANCELLED: u8 = 1;
    const ABANDONED: u8 = 2;

    /// Create an idle cancellation handle.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            stage: AtomicU8::new(Self::IDLE),
        }
    }

    /// Request cancellation of the current upload.
    ///
    /// Once everything was sent, the host may publish the file.
    /// The upload then goes on until the host has named the deletion link.
    pub fn cancel(&self) {
        self.stage.fetch_max(Self::CANCELLED, Ordering::AcqRel);
    }

    /// End the current upload at once, even if the host has the whole file.
    pub fn abandon(&self) {
        self.stage.store(Self::ABANDONED, Ordering::Release);
    }

    /// Prepare the handle for a new upload.
    pub fn reset(&self) {
        self.stage.store(Self::IDLE, Ordering::Release);
    }

    /// Return whether cancellation has been requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.stage.load(Ordering::Acquire) >= Self::CANCELLED
    }

    /// Return whether nobody waits for the answer of the host any more.
    #[must_use]
    pub fn is_abandoned(&self) -> bool {
        self.stage.load(Ordering::Acquire) >= Self::ABANDONED
    }
}

#[derive(Debug, thiserror::Error)]
#[error("upload canceled")]
pub(super) struct UploadCancelled;

/// Everything was sent, and no usable answer came back.
#[derive(Debug, thiserror::Error)]
pub(super) enum Unanswered {
    #[error("the host may have the file, but sent no link")]
    NoLink(#[source] anyhow::Error),
    /// The public link is the deletion link, so nobody may get it.
    #[error("the host has the file, but its only link would also delete it")]
    OnlyDeletionLink,
}

/// The host has answered that it does not keep the file.
#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error("{0}")]
pub(super) struct Rejected(pub &'static str);

/// Return whether an upload error was caused by explicit cancellation.
#[must_use]
pub fn is_upload_cancelled(error: &(dyn std::error::Error + 'static)) -> bool {
    has_cause::<UploadCancelled>(error)
}

/// Return whether the host may have published the file although the upload failed.
#[must_use]
pub fn is_upload_unanswered(error: &(dyn std::error::Error + 'static)) -> bool {
    has_cause::<Unanswered>(error)
}

/// Say in plain words what ended a request, with the innermost cause.
///
/// The address is left out: a server of one's own can carry a key in it.
pub(super) fn interrupted(error: reqwest::Error) -> anyhow::Error {
    let error = error.without_url();
    // A connection that takes too long is also a timeout, but nobody was there to answer.
    let words = if error.is_connect() {
        "the host could not be reached"
    } else if error.is_timeout() {
        return silent();
    } else {
        "the connection was interrupted"
    };
    let cause = error_chain(&error).skip(1).last();

    UploadProblem {
        kind: Kind::Other,
        words: words.to_owned(),
        details: cause.map(|cause| Details(cause.to_string())),
    }
    .into()
}

fn silent() -> anyhow::Error {
    UploadProblem {
        kind: Kind::Silent,
        words: "the host did not answer in time".to_owned(),
        details: None,
    }
    .into()
}

fn has_cause<E>(error: &(dyn std::error::Error + 'static)) -> bool
where
    E: std::error::Error + 'static,
{
    error_chain(error).any(<dyn std::error::Error>::is::<E>)
}

/// The error itself and everything that has led to it.
pub(super) fn error_chain<'a>(
    error: &'a (dyn std::error::Error + 'static),
) -> impl Iterator<Item = &'a (dyn std::error::Error + 'static)> {
    std::iter::successors(Some(error), |cause| cause.source())
}

/// How far a running upload is, shared by the request and whoever watches it.
#[derive(Debug, Default)]
pub(super) struct Transfer {
    /// Grows with every part that is sent or received.
    steps: AtomicU64,
    is_sent: AtomicBool,
}

impl Transfer {
    pub(super) fn step(&self) {
        self.steps.fetch_add(1, Ordering::Relaxed);
    }

    /// The last byte of the file has left. From now on the host may have all of it.
    pub(super) fn sent(&self) {
        self.is_sent.store(true, Ordering::Release);
    }

    pub(super) fn is_sent(&self) -> bool {
        self.is_sent.load(Ordering::Acquire)
    }

    /// Tell an error from before the last byte from one after it.
    pub(super) fn explained(&self, error: anyhow::Error) -> anyhow::Error {
        let is_told = error.is::<Rejected>() || error.is::<Unanswered>();

        if self.is_sent() && !is_told {
            Unanswered::NoLink(error).into()
        } else {
            error
        }
    }

    /// Wait for a reason to give the upload up.
    ///
    /// The silence counts and not the time altogether, because a large file may take hours.
    /// The system or a slow proxy can still be sending what it took, and nobody sees that here.
    /// So an upload that ends after its last byte leaves open whether the file is public.
    pub(super) async fn given_up(
        &self,
        cancellation: &UploadCancellation,
        patience: Duration,
    ) -> anyhow::Error {
        let pause = POLL_INTERVAL.min(patience);
        let mut seen = 0;
        let mut silence = Duration::ZERO;

        loop {
            let is_sent = self.is_sent();
            let steps = self.steps.load(Ordering::Relaxed);

            if cancellation.is_abandoned() || (cancellation.is_cancelled() && !is_sent) {
                return UploadCancelled.into();
            }

            if steps != seen {
                seen = steps;
                silence = Duration::ZERO;
            } else if silence >= patience {
                return silent();
            }

            tokio::time::sleep(pause).await;
            silence += pause;
        }
    }
}
