//! Small pictures of history records, decoded in the background.

use std::{
    collections::BTreeMap,
    num::NonZero,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    thread,
};

use super::{
    desktop::Desktop,
    landing::Landing,
    picture_file::{self, Bounds, Contents, Picture, Stamp, Turns},
    state::{HistoryState, Page},
};

/// Large enough to be sharp beside the history on a display with twice the density.
///
/// The picture of the selected record is 244 x 152 pixels there. Only in a large window a card is higher.
const BOUNDS: Bounds = Bounds {
    width: 512,
    height: 320,
};
/// Pictures that are decoded at the same time.
///
/// Every one may need its whole budget of memory, so there are only a few.
const MOST_WORKERS: usize = 3;
/// Bound each interface turn even if several pictures are ready.
const REPLIES_PER_TURN: usize = 4;

/// A record whose picture somebody can look at.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Wanted {
    entry_id: i64,
    path: PathBuf,
    /// Another program can put another picture there.
    stamp: Option<Stamp>,
}

struct Request {
    generation: u64,
    pictures: Vec<Wanted>,
}

struct Reply {
    entry_id: i64,
    /// `None` when the file has no picture to show.
    picture: Option<Picture>,
}

/// The background worker and the records that are on screen.
pub(super) struct Thumbnailer {
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    /// Locked while the worker publishes, so that a stale picture is never left behind.
    generation: Arc<Mutex<u64>>,
    wanted: Vec<Wanted>,
}

impl Thumbnailer {
    pub(super) fn new() -> Self {
        let (requests, request_rx) = mpsc::channel();
        let (reply_tx, replies) = mpsc::channel();
        let generation = Arc::new(Mutex::new(0));
        let worker_generation = Arc::clone(&generation);
        // Without a worker the records keep the symbol of their file type.
        let _ = thread::Builder::new()
            .name("sharer-thumbnails".to_owned())
            .spawn(move || decode_requests(&request_rx, &reply_tx, &worker_generation));

        Self {
            requests,
            replies,
            generation,
            wanted: Vec::new(),
        }
    }

    /// Show exactly `wanted`. Returns the pictures that nobody looks at any more.
    ///
    /// `known` finds a picture that was already decoded for another place.
    fn follow(
        &mut self,
        wanted: Vec<Wanted>,
        history: &mut HistoryState,
        known: impl Fn(&Wanted) -> Option<Picture>,
    ) -> Vec<Picture> {
        if wanted == self.wanted {
            return Vec::new();
        }

        // Take what is already decoded before the remaining work is given up.
        self.collect(usize::MAX, history);
        let is_answered =
            |item: &Wanted| self.wanted.contains(item) && !history.awaited.contains(&item.entry_id);
        let mut ready = BTreeMap::new();
        let missing = wanted
            .iter()
            .filter(|item| !is_answered(item))
            .filter(|item| match known(item) {
                Some(picture) => ready.insert(item.entry_id, picture).is_some(),
                None => true,
            })
            .cloned()
            .collect::<Vec<_>>();
        let is_kept = |id: &i64| {
            wanted
                .iter()
                .any(|item| item.entry_id == *id && is_answered(item))
        };
        let unwanted = history
            .thumbnails
            .keys()
            .copied()
            .filter(|id| !is_kept(id))
            .collect::<Vec<_>>();

        let generation = self.next_generation();

        self.wanted = wanted;
        history.awaited = missing.iter().map(|item| item.entry_id).collect();

        if !missing.is_empty()
            && self
                .requests
                .send(Request {
                    generation,
                    pictures: missing,
                })
                .is_err()
        {
            history.awaited.clear();
        }

        let retired = unwanted
            .into_iter()
            .filter_map(|id| history.thumbnails.remove(&id))
            .collect();

        history.thumbnails.extend(ready);

        retired
    }

    /// Give up on everything requested so far, including pictures that are already waiting.
    fn next_generation(&self) -> u64 {
        let mut generation = lock(&self.generation);

        *generation = generation.wrapping_add(1);

        self.replies.try_iter().for_each(drop);

        *generation
    }

    /// Take at most `limit` replies. Returns whether there is something new to see.
    fn collect(&mut self, limit: usize, history: &mut HistoryState) -> bool {
        let mut changed = false;

        for _ in 0..limit {
            match self.replies.try_recv() {
                Ok(Reply { entry_id, picture }) => {
                    changed |= history.awaited.remove(&entry_id);

                    if let Some(picture) = picture {
                        history.thumbnails.insert(entry_id, picture);
                        changed = true;
                    } else {
                        // Its head is fine and the rest is not, so no picture will come.
                        changed |= history.heads.remove(&entry_id).is_some();
                    }
                }

                Err(TryRecvError::Empty) => break,

                Err(TryRecvError::Disconnected) => {
                    // Nobody will answer any more, and waiting would keep the timer running.
                    history.awaited.clear();

                    break;
                }
            }
        }

        changed
    }
}

impl Desktop {
    /// Keep the pictures in step with the records that can be seen.
    ///
    /// The capture page only offers the newest records.
    /// The rows of the history join them as soon as somebody looks at that page.
    pub(super) fn follow_thumbnails(&mut self) {
        let history = &mut self.state.history;
        let rows = match self.state.page {
            Page::Capture | Page::Settings => [].iter(),
            Page::History => history.rows.iter(),
        };
        let mut wanted = Vec::<Wanted>::new();

        for row in rows.chain(&history.recent) {
            let entry_id = row.token.entry_id;

            if row.has_local_file() && wanted.iter().all(|item| item.entry_id != entry_id) {
                wanted.push(Wanted {
                    entry_id,
                    path: PathBuf::from(&row.local_path),
                    stamp: history.stamps.get(&entry_id).copied(),
                });
            }
        }

        let latest = &self.state.latest;
        let landed = self
            .state
            .landing
            .as_ref()
            .filter(|landing| landing.has_arrived() && landing.is_exact())
            .and_then(Landing::picture);
        let decoded = self.previewer.source().map(|(_, stamp)| stamp);
        let heads = history.heads.clone();
        // Somebody looks at the new row at once, and its pixels are still there.
        let known = |item: &Wanted| {
            let is_latest = item.path.as_os_str() == latest.receipt.local_path.as_str();
            // Only a file with dimensions is a picture.
            let is_picture = heads.contains_key(&item.entry_id) && latest.playtime.is_none();
            // The file can have changed since the Capture page has read it.
            let is_same = decoded.is_none_or(|stamp| item.stamp == Some(stamp));

            (is_latest && is_picture && is_same)
                .then(|| latest.preview.picture().or(landed)?.copy_for(BOUNDS))
                .flatten()
        };
        let unwanted = self.thumbnailer.follow(wanted, history, known);
        let wanted = &self.thumbnailer.wanted;

        // The page measures a damaged file again, but its picture will not come.
        history.heads.retain(|id, _| {
            history.awaited.contains(id)
                || history.thumbnails.contains_key(id)
                || wanted.iter().all(|item| item.entry_id != *id)
        });
        self.retire(unwanted);
    }

    /// Release every picture while nobody can see the history.
    pub(super) fn suspend_thumbnails(&mut self) {
        let unwanted = self
            .thumbnailer
            .follow(Vec::new(), &mut self.state.history, |_| None);

        self.retire(unwanted);
    }

    /// Show the pictures that are finished. Returns whether there are new ones.
    pub(super) fn poll_thumbnails(&mut self) -> bool {
        self.thumbnailer
            .collect(REPLIES_PER_TURN, &mut self.state.history)
    }

    pub(super) fn thumbnails_are_pending(&self) -> bool {
        !self.state.history.awaited.is_empty()
    }
}

fn lock(generation: &Mutex<u64>) -> MutexGuard<'_, u64> {
    generation.lock().unwrap_or_else(PoisonError::into_inner)
}

fn decode_requests(
    requests: &Receiver<Request>,
    replies: &Sender<Reply>,
    current_generation: &Mutex<u64>,
) {
    // The interface keeps half of the machine for itself.
    let helpers = thread::available_parallelism().map_or(1, NonZero::get) / 2;

    while let Ok(Request {
        generation,
        pictures,
    }) = requests.recv()
    {
        let next = AtomicUsize::new(0);
        let turns = Turns::default();
        // The first ones on the page come first, and nobody waits for a large one before them.
        let work = || {
            while let Some(wanted) = pictures.get(next.fetch_add(1, Ordering::Relaxed)) {
                if *lock(current_generation) != generation {
                    break;
                }

                let reply = decode(wanted, &turns);
                let current = lock(current_generation);

                // Nobody waits for the replies to an older request.
                if *current != generation || replies.send(reply).is_err() {
                    break;
                }
            }
        };

        thread::scope(|scope| {
            for _ in 1..helpers.min(MOST_WORKERS).min(pictures.len()) {
                // Without a helper it only takes longer.
                let _ = thread::Builder::new()
                    .name("sharer-thumbnail".to_owned())
                    .spawn_scoped(scope, work);
            }

            work();
        });
    }
}

fn decode(Wanted { entry_id, path, .. }: &Wanted, turns: &Turns) -> Reply {
    let picture = match picture_file::load_thumbnail(path, BOUNDS, turns) {
        Ok(Contents::Picture(picture)) => Some(picture),
        Ok(Contents::Other { .. } | Contents::TooLarge { .. }) | Err(_) => None,
    };

    Reply {
        entry_id: *entry_id,
        picture,
    }
}

#[cfg(test)]
mod tests;
