//! What a screen reader says about things that change by themselves.
//!
//! The focus stays where it is when a job ends, keys are refused, or a search has its answer.
//! Whoever cannot see the page would never hear of it.
//!
//! Who decides what:
//!
//! - Every topic has one function that says what there is to tell now, in the words of the page.
//!   The pages have their own next to these words. Steps are told, and not every percent.
//! - [`has_changed`] tells the main window after every change whether there is anything to say.
//!   The window waits for a moment, because the words would be lost otherwise.
//! - [`sync`] compares the news with what was told before, and says only what is new.
//! - [`regions`] hands the words to the system. The main window has them on every page.
//!
//! While a capture hides the window, everything waits until it is back.
//! While it is closed, a slip tells the news, and only what needs attention waits.

use std::collections::VecDeque;

use gpui_kit::{
    App, BorrowAppContext as _, Entity, Global, SharedString, Styled as _,
    component::live_region::LiveRegion,
};

use super::{capture, dialogs, history, lifetime::LinkState, settings, setup, words};
use crate::{
    app::{
        capture::cancelling_detail,
        desktop::Desktop,
        result::SAVED,
        state::{Copied, Latest, StatusKind, Tone, WindowPresence, Work},
    },
    naming,
};

/// What is told without being asked for, in the order in which it is said.
const TOPICS: [fn(&Desktop) -> News; 11] = [
    refusal,
    outcome,
    progress,
    capture::spoken,
    dialogs::spoken,
    setup::spoken,
    settings::spoken_keys,
    settings::spoken_dead_shortcuts,
    settings::spoken_draft,
    settings::spoken_update,
    history::spoken,
];

/// The place of [`progress`] among the topics.
const PROGRESS: usize = 2;

/// The last ones stay, because some screen readers come back for the words.
const KEPT: usize = 2;

/// What there is to tell about one topic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum News {
    Nothing,
    /// The answer is on its way. What was told before still counts.
    Pending,
    Told(Utterance),
}

/// Who is there to hear the news.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Ear {
    Open,
    /// The window comes back by itself, and the news with it.
    Away,
    /// Somebody opens a closed window much later. A slip has told most of it.
    Elsewhere,
}

/// Words for a screen reader.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Utterance {
    /// Tells the same words from another occasion apart.
    serial: u64,
    words: SharedString,
    /// It interrupts what is being read.
    is_urgent: bool,
}

/// What was told. It outlives the window, so reopening it repeats nothing.
#[derive(Debug, Default)]
struct Voice {
    /// How it all stood when somebody looked last, told or not.
    seen: Option<(Ear, [News; TOPICS.len()])>,
    told: [Option<Utterance>; TOPICS.len()],
    said: VecDeque<Utterance>,
    /// Counts what was said. The same words are said again under another number.
    count: u64,
}

impl News {
    /// Say one part after the other. Without words there is nothing to tell.
    pub(super) fn of<'a>(tone: Tone, parts: impl IntoIterator<Item = &'a str>) -> Self {
        let words = words::sentences(parts);

        if words.is_empty() {
            return Self::Nothing;
        }

        Self::Told(Utterance {
            serial: 0,
            words,
            is_urgent: tone.needs_attention(),
        })
    }

    /// The same words are news again under another number.
    pub(super) fn numbered(mut self, number: u64) -> Self {
        if let Self::Told(utterance) = &mut self {
            utterance.serial = number;
        }

        self
    }
}

impl Voice {
    /// Compare the news with what was told. Returns whether there is something to say.
    fn hear(&mut self, news: [News; TOPICS.len()], ear: Ear) -> bool {
        let mut fresh = Vec::new();

        for (told, news) in self.told.iter_mut().zip(news) {
            let next = match news {
                News::Pending => continue,
                News::Nothing => None,
                News::Told(utterance) => Some(utterance),
            };
            let waits = match ear {
                Ear::Open => false,
                Ear::Away => true,
                Ear::Elsewhere => next.as_ref().is_some_and(|next| next.is_urgent),
            };

            if waits || *told == next {
                continue;
            }

            told.clone_from(&next);
            fresh.extend(next.filter(|_| ear == Ear::Open));
        }

        let Some(said) = together(&fresh) else {
            return false;
        };

        self.count += 1;
        self.said.truncate(KEPT - 1);
        self.said.push_front(Utterance {
            serial: self.count,
            ..said
        });

        true
    }
}

impl Global for Voice {}

/// Say nothing yet. Call it once per process.
pub(super) fn init(cx: &mut App) {
    cx.set_global(Voice::default());
}

/// Start over in a new window, which shows how everything stands.
pub(super) fn begin(desktop: &Entity<Desktop>, cx: &mut App) {
    let controller = desktop.read(cx);
    let ear = match controller.state.window {
        WindowPresence::Closed => Ear::Elsewhere,
        WindowPresence::Hidden
        | WindowPresence::Minimized
        | WindowPresence::Behind
        | WindowPresence::Shown => Ear::Away,
    };
    let news = TOPICS.map(|topic| topic(controller));

    cx.update_global(|voice: &mut Voice, _| {
        voice.said.clear();
        voice.hear(news, ear);
    });
}

/// Whether the news or whoever hears them are others than at the last call.
pub(super) fn has_changed(desktop: &Entity<Desktop>, cx: &mut App) -> bool {
    let now = Some(news(desktop.read(cx)));

    cx.update_global(|voice: &mut Voice, _| {
        let has_changed = voice.seen != now;

        voice.seen = now;
        has_changed
    })
}

/// Say what is new. Returns whether the window has to draw it.
pub(super) fn sync(desktop: &Entity<Desktop>, cx: &mut App) -> bool {
    let (ear, news) = news(desktop.read(cx));

    cx.update_global(|voice: &mut Voice, _| voice.hear(news, ear))
}

/// Tell the step of the running job, although the window cannot be seen.
///
/// Returns whether that is news.
pub(super) fn tell_step(desktop: &Entity<Desktop>, cx: &mut App) -> bool {
    let mut news = TOPICS.map(|_| News::Pending);

    news[PROGRESS] = progress(desktop.read(cx));

    cx.update_global(|voice: &mut Voice, _| voice.hear(news, Ear::Open))
}

/// What there is to tell now, and whether the window can tell it.
fn news(desktop: &Desktop) -> (Ear, [News; TOPICS.len()]) {
    let ear = match desktop.state.window {
        WindowPresence::Shown => Ear::Open,
        WindowPresence::Behind
        | WindowPresence::Hidden
        | WindowPresence::Minimized
        | WindowPresence::Closed => Ear::Away,
    };

    (ear, TOPICS.map(|topic| topic(desktop)))
}

/// The words for the system. Nobody sees them.
pub(super) fn regions(cx: &App) -> impl Iterator<Item = LiveRegion> {
    cx.global::<Voice>().said.iter().map(|said| {
        let region = LiveRegion::new(("voice", said.serial), said.words.clone());
        let region = if said.is_urgent {
            region.assertive()
        } else {
            region
        };

        region.absolute().size_0().overflow_hidden()
    })
}

/// What was said last, and whether it interrupts. For tests of the pages.
#[cfg(all(test, feature = "driver"))]
pub(super) fn last(cx: &App) -> Option<(SharedString, bool)> {
    let said = cx.global::<Voice>().said.front()?;

    Some((said.words.clone(), said.is_urgent))
}

/// What is shown of a finished capture or upload.
///
/// These are the place, the end of a link unless the place names it, the name, and the clipboard.
pub(super) fn result(latest: &Latest) -> [SharedString; 4] {
    let link = LinkState::of_receipt(&latest.receipt);
    let (place, end) = if link == LinkState::Private {
        (SAVED.into(), SharedString::default())
    } else {
        (link.headline(), link.words())
    };
    let copied = match latest.copied.as_deref() {
        // The clipboard has no place for the rest, and the file is elsewhere.
        Some(Copied::Image) if naming::is_hdr(&latest.receipt.display_name()) => {
            "Standard version copied"
        }

        Some(Copied::Image) => "Image copied",

        Some(Copied::Link) => "Link copied",

        None => "",
    };

    [
        place.clone(),
        Some(end).filter(|end| *end != place).unwrap_or_default(),
        words::safe(&latest.receipt.display_name()),
        copied.into(),
    ]
}

/// One message for everything that happened at the same time.
///
/// Two topics can be about the same event. The shorter one says nothing new then.
fn together(news: &[Utterance]) -> Option<Utterance> {
    let is_repeated = |index: usize, words: &str| {
        news.iter().enumerate().any(|(other, more)| {
            let is_longer = more.words.len() > words.len() || other < index;

            other != index && is_longer && more.words.contains(words)
        })
    };
    let said = news
        .iter()
        .enumerate()
        .filter(|(index, news)| !is_repeated(*index, &news.words))
        .map(|(_, news)| news.words.as_ref());
    let words = words::sentences(said);

    (!words.is_empty()).then(|| Utterance {
        serial: 0,
        words,
        is_urgent: news.iter().any(|news| news.is_urgent),
    })
}

/// The answer to a button or to keys that have come too early.
fn refusal(desktop: &Desktop) -> News {
    let state = &desktop.state;
    let Some(notice) = &state.notice else {
        return News::Nothing;
    };

    let news = if !notice.failed {
        News::of(notice.tone, [words::safe(&notice.text).as_ref()])
    } else if let Some(wait) = notice.wait {
        News::of(
            notice.tone,
            [wait.reason, words::reason(wait.instead).as_ref()],
        )
    } else {
        let (headline, detail) = words::failure(&notice.text);

        News::of(notice.tone, [headline.as_ref(), detail.as_ref()])
    };

    news.numbered(notice.serial())
}

/// How a job or an action has ended.
fn outcome(desktop: &Desktop) -> News {
    let state = &desktop.state;
    let status = &state.status;

    // The dialog tells more about its own failures.
    if state.encoder.is_some() {
        return News::Nothing;
    }

    // An old result stands on the page again because something has come to nothing.
    // It would sound as if it was about that, or about what a question asks for now.
    if status.is_recalled() {
        return News::Pending;
    }

    let is_result = state.latest.outcome == **status && !state.latest.receipt.is_empty();
    let parts = match status.tone {
        // The steps are told one by one, and how it ends comes afterwards.
        Tone::Working => return News::Pending,

        // The draft tells its changes itself.
        Tone::Neutral if status.kind == StatusKind::UnsavedSettings => return News::Nothing,

        Tone::Neutral | Tone::Success if is_result => {
            // Where the capture is was known before. That the upload has ended is the news.
            let canceled = (status.kind == StatusKind::UploadCancelled)
                .then_some(SharedString::new_static("Upload canceled"));

            canceled.into_iter().chain(result(&state.latest)).collect()
        }

        Tone::Neutral if matches!(status.kind, StatusKind::Ready | StatusKind::SettingsApply) => {
            vec![words::reason(&status.detail)]
        }

        Tone::Neutral | Tone::Success | Tone::Caution | Tone::Failure => {
            let headline = words::safe(&status.headline);
            // Some reasons are only the headline once more.
            let detail = Some(words::reason(&status.detail))
                .filter(|detail| detail.trim_end_matches('.') != headline.trim_end_matches('.'));

            [Some(headline), detail].into_iter().flatten().collect()
        }
    };

    News::of(status.tone, parts.iter().map(AsRef::as_ref)).numbered(status.serial())
}

/// The step of a running job, without its numbers.
fn progress(desktop: &Desktop) -> News {
    let host = words::host(desktop.config());
    let step = match desktop.state.work {
        Work::Uploading(upload) if upload.cancelling => {
            format!("Canceling upload. {}", cancelling_detail(upload))
        }

        Work::Uploading(upload) if upload.transferred.is_some() => {
            format!("Sent. Waiting for {host}.")
        }

        Work::Uploading(_) => format!("Uploading to {host}"),

        Work::Recording(_) => words::recording_runs(desktop).into(),

        Work::Encoding => "Finishing recording".to_owned(),

        _ => return News::Nothing,
    };

    News::of(Tone::Working, [step.as_ref()])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first topics have these news, and the others nothing.
    fn news<const FIRST: usize>(first: [News; FIRST]) -> [News; TOPICS.len()] {
        let mut news = std::array::from_fn(|_| News::Nothing);

        for (topic, first) in news.iter_mut().zip(first) {
            *topic = first;
        }

        news
    }

    fn told(tone: Tone, words: &str) -> News {
        News::of(tone, [words])
    }

    fn last(voice: &Voice) -> &str {
        voice.said.front().map_or("", |said| &said.words)
    }

    #[test]
    fn only_what_is_new_is_said() {
        let mut voice = Voice::default();
        let uploading = told(Tone::Working, "Uploading to Litterbox");

        assert!(!voice.hear(news([]), Ear::Open));
        assert!(voice.hear(news([uploading.clone()]), Ear::Open));
        assert_eq!(last(&voice), "Uploading to Litterbox");
        assert!(!voice.hear(news([uploading.clone()]), Ear::Open));
        assert!(!voice.hear(news([News::Pending]), Ear::Open));
        assert!(!voice.hear(news([uploading.clone()]), Ear::Open));

        // After a pause the same words are news again, in a region of their own.
        assert!(!voice.hear(news([]), Ear::Open));
        assert!(voice.hear(news([uploading.clone()]), Ear::Open));
        assert!(voice.hear(news([uploading.numbered(7)]), Ear::Open));
        assert_eq!(voice.said.len(), KEPT);
        assert_ne!(voice.said[0].serial, voice.said[1].serial);
    }

    #[test]
    fn one_event_is_told_once() {
        let mut voice = Voice::default();
        let refused = told(Tone::Failure, "The disk is gone.");
        let status = told(Tone::Failure, "Folder not opened. The disk is gone.");
        let step = told(Tone::Working, "Recording");

        assert!(voice.hear(news([refused, status.clone(), step]), Ear::Open));
        assert_eq!(
            last(&voice),
            "Folder not opened. The disk is gone. Recording"
        );
        assert!(voice.said[0].is_urgent);

        let mut voice = Voice::default();

        assert!(voice.hear(news([status.clone(), status]), Ear::Open));
        assert_eq!(last(&voice), "Folder not opened. The disk is gone.");
    }

    #[test]
    fn news_wait_for_the_window() {
        let saved = told(Tone::Success, "Saved");
        let failed = told(Tone::Failure, "Capture failed");

        for (ear, words) in [
            (Ear::Away, "Saved. Capture failed"),
            (Ear::Elsewhere, "Capture failed"),
        ] {
            let mut voice = Voice::default();

            assert!(!voice.hear(news([saved.clone(), failed.clone()]), ear));
            assert!(voice.hear(news([saved.clone(), failed.clone()]), Ear::Open));
            assert_eq!(last(&voice), words);
        }
    }
}
