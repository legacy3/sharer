//! Short messages about things that happened where the user is not looking.
//!
//! The Capture page tells everything about captures itself.
//! A pressed button answers in place.
//! Messages are for the rest: a job that finished behind another page, and failed actions.
//!
//! Who decides what:
//!
//! - The controller decides that there is something to say, by telling a status or a notice.
//!   Their serial numbers tell a new message from the last one with the same words.
//! - [`sync`] decides if and where it is told. The main window calls it after every change.
//!   A page that shows the same thing itself gets no message, and a message is told once.
//! - [`Layer`] draws what floats over a page. It lies in the main view, below menus and dialogs.
//! - The settings are full of fields that nothing may cover, so nothing floats there.
//!   They [`observe`] what is unread, and show it in a band above their save bar.
//!   Between them and the other pages, an unread message changes its place.
//! - Whatever has a bar at the lower edge of the window decides how high messages float.
//!   It calls [`stay_above`] at every drawing. For the Capture page [`sync`] does that.
//! - Good news leaves by itself, but not while somebody points at it or has the focus on it.
//!   Escape closes the newest message when nothing else has a use for that key.
//! - A screen reader hears all of this from [`super::voice`], wherever it is shown.
//! - When the setup covers a page, [`make_room`] takes the answers to that page away.
//!   News about a capture stay, because the setup cannot tell them.

mod layer;
#[cfg(all(test, feature = "driver"))]
mod tests;

use std::time::Duration;

use gpui_kit::{
    App, BorrowAppContext as _, Context, Entity, Global, KeyDownEvent, Pixels, SharedString,
    Subscription, Task, px,
};

use super::words;
use sharer::history::HistoryFilter;

use crate::app::{
    desktop::Desktop,
    shell,
    state::{Page, StatusKind, Tone, UiState},
    told::Told,
};

#[rustfmt::skip]
pub(super) use self::layer::Layer;

/// Good news stays for this long.
const READING: Duration = Duration::from_secs(5);

/// What was already told. It outlives the window, so reopening it repeats nothing.
#[derive(Debug, Default)]
struct Announced {
    /// Serial of the last status. The first one is always new.
    status: Option<u64>,
    /// Serial of the last notice.
    notice: u64,
    /// The last status message was about a capture. Nothing settles that, it has to be read.
    was_about_a_capture: bool,
    /// Height of whatever lies at the lower edge of the window.
    bar: Pixels,
    /// Counts what was shown, so that the newest message is known.
    count: u64,
    about_status: Slot,
    about_notice: Slot,
}

/// One of the two messages that can be on the screen at a time.
#[derive(Debug, Default)]
struct Slot {
    /// Nobody has read or closed it yet, as far as this is known.
    unread: Option<Message>,
    /// It floats over the page, and does not stand in the settings.
    is_floating: bool,
    /// Which of the messages it was that have been shown.
    number: u64,
    /// Somebody points at it or has the focus on it.
    is_held: bool,
    /// Takes away after a while what nobody has to read.
    expiry: Option<Task<()>>,
}

/// Which of the two messages is meant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Topic {
    Status,
    Notice,
}

/// What happens to one of the two messages.
#[derive(Debug, Default, Eq, PartialEq)]
enum Change {
    #[default]
    Keep,
    Remove,
    Show(Message),
}

/// What somebody should know who looks at something else.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Message {
    pub tone: Tone,
    pub headline: SharedString,
    pub detail: SharedString,
    /// The Capture page knows more about it.
    pub leads_to_capture: bool,
    /// Nothing is lost when it leaves by itself.
    is_brief: bool,
}

/// Remember nothing yet. Call it once per process.
pub(super) fn init(cx: &mut App) {
    cx.set_global(Announced::default());
}

/// Leave a bar of this height at the lower edge of the window uncovered.
pub(super) fn stay_above(bar: Pixels, cx: &mut App) {
    if cx.global::<Announced>().bar != bar {
        cx.global_mut::<Announced>().bar = bar;
    }
}

/// Tell a view with its own place for messages when there is another one.
///
/// A failed action comes before the news about a job.
pub(super) fn observe<V>(
    cx: &mut Context<V>,
    on_change: impl Fn(&mut V, Option<Message>, &mut Context<V>) + 'static,
) -> Subscription
where
    V: 'static,
{
    cx.observe_global::<Announced>(move |view, cx| on_change(view, unread(cx), cx))
}

/// What the settings have to show at the moment.
pub(super) fn unread(cx: &App) -> Option<Message> {
    let announced = cx.global::<Announced>();

    [&announced.about_notice, &announced.about_status]
        .into_iter()
        .filter(|slot| !slot.is_floating)
        .find_map(|slot| slot.unread.clone())
}

/// The reader has closed what [`unread`] returned.
pub(super) fn dismiss(cx: &mut App) {
    let announced = cx.global::<Announced>();
    let topic = if announced.about_notice.unread.is_some() {
        Topic::Notice
    } else {
        Topic::Status
    };

    close(topic, cx);
}

/// Close the newest message for whoever pressed Escape. Returns whether there was one.
pub(super) fn put_away(cx: &mut App) -> bool {
    let newest = cx.global::<Announced>().floating().pop();
    let Some((topic, ..)) = newest else {
        return false;
    };

    close(topic, cx);

    true
}

/// Escape alone, and not together with other keys.
pub(super) fn is_escape(event: &KeyDownEvent) -> bool {
    event.keystroke.key == "escape" && !event.keystroke.modifiers.modified()
}

/// Show, replace, or remove messages after the controller has changed.
pub(super) fn sync(desktop: &Entity<Desktop>, cx: &mut App) {
    // The others say themselves how high their bar is, but cannot tell when they are left.
    if shows_captures(&desktop.read(cx).state) {
        stay_above(px(0.), cx);
    }

    if cx.global::<Announced>().has_waited(&desktop.read(cx).state) {
        shell::act(cx, Desktop::dismiss_notice);
    }

    let was_told = cx.update_global(|announced: &mut Announced, cx| {
        let state = &desktop.read(cx).state;
        let floats = state.page != Page::Settings || state.wizard.visible;
        let status = announced.status_change(state);
        let notice = announced.notice_change(state, &status);
        let was_told = notice == Change::Remove && announced.about_notice.unread.is_some();

        announced.settle(Topic::Status, status, floats);
        announced.settle(Topic::Notice, notice, floats);

        was_told
    });

    // The Capture page would tell the same thing again.
    if was_told && shows_captures(&desktop.read(cx).state) {
        shell::act(cx, Desktop::dismiss_notice);
    }

    expire(cx);
}

/// Take away what was told about the page that is covered now, wherever it stands.
///
/// It would lie over the questions of the setup, and nobody comes back to it.
/// Only news about a capture stay.
pub(super) fn make_room(cx: &mut App) {
    let announced = cx.global_mut::<Announced>();

    if !announced.was_about_a_capture {
        announced.about_status = Slot::default();
    }

    if std::mem::take(&mut announced.about_notice).unread.is_some() {
        shell::act(cx, Desktop::dismiss_notice);
    }
}

/// Let good news leave by itself, unless somebody is busy with it.
fn expire(cx: &mut App) {
    for topic in [Topic::Status, Topic::Notice] {
        let slot = cx.global::<Announced>().slot(topic);
        let is_passing = slot.unread.as_ref().is_some_and(Message::is_passing);

        if !is_passing || slot.is_held || slot.expiry.is_some() {
            continue;
        }

        let expiry = cx.spawn(async move |cx| {
            cx.background_executor().timer(READING).await;
            cx.update(|cx| close(topic, cx));
        });

        cx.global_mut::<Announced>().slot_mut(topic).expiry = Some(expiry);
    }
}

/// Stop the time of a message while somebody is busy with it.
fn hold(topic: Topic, is_held: bool, cx: &mut App) {
    let slot = cx.global_mut::<Announced>().slot_mut(topic);

    slot.is_held = is_held;

    if is_held {
        slot.expiry = None;
    } else {
        expire(cx);
    }
}

/// Somebody has read the message, or its time is over.
fn close(topic: Topic, cx: &mut App) {
    let announced = cx.global_mut::<Announced>();
    let serial = announced.notice;

    *announced.slot_mut(topic) = Slot::default();

    let Topic::Notice = topic else {
        return;
    };

    // The controller can have something new to tell already.
    shell::act(cx, |desktop| {
        if desktop.state.notice.as_ref().map(Told::serial) == Some(serial) {
            desktop.dismiss_notice();
        }
    });
}

impl Message {
    /// What went wrong stays until somebody has read it. The rest leaves by itself.
    fn is_passing(&self) -> bool {
        self.is_brief || !self.tone.needs_attention()
    }
}

impl Slot {
    /// Take over a change. The number is for a message that appears now, here or there.
    fn settle(&mut self, change: Change, floats: bool, number: u64) {
        let is_new = matches!(change, Change::Show(_));

        match change {
            Change::Keep => {}
            Change::Remove => *self = Self::default(),
            Change::Show(message) => self.unread = Some(message),
        }

        let floats = floats && self.unread.is_some();

        if is_new || floats != self.is_floating {
            self.is_floating = floats;
            self.number = number;
            self.is_held = false;
            self.expiry = None;
        }
    }
}

impl Announced {
    /// What floats over the page, with its number. The newest message comes last.
    fn floating(&self) -> Vec<(Topic, u64, Message)> {
        let mut floating = [Topic::Status, Topic::Notice]
            .into_iter()
            .filter_map(|topic| {
                let slot = self.slot(topic);
                let message = slot.unread.clone().filter(|_| slot.is_floating)?;

                Some((topic, slot.number, message))
            })
            .collect::<Vec<_>>();

        floating.sort_by_key(|(_, number, _)| *number);

        floating
    }

    fn settle(&mut self, topic: Topic, change: Change, floats: bool) {
        self.count += 1;
        let number = self.count;

        self.slot_mut(topic).settle(change, floats, number);
    }

    fn slot(&self, topic: Topic) -> &Slot {
        match topic {
            Topic::Status => &self.about_status,
            Topic::Notice => &self.about_notice,
        }
    }

    fn slot_mut(&mut self, topic: Topic) -> &mut Slot {
        match topic {
            Topic::Status => &mut self.about_status,
            Topic::Notice => &mut self.about_notice,
        }
    }

    fn status_change(&mut self, state: &UiState) -> Change {
        // The row of this capture is on its way, and then nobody needs a message.
        // One that leaves again at once could not be read.
        if may_come_in_a_row(state) {
            return Change::Keep;
        }

        let is_new = self.status.replace(state.status.serial()) != Some(state.status.serial());

        // The page tells the same thing with more detail.
        if is_told_by_the_page(state) {
            return Change::Remove;
        }

        if !is_new {
            return Change::Keep;
        }

        let status = &state.status;
        // The page has the reason and the way out, so the headline is enough here.
        let detail = if has_reason_on_capture_page(state) {
            SharedString::default()
        } else {
            words::reason(&status.detail)
        };

        match status.tone {
            Tone::Neutral if self.was_about_a_capture => Change::Keep,

            // Whatever was wrong with the settings or the setup is over.
            Tone::Neutral | Tone::Working => Change::Remove,

            Tone::Success | Tone::Caution | Tone::Failure => {
                self.was_about_a_capture = is_about_a_capture(state);

                Change::Show(Message {
                    tone: status.tone,
                    headline: words::safe(&status.headline),
                    detail,
                    leads_to_capture: self.was_about_a_capture,
                    is_brief: false,
                })
            }
        }
    }

    fn notice_change(&mut self, state: &UiState, status: &Change) -> Change {
        let Some(notice) = &state.notice else {
            return Change::Remove;
        };
        let is_new = notice.serial() != self.notice;

        self.notice = notice.serial();

        // Buttons answer success themselves.
        if !notice.failed || shows_captures(state) {
            return Change::Remove;
        }

        let is_told = matches!(status, Change::Show(_)) && state.status.detail == notice.text;

        if !is_new || is_told {
            return Change::Keep;
        }

        if let Some(wait) = notice.wait {
            return Change::Show(Message {
                tone: notice.tone,
                headline: wait.reason.into(),
                detail: words::reason(wait.instead),
                leads_to_capture: false,
                is_brief: true,
            });
        }

        let (headline, detail) = words::failure(&notice.text);

        Change::Show(Message {
            tone: notice.tone,
            headline,
            detail,
            leads_to_capture: false,
            is_brief: false,
        })
    }

    /// The last notice asks to wait for something that is over.
    fn has_waited(&self, state: &UiState) -> bool {
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.serial() == self.notice && notice.is_over(&state.work))
    }
}

impl Global for Announced {}

fn shows_captures(state: &UiState) -> bool {
    state.page == Page::Capture && !state.wizard.visible
}

fn is_told_by_the_page(state: &UiState) -> bool {
    let is_refusal = state.status.kind == StatusKind::SettingsRefused;

    if state.wizard.visible {
        return is_refusal && !state.wizard.error.is_empty();
    }

    match state.page {
        Page::Capture => true,

        // Its sections say what an upload still needs, right where that is entered.
        Page::Settings => {
            state.status.kind == StatusKind::SetupRequired
                || (is_refusal && state.settings.error.is_some())
        }

        Page::History => status_is_in_a_row(state),
    }
}

/// A finished upload changes the row and the readout of its record.
fn status_is_in_a_row(state: &UiState) -> bool {
    let entry_id = state.latest.receipt.entry_id;
    let is_listed = state
        .history
        .rows
        .iter()
        .any(|row| row.token.entry_id == entry_id);

    is_good_news_about_a_capture(state)
        && is_listed
        // This filter takes the record away as soon as it has a link.
        && state.history.filter != HistoryFilter::LocalOnly
}

/// Whether nobody knows yet if the page shows what has happened.
fn may_come_in_a_row(state: &UiState) -> bool {
    state.page == Page::History
        && !state.wizard.visible
        && state.history.is_checking()
        && is_good_news_about_a_capture(state)
}

/// What went wrong is told in any case, because it can be out of sight.
fn is_good_news_about_a_capture(state: &UiState) -> bool {
    state.status.tone == Tone::Success && state.latest.outcome == *state.status
}

fn is_about_a_capture(state: &UiState) -> bool {
    !state.wizard.visible && state.latest.is_told_by(&state.status)
}

fn has_reason_on_capture_page(state: &UiState) -> bool {
    is_about_a_capture(state)
        && (state.latest.ended.is_some() || state.latest.receipt.upload_failure.is_some())
}
