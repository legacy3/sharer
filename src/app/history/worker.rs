//! One bounded background connection for history pages and a look at their files.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{Receiver, Sender, SyncSender, TryRecvError, TrySendError, channel, sync_channel},
    },
    thread,
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow};
use sharer::{
    history::{HistoryCounts, HistoryEntry, HistoryFilter, HistorySort},
    storage::{LocalFile, PlatformStorage, look_for_local_file},
};

use super::{
    super::picture_file::{self, Head, Stamp},
    PAGE_SIZE, RECENT_ENTRIES, page_count,
};

/// How long another program may write before the history gives up.
///
/// The interface does not wait for it, and nobody could read anything meanwhile.
const LOCK_WAIT: Duration = Duration::from_secs(2);

struct Request {
    generation: u64,
    page: usize,
    sort: HistorySort,
    query: String,
    filter: HistoryFilter,
}

pub(crate) struct Reply {
    pub generation: u64,
    pub page: Result<HistoryPage>,
}

pub(crate) struct HistoryPage {
    pub page: usize,
    pub total: u64,
    /// Matches of the search for every filter, not only the selected one.
    pub counts: HistoryCounts,
    pub entries: Vec<HistoryEntry>,
    /// The newest records of the whole archive, whatever the page shows.
    pub recent: Vec<HistoryEntry>,
    /// What was found at the paths of these records just now.
    pub files: BTreeMap<i64, LocalFile>,
    /// Size and format of the pictures among these records.
    pub heads: BTreeMap<i64, Head>,
    /// What tells these files from those that take their place later.
    pub stamps: BTreeMap<i64, Stamp>,
}

pub(crate) struct HistoryLoader {
    requests: SyncSender<Request>,
    replies: Receiver<Reply>,
    generation: Arc<AtomicU64>,
    pending: Option<Request>,
    awaiting: bool,
    disconnected: bool,
}

impl HistoryLoader {
    pub fn new(storage: &PlatformStorage) -> Result<Self> {
        let directory = storage.directory().to_path_buf();
        let generation = Arc::new(AtomicU64::new(0));
        let worker_generation = Arc::clone(&generation);
        let (request_tx, request_rx) = sync_channel(1);
        // The worker never waits for the interface.
        let (reply_tx, reply_rx) = channel();

        thread::Builder::new()
            .name("sharer-history".to_owned())
            .spawn(move || {
                run_worker(&directory, &request_rx, &reply_tx, &worker_generation);
            })
            .context("failed to start the history worker")?;

        Ok(Self {
            requests: request_tx,
            replies: reply_rx,
            generation,
            pending: None,
            awaiting: false,
            disconnected: false,
        })
    }

    /// Whether an answer is still wanted and may arrive.
    pub const fn is_active(&self) -> bool {
        self.awaiting
    }

    pub fn submit(
        &mut self,
        page: usize,
        sort: HistorySort,
        query: String,
        filter: HistoryFilter,
    ) -> Result<u64> {
        anyhow::ensure!(!self.disconnected, "the history worker has stopped");
        let generation = self.advance_generation()?;

        self.pending = Some(Request {
            generation,
            page,
            sort,
            query,
            filter,
        });
        // A worker that has stopped never answers, neither this request nor an older one.
        self.awaiting = false;
        self.flush_pending()?;
        self.awaiting = true;

        Ok(generation)
    }

    pub fn cancel(&mut self) -> Result<u64> {
        let generation = self.advance_generation()?;

        self.pending = None;
        self.awaiting = false;

        Ok(generation)
    }

    pub fn is_current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::Acquire) == generation
    }

    pub fn poll(&mut self) -> Option<Reply> {
        let send_error = self.flush_pending().err();

        match self.replies.try_recv() {
            Ok(reply) => self.accept_reply(reply),

            Err(TryRecvError::Empty) if send_error.is_none() => None,

            Err(TryRecvError::Empty | TryRecvError::Disconnected) => {
                self.disconnected = true;

                if !self.awaiting {
                    return None;
                }

                self.awaiting = false;

                Some(Reply {
                    generation: self.generation.load(Ordering::Acquire),
                    page: Err(
                        send_error.unwrap_or_else(|| anyhow!("the history worker has stopped"))
                    ),
                })
            }
        }
    }

    #[cfg(test)]
    pub(super) fn wait_for_reply(&mut self, timeout: Duration) -> Result<Reply> {
        let deadline = std::time::Instant::now() + timeout;

        loop {
            if let Some(reply) = self.poll() {
                return Ok(reply);
            }

            let remaining = deadline.saturating_duration_since(std::time::Instant::now());

            anyhow::ensure!(!remaining.is_zero(), "history worker reply timed out");

            match self
                .replies
                .recv_timeout(remaining.min(Duration::from_millis(10)))
            {
                Ok(reply) => {
                    if let Some(reply) = self.accept_reply(reply) {
                        return Ok(reply);
                    }
                }

                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}

                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(anyhow!("the history worker has stopped"));
                }
            }
        }
    }

    /// Leave out the answer to a request that was cancelled or replaced meanwhile.
    fn accept_reply(&mut self, reply: Reply) -> Option<Reply> {
        if !self.is_current(reply.generation) {
            return None;
        }

        self.awaiting = false;

        Some(reply)
    }

    fn advance_generation(&self) -> Result<u64> {
        self.generation
            .try_update(Ordering::AcqRel, Ordering::Acquire, |value| {
                value.checked_add(1)
            })
            .map(|previous| previous + 1)
            .map_err(|value| anyhow!("history request generation exhausted at {value}"))
    }

    fn flush_pending(&mut self) -> Result<()> {
        let Some(request) = self.pending.take() else {
            return Ok(());
        };

        match self.requests.try_send(request) {
            Ok(()) => Ok(()),

            Err(TrySendError::Full(request)) => {
                self.pending = Some(request);

                Ok(())
            }

            Err(TrySendError::Disconnected(_)) => {
                self.disconnected = true;

                Err(anyhow!("the history worker has stopped"))
            }
        }
    }
}

impl Drop for HistoryLoader {
    fn drop(&mut self) {
        // The worker notices it before it looks at the next file.
        self.generation.store(u64::MAX, Ordering::Release);
    }
}

fn run_worker(
    directory: &Path,
    requests: &Receiver<Request>,
    replies: &Sender<Reply>,
    generation: &AtomicU64,
) {
    let mut storage = None;

    while let Ok(request) = requests.recv() {
        if is_cancelled(&request, generation) {
            continue;
        }

        let result = worker_connection(directory, &mut storage)
            .and_then(|storage| load_page(storage, &request, generation));

        if is_cancelled(&request, generation) {
            continue;
        }

        let page = match result {
            Ok(Some(page)) => Ok(page),
            Ok(None) => continue,
            Err(error) => Err(error),
        };

        if replies
            .send(Reply {
                generation: request.generation,
                page,
            })
            .is_err()
        {
            break;
        }
    }
}

fn worker_connection<'a>(
    directory: &Path,
    storage: &'a mut Option<PlatformStorage>,
) -> Result<&'a PlatformStorage> {
    if storage.is_none() {
        let connection =
            PlatformStorage::open_in(directory).context("could not open the history database")?;

        connection.set_lock_wait_timeout(LOCK_WAIT)?;
        *storage = Some(connection);
    }

    // A failed open leaves the slot empty so a later request can recover.
    storage
        .as_ref()
        .context("history worker connection unavailable")
}

fn is_cancelled(request: &Request, generation: &AtomicU64) -> bool {
    request.generation != generation.load(Ordering::Acquire)
}

/// Read one page, and see which of its files are there.
///
/// Returns nothing for a request that nobody waits for any longer.
/// The archive is only read: a file that cannot be found may come back with its drive.
fn load_page(
    storage: &PlatformStorage,
    request: &Request,
    generation: &AtomicU64,
) -> Result<Option<HistoryPage>> {
    let counts = storage.history_counts(&request.query)?;
    let total = counts.of(request.filter);

    if is_cancelled(request, generation) {
        return Ok(None);
    }

    let page = request.page.min(page_count(total).saturating_sub(1));
    let offset = page
        .checked_mul(PAGE_SIZE)
        .context("history page offset overflowed")?;
    let entries = storage.history_page_filtered(
        offset,
        PAGE_SIZE,
        request.sort,
        &request.query,
        request.filter,
    )?;
    let recent = storage.history_page(0, RECENT_ENTRIES)?;
    let mut files = BTreeMap::new();
    let mut heads = BTreeMap::new();
    let mut stamps = BTreeMap::new();

    for entry in entries.iter().chain(&recent) {
        // The file can be on another computer, where every look takes its time.
        if is_cancelled(request, generation) {
            return Ok(None);
        }

        if entry.local_path.is_empty() || files.contains_key(&entry.id) {
            continue;
        }

        let path = Path::new(&entry.local_path);

        // It comes first, so a file that changes just now looks changed the next time.
        if let Some(stamp) = Stamp::of(path) {
            stamps.insert(entry.id, stamp);
        }

        let file = look_for_local_file(path);

        files.insert(entry.id, file);

        // The page is laid out only once, so the shape of its pictures has to be known.
        // Only the head of the file is read for it.
        if file == LocalFile::Present
            && let Ok(Some(head)) = picture_file::measure(path)
        {
            heads.insert(entry.id, head);
        }
    }

    Ok(Some(HistoryPage {
        page,
        total,
        counts,
        entries,
        recent,
        files,
        heads,
        stamps,
    }))
}

#[cfg(test)]
mod tests;
