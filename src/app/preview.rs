//! Bounded local artifact previews, decoded by one worker outside the UI thread.
//!
//! Requests and answers are bounded: only the newest file counts.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    },
};

use anyhow::Result;
use sharer::presentation::format_size;

use super::{
    desktop::Desktop,
    picture_file::{self, Bounds, Contents, Stamp},
    state::Preview,
};
use crate::ui::words;

/// Every pixel of a QHD display, so that common captures are shown one to one.
pub(super) const BOUNDS: Bounds = Bounds {
    width: 2560,
    height: 1600,
};

#[derive(Debug)]
struct PreviewRequest {
    generation: u64,
    path: PathBuf,
}

#[derive(Debug)]
struct PreviewReply {
    request: PreviewRequest,
    preview: Preview,
    /// What the file was like just before it was read.
    stamp: Option<Stamp>,
}

pub(super) struct Previewer {
    requests: SyncSender<PreviewRequest>,
    replies: Receiver<PreviewReply>,
    /// Locked while the worker publishes, so that a stale thumbnail is never left behind.
    current_generation: Arc<Mutex<u64>>,
    generation: u64,
    path: PathBuf,
    /// What the file was like whose preview is shown.
    decoded: Option<Stamp>,
    /// The same for the last preview of this file, also while it is read again.
    seen: Option<(PathBuf, Stamp)>,
    pending: Option<PreviewRequest>,
}

impl Previewer {
    pub(super) fn new() -> Self {
        let (requests, request_rx) = mpsc::sync_channel(1);
        let (reply_tx, replies) = mpsc::sync_channel(1);
        let current_generation = Arc::new(Mutex::new(0));
        let worker_generation = Arc::clone(&current_generation);
        // A spawn failure closes request_rx; send_pending then exposes an unavailable preview.
        let _ = std::thread::Builder::new()
            .name("sharer-preview".to_owned())
            .spawn(move || decode_requests(&request_rx, &reply_tx, &worker_generation));

        Self {
            requests,
            replies,
            current_generation,
            generation: 0,
            path: PathBuf::new(),
            decoded: None,
            seen: None,
            pending: None,
        }
    }

    /// Follow `path` and move finished work into `preview`. Returns whether it changed.
    pub(super) fn refresh(&mut self, path: &str, preview: &mut Preview) -> bool {
        let path = Path::new(path);
        let mut changed = false;

        // An explicitly cleared receipt starts empty even if its path matches the
        // previous receipt. Invalidate before draining.
        if path != self.path || (!path.as_os_str().is_empty() && preview.is_empty()) {
            self.replace_source(path, preview);
            changed = true;
        }

        match self.replies.try_recv() {
            Ok(reply) if self.accepts(&reply) => {
                self.decoded = reply.stamp;
                self.seen = reply.stamp.map(|stamp| (reply.request.path, stamp));
                *preview = reply.preview;
                changed = true;
            }

            Err(TryRecvError::Disconnected) if preview.is_loading() => {
                *preview = unavailable("Preview could not be loaded.");
                changed = true;
            }

            Ok(_) | Err(_) => {}
        }

        changed | self.send_pending(preview)
    }

    /// The file whose preview is shown, and what it was like. Nothing while it is being read.
    pub(super) fn source(&self) -> Option<(&Path, Stamp)> {
        Some((&self.path, self.decoded?))
    }

    /// What this file was like when somebody could see its preview last.
    pub(super) fn shown(&self, path: &Path) -> Option<Stamp> {
        let (_, stamp) = self.seen.as_ref().filter(|(seen, _)| seen == path)?;

        Some(*stamp)
    }

    /// Read the file again as soon as the preview is refreshed.
    pub(super) fn forget_source(&mut self) {
        self.path.clear();
    }

    pub(super) fn suspend(&mut self) {
        self.next_generation();
        self.path.clear();
        self.pending = None;
    }

    fn replace_source(&mut self, path: &Path, preview: &mut Preview) {
        self.next_generation();
        path.clone_into(&mut self.path);
        // Another capture can get the same name later.
        self.seen.take_if(|(seen, _)| seen != path);
        self.pending = None;
        *preview = Preview::Empty;

        if self.path.as_os_str().is_empty() {
            return;
        }

        *preview = Preview::Loading;
        self.pending = Some(PreviewRequest {
            generation: self.generation,
            path: self.path.clone(),
        });
    }

    /// Give up on everything requested so far and release a thumbnail that is already waiting.
    fn next_generation(&mut self) {
        let mut current = lock(&self.current_generation);

        self.generation = self.generation.wrapping_add(1);
        self.decoded = None;
        *current = self.generation;
        let _ = self.replies.try_recv();
    }

    fn accepts(&self, reply: &PreviewReply) -> bool {
        reply.request.generation == self.generation && reply.request.path == self.path
    }

    /// Returns whether `preview` changed because nobody is left to decode it.
    fn send_pending(&mut self, preview: &mut Preview) -> bool {
        let Some(request) = self.pending.take() else {
            return false;
        };

        match self.requests.try_send(request) {
            Ok(()) => false,

            Err(TrySendError::Full(request)) => {
                self.pending = Some(request);

                false
            }

            Err(TrySendError::Disconnected(_)) => {
                *preview = unavailable("Preview could not be loaded.");

                true
            }
        }
    }
}

impl Desktop {
    /// Keep the thumbnail in step with the latest local file while something shows it.
    ///
    /// Returns whether the thumbnail changed.
    pub(super) fn refresh_preview(&mut self) -> bool {
        if !self.shows_latest() {
            return false;
        }

        let latest = &mut self.state.latest;
        let before = latest.preview.picture().cloned();
        let changed = self
            .previewer
            .refresh(&latest.receipt.local_path, &mut latest.preview);

        // The last size stays while the same file is read again.
        if let Some((_, stamp)) = self.previewer.source() {
            latest.file_bytes = stamp.file_bytes;
        }

        if changed {
            self.retire(before);
            self.relieve_landing();
        }

        changed
    }

    /// Release the thumbnail while nobody can see it.
    ///
    /// The picture of what is being recorded has no file from which it could come back.
    pub(super) fn suspend_preview(&mut self) {
        self.previewer.suspend();
        self.state.latest.preview = Preview::Empty;

        if !self.state.work.is_recording() {
            self.give_up_landing();
        }
    }

    pub(super) fn preview_is_pending(&self) -> bool {
        self.shows_latest() && self.state.latest.preview.is_loading()
    }
}

fn lock(generation: &Mutex<u64>) -> MutexGuard<'_, u64> {
    generation.lock().unwrap_or_else(PoisonError::into_inner)
}

fn decode_requests(
    requests: &Receiver<PreviewRequest>,
    replies: &SyncSender<PreviewReply>,
    current_generation: &Mutex<u64>,
) {
    while let Ok(mut request) = requests.recv() {
        if let Ok(newer) = requests.try_recv() {
            request = newer;
        }

        if *lock(current_generation) != request.generation {
            continue;
        }

        let stamp = Stamp::of(&request.path);
        let preview = load_preview(&request.path).unwrap_or_else(|_| {
            unavailable("Preview could not be loaded. Try opening the local file.")
        });

        let current = lock(current_generation);

        // There is one request per generation, and a new generation empties the channel.
        // The slot is therefore free, and waiting for it would block the interface.
        if *current == request.generation
            && let Err(TrySendError::Disconnected(_)) = replies.try_send(PreviewReply {
                request,
                preview,
                stamp,
            })
        {
            return;
        }
    }
}

fn load_preview(path: &Path) -> Result<Preview> {
    Ok(match picture_file::load(path, BOUNDS)? {
        Contents::TooLarge {
            file_bytes,
            natural,
        } => unavailable(&too_large(file_bytes, natural)),
        Contents::Other { file_bytes } => unsupported(file_bytes),
        Contents::Picture(picture) => Preview::Ready(picture),
    })
}

fn too_large(bytes: u64, natural: Option<(u32, u32)>) -> String {
    let bytes = format_size(bytes);
    let size = natural.map_or_else(
        || bytes.clone(),
        |(width, height)| format!("{}, {bytes}", words::pixels(width, height)),
    );

    format!("Too large for a preview: {size}. Open the file to see it.")
}

fn unsupported(bytes: u64) -> Preview {
    Preview::Unsupported(format!(
        "{}. Open the file to view its contents.",
        format_size(bytes)
    ))
}

fn unavailable(message: &str) -> Preview {
    Preview::Unavailable(message.to_owned())
}

#[cfg(test)]
mod tests;
