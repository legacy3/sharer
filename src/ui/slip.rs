//! The slip in the corner of the desktop while the main window is away.
//!
//! [`crate::app::slip`] decides what it is about.
//! Here is what it looks like, and how long it stays.

use std::time::Duration;

use gpui_kit::{
    AnyElement, App, Context, Div, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, Role, SharedString, Size, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, TestSupportExt as _, Window,
    component::{
        ActiveTheme as _, Sizable,
        button::{Button, ButtonVariants as _},
        h_flex,
        live_region::LiveRegion,
        v_flex,
    },
    div, img,
    prelude::FluentBuilder as _,
    px, relative, rems, size,
};

use super::{
    assets::{Lucide, MARK},
    changes::Setting,
    lifetime::LinkState,
    motion::{self, Beat, Pulse},
    number::clock,
    places::{CHANGE_FOLDER, Remedy, cancel_button, remedy, with_comfort},
    theme::{self, Palette as _, TypeRoles as _, radius, tabular},
    voice,
    widgets::{
        actions::{icon, plate, primary, raise},
        answers::{Answers, CopyButton, CopyLook},
        note::tone_mark,
        place::{Place, glyph},
        thumbnail::Thumbnail,
        verbs::{Subject, Verb, upload_label},
    },
    window::{pointer, second_press},
    words::{self, TRAY},
};
use crate::app::{
    desktop::Desktop,
    landing::Landing,
    native::{SLIP_MARGIN, SlipFrame},
    result::saved_instead,
    shell,
    slip::Slip,
    state::{Copied, Failure, ShortcutSlot, UploadWork, Work},
    told::Told,
};

/// The card, which is the same for everything that a slip can say.
const CARD: Size<Pixels> = size(px(400.), px(134.));
const PICTURE: Size<Pixels> = size(px(96.), px(64.));
/// Long enough to look up, read three lines, and reach for a button.
const READING: Duration = Duration::from_secs(6);
/// The answer to a shortcut that came just before the result.
const NEXT_REFUSED: &str = "The next request did not start. Try again.";
/// The pointer has left it, so it has been seen.
const AFTERWARDS: Duration = Duration::from_secs(2);

/// How large the card is with the text size of the system.
pub(crate) fn card_size(cx: &App) -> Size<Pixels> {
    CARD.map(|length| cx.grown(length))
}

fn picture_size(cx: &App) -> Size<Pixels> {
    PICTURE.map(|length| cx.grown(length))
}

/// Everything inside the window of a slip.
#[derive(Debug)]
pub(crate) struct SlipView {
    desktop: Entity<Desktop>,
    answers: Entity<Answers>,
    frame: SlipFrame,
    /// The slip whose time is running, by its number.
    serial: Option<u64>,
    /// The pointer is over the card, as far as its last place tells.
    is_over: bool,
    is_touched: bool,
    term: Term,
    /// How long a recording runs that nothing else can end.
    clock: Pulse,
    phase: Phase,
    departure: Option<Task<()>>,
    _subscriptions: [Subscription; 3],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Here,
    Fading,
}

/// How long a slip stays.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Term {
    /// Somebody can read it.
    Reading,
    /// Somebody has pointed at it. An upload can fail long after it was started.
    Seen,
    /// The upload that was started from it has ended.
    Sending,
    /// The recording has ended. Nothing else can end it.
    Recording,
}

impl Term {
    fn of(desktop: &Desktop) -> Self {
        let state = &desktop.state;

        match state.slip.as_deref() {
            Some(Slip::Recording) if desktop.is_slip_needed() => Self::Recording,

            Some(Slip::Result) if state.latest.is_source && state.work.is_uploading() => {
                Self::Sending
            }

            Some(Slip::Failure) => Self::Seen,

            _ => Self::Reading,
        }
    }
}

/// What a slip says, from top to bottom, with a picture beside it.
struct Content {
    picture: AnyElement,
    mark: Option<Div>,
    headline: SharedString,
    /// It has the place of the button that closes the slip.
    time: Option<String>,
    detail: SharedString,
    more: More,
    buttons: Vec<Button>,
}

/// The last of the three lines.
enum More {
    Words(SharedString),
    /// They may need three lines, so there is none above them.
    Reason(SharedString),
    /// An upload on its way.
    Progress(f32),
}

impl SlipView {
    pub(crate) fn new(
        desktop: Entity<Desktop>,
        frame: SlipFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let answers = Answers::new(cx);
        let subscriptions = [
            cx.observe_in(&desktop, window, |view, _, window, cx| {
                view.follow(window, cx);
            }),
            cx.observe_window_appearance(window, |view, window, cx| {
                theme::begin(&view.desktop, window, cx);
            }),
            cx.observe(&answers, |_, _, cx| cx.notify()),
        ];
        let mut view = Self {
            desktop,
            answers,
            frame,
            serial: None,
            is_over: false,
            is_touched: false,
            term: Term::Reading,
            clock: Pulse::default(),
            phase: Phase::Here,
            departure: None,
            _subscriptions: subscriptions,
        };

        // Tools for accessibility list windows by their titles.
        window.set_window_title("ShareR notification");
        theme::begin(&view.desktop, window, cx);
        view.follow(window, cx);
        view
    }

    /// The controller has changed. A new slip has its whole time again.
    fn follow(&mut self, window: &Window, cx: &mut Context<Self>) {
        theme::follow(&self.desktop, window, cx);

        let desktop = self.desktop.read(cx);
        let state = &desktop.state;
        let serial = state.slip.as_ref().map(Told::serial);
        let term = Term::of(desktop);
        let beat = match &state.work {
            Work::Recording(recording) if term == Term::Recording => {
                Some(Beat::SecondsSince(recording.started))
            }

            _ => None,
        };
        let is_new = std::mem::replace(&mut self.serial, serial) != serial;
        let has_changed = std::mem::replace(&mut self.term, term) != term;

        self.clock.set(beat, cx);

        if is_new || has_changed {
            self.stay((term != Term::Seen).then_some(READING), cx);
        }

        cx.notify();
    }

    /// Leave after this time, unless somebody is reading or the slip is still needed.
    fn stay(&mut self, time: Option<Duration>, cx: &mut Context<Self>) {
        let is_held = self.is_touched || matches!(self.term, Term::Sending | Term::Recording);

        self.phase = Phase::Here;
        self.departure = time.filter(|_| !is_held).map(|time| {
            cx.spawn(async move |view, cx| {
                cx.background_executor().timer(time).await;

                let fades = view.update(cx, |view, cx| {
                    view.phase = Phase::Fading;
                    cx.notify();

                    view.frame == SlipFrame::Card && !cx.reduce_motion()
                });

                if fades.unwrap_or_default() {
                    cx.background_executor().timer(motion::REVEAL).await;
                }

                cx.update(|cx| shell::act(cx, Desktop::dismiss_slip));
            })
        });
        cx.notify();
    }

    /// Somebody who points at it is not finished with it.
    ///
    /// Windows and Wayland tell only the window that the pointer has left it.
    /// On a Mac the window would have to be the active one for that.
    fn follow_pointer(&mut self, window: &Window, cx: &mut Context<Self>) {
        let is_inside = cfg!(target_os = "macos") || window.is_window_hovered();
        let is_touched = self.is_over && is_inside;

        if std::mem::replace(&mut self.is_touched, is_touched) != is_touched {
            self.stay(Some(AFTERWARDS), cx);
        }
    }

    fn content(&self, slip: Slip, cx: &App) -> Content {
        let desktop = self.desktop.read(cx);

        match (slip, &desktop.state.work) {
            (Slip::Result | Slip::Sending, Work::Uploading(upload))
                if self.term == Term::Sending || slip == Slip::Sending =>
            {
                sending(words::uploading(*upload).into(), *upload, desktop, cx)
            }

            (Slip::Result | Slip::Sending, _) => self.result(desktop, cx),

            (Slip::Refused(reason), Work::Uploading(upload)) => {
                sending(reason.into(), *upload, desktop, cx)
            }

            (Slip::Refused(reason), work) => refused(reason, work, cx),

            (Slip::Recording, _) => recording(desktop, cx),

            (Slip::Failure, _) => self.failure(desktop, cx),

            (Slip::DeadShortcuts, _) => dead_shortcuts(desktop, cx),

            (Slip::StillRunning, _) => still_running(desktop, cx),
        }
    }

    fn result(&self, desktop: &Desktop, cx: &App) -> Content {
        let latest = &desktop.state.latest;
        let subject = Subject::latest(&desktop.state);
        let [headline, _, name, copied] = voice::result(latest);
        // The picture tells which capture it is, so the name can make room.
        let (detail, more) = if desktop.state.refused_next {
            (copied, NEXT_REFUSED.into())
        } else {
            (name, copied)
        };
        let place = match LinkState::of_receipt(&latest.receipt) {
            LinkState::Private => Place::Here,
            LinkState::Unanswered | LinkState::Ended { .. } => Place::NotPublic,
            LinkState::Open { .. } | LinkState::Soon { .. } => Place::Public,
        };

        Content {
            picture: picture(desktop, cx),
            mark: Some(glyph(place, cx)),
            headline,
            time: None,
            detail,
            more: More::Words(more),
            buttons: self.verbs(subject, desktop, cx),
        }
    }

    /// What went wrong, with the one step that helps. The window behind the slip tells all.
    fn failure(&self, desktop: &Desktop, cx: &App) -> Content {
        let state = &desktop.state;
        let latest = &state.latest;
        let receipt = &latest.receipt;
        let has_result =
            latest.ended.is_none() && !receipt.is_empty() && latest.is_told_by(&state.status);
        let (icon_of_tone, color) = tone_mark(state.status.tone, cx);
        let (headline, reason, buttons) = if !latest.is_told_by(&state.status) {
            (
                words::safe(&state.status.headline),
                words::reason(&state.status.detail),
                vec![plate("slip-show", "Show ShareR", cx).on_click(show())],
            )
        } else if let Some(failure) = &latest.ended {
            let headline = if latest.is_held {
                words::NOT_SAVED
            } else {
                failure.stage.status()
            };

            (
                headline.into(),
                words::reason(&failure.reason),
                vec![next_step(failure, desktop, cx)],
            )
        } else if let Some(failure) = &receipt.upload_failure {
            let reason = words::reason(&failure.reason);

            (
                failure.stage.status().into(),
                if receipt.local_path.is_empty() {
                    reason
                } else {
                    with_comfort(&reason)
                },
                vec![next_step(failure, desktop, cx)],
            )
        } else if let Some(refused) = &receipt.refused_folder {
            let place = saved_instead(&receipt.local_path).unwrap_or_default();
            let reason = words::reason(&refused.reason);

            (
                refused.headline().into(),
                words::sentences([reason.as_ref(), &words::reason(&place)]),
                vec![way_out(CHANGE_FOLDER, Remedy::Setting(Setting::Folder), cx)],
            )
        } else {
            self.problem(desktop, cx)
        };

        Content {
            picture: if has_result {
                picture(desktop, cx)
            } else {
                tile(icon_of_tone, color, cx)
            },
            mark: has_result.then(|| {
                div()
                    .flex_none()
                    .child(icon(icon_of_tone).size(px(14.)).text_color(color))
            }),
            headline,
            time: None,
            detail: SharedString::default(),
            more: More::Reason(reason),
            buttons,
        }
    }

    /// Something beside the file and its upload. The buttons can make up for most of it.
    fn problem(&self, desktop: &Desktop, cx: &App) -> (SharedString, SharedString, Vec<Button>) {
        let latest = &desktop.state.latest;
        let receipt = &latest.receipt;
        let subject = Subject::latest(&desktop.state);

        if !receipt.delete_url.is_empty() && !receipt.history_saved {
            let copy = CopyButton {
                label: Verb::CopyDeletionLink.label(),
                icon: Verb::CopyDeletionLink.icon(),
                look: CopyLook::Primary,
                answers: &self.answers,
            }
            .build("slip-copy", cx, move |desktop| {
                Verb::CopyDeletionLink.act(subject.target, desktop);
            });

            return (
                words::DELETION_LINK_AT_RISK.into(),
                words::DELETION_LINK_IS_NOWHERE.into(),
                vec![copy],
            );
        }

        let [place, _, _, _] = voice::result(latest);
        let (headline, reason) = match receipt.problems.first() {
            Some(problem) if problem.contains(": ") => words::failure(problem),
            Some(problem) => (words::headline(problem), place),
            None => (place, words::reason(&desktop.state.status.detail)),
        };
        let mut buttons = self.verbs(subject, desktop, cx);

        if buttons.is_empty() {
            buttons.push(plate("slip-show", "Show ShareR", cx).on_click(show()));
        }

        (headline, reason, buttons)
    }

    /// Copy, open, and upload, as far as the result offers them.
    fn verbs(&self, subject: Subject, desktop: &Desktop, cx: &App) -> Vec<Button> {
        let copied = desktop.state.latest.copied.as_deref();
        let copy = subject.primary_copy().map(|verb| {
            let is_copied = match verb {
                Verb::CopyLink => copied == Some(&Copied::Link),
                _ => copied == Some(&Copied::Image),
            };

            CopyButton {
                label: verb.label(),
                icon: verb.icon(),
                look: if is_copied {
                    CopyLook::Plate
                } else {
                    CopyLook::Primary
                },
                answers: &self.answers,
            }
            .build("slip-copy", cx, move |desktop| {
                verb.act(subject.target, desktop);
            })
        });
        let open = [Verb::OpenLink, Verb::Open]
            .into_iter()
            .find(|verb| subject.offers(*verb))
            .map(|verb| {
                plate("slip-open", verb.label(), cx)
                    .on_click(move |_, _, cx| run(verb, subject, cx))
            });
        // Without a host the button would only lead to the settings.
        let can_upload = subject.offers(Verb::Upload) && desktop.state.settings.uploader_ready;
        let upload = can_upload.then(|| {
            let label = upload_label(subject, &words::host(desktop.config()));
            let words = div().truncate().child(label.clone());

            raise(Button::new("slip-upload").secondary(), cx)
                .accessibility_label(label)
                .min_w_0()
                .child(words)
                .on_click(move |event, _, cx| {
                    if !second_press::is_repeated(event, cx) {
                        run(Verb::Upload, subject, cx);
                    }
                })
        });

        copy.into_iter().chain(open).chain(upload).collect()
    }

    fn card(content: Content, cx: &Context<Self>) -> Div {
        let t = cx.tk();
        let spoken = content.spoken();
        let Content {
            picture,
            mark,
            headline,
            time,
            detail,
            more,
            buttons,
        } = content;
        let more = match more {
            More::Words(words) => div()
                .id("slip-more")
                .test_support()
                .t_small()
                .text_color(t.ink_2)
                .child(words)
                .into_any_element(),

            More::Reason(words) => div()
                .t_small()
                .text_color(t.ink_2)
                .line_clamp(3)
                .text_ellipsis()
                .child(words)
                .into_any_element(),

            More::Progress(share) => h_flex()
                .h(rems(1.125))
                .child(bar(share, cx))
                .into_any_element(),
        };
        let is_timed = time.is_some();
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .items_stretch()
            .child(first_line(mark, headline, time))
            .children((!detail.is_empty()).then(|| {
                div()
                    .t_small()
                    .text_color(t.ink_2)
                    .text_ellipsis_middle()
                    .child(detail)
            }))
            .child(more);
        let body = h_flex()
            .id("slip-body")
            .test_support()
            .role(Role::Button)
            .aria_label(spoken.clone())
            .gap(px(12.))
            .cursor_pointer()
            .on_click(|_, _, cx| shell::act(cx, Desktop::open_from_slip))
            .child(picture)
            .child(text);
        // Whoever closes the only way to end a recording could never end it.
        let close = (!is_timed).then(|| {
            // A tooltip would not fit into this small window.
            let button = Button::new("slip-close")
                .ghost()
                .xsmall()
                .icon(icon(Lucide::X))
                .accessibility_label("Dismiss")
                .on_click(|_, _, cx| shell::act(cx, Desktop::dismiss_slip));

            div()
                .absolute()
                .top(px(8.))
                .right(px(8.))
                // It lies on the card, which opens ShareR.
                .occlude()
                .child(button)
        });
        let buttons = buttons.into_iter().map(Sizable::small);

        v_flex()
            .relative()
            .size_full()
            .items_stretch()
            .justify_between()
            .p(px(12.))
            .child(body)
            .child(h_flex().gap(px(8.)).children(buttons))
            .children(close)
            .child(
                LiveRegion::new("slip-spoken", spoken)
                    .absolute()
                    .size_0()
                    .overflow_hidden(),
            )
    }
}

impl Content {
    fn spoken(&self) -> SharedString {
        let more = match &self.more {
            More::Words(words) | More::Reason(words) => words.as_ref(),
            More::Progress(_) => "",
        };

        words::sentences([&*self.headline, &*self.detail, more])
    }
}

/// Do it. A failure opens the main window, which explains it.
fn run(verb: Verb, subject: Subject, cx: &mut App) {
    shell::act(cx, |desktop| verb.act(subject.target, desktop));
}

/// The button that leads out of a failure.
fn next_step(failure: &Failure, desktop: &Desktop, cx: &App) -> Button {
    if desktop.state.latest.unfinished().is_some() {
        return primary("slip-retry", "Try again", cx)
            .on_click(|_, _, cx| shell::act(cx, Desktop::retry_from_slip));
    }

    match remedy(failure.stage, desktop.config()) {
        Some((label, way)) => way_out(label, way, cx),
        None => plate("slip-show", "Show ShareR", cx).on_click(show()),
    }
}

fn way_out(label: &'static str, way: Remedy, cx: &App) -> Button {
    primary("slip-remedy", label, cx).on_click(move |_, _, cx| way.go_there(cx))
}

fn show() -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static {
    |_, _, cx| shell::act(cx, Desktop::open_from_slip)
}

fn picture(desktop: &Desktop, cx: &App) -> AnyElement {
    let latest = &desktop.state.latest;

    Thumbnail::new(
        "slip-picture",
        latest.receipt.display_name(),
        latest.preview.picture(),
    )
    .awaited(latest.preview.is_loading())
    .size(picture_size(cx))
    .into_any_element()
}

/// A place without a picture, with an icon for what the slip is about.
fn tile(name: Lucide, color: Hsla, cx: &App) -> AnyElement {
    let Size { width, height } = picture_size(cx);

    h_flex()
        .flex_none()
        .w(width)
        .h(height)
        .justify_center()
        .bg(cx.tk().wash)
        .child(icon(name).size(px(22.)).text_color(color))
        .into_any_element()
}

/// The headline between its mark and the time of a recording.
fn first_line(mark: Option<Div>, headline: SharedString, time: Option<String>) -> Div {
    h_flex()
        .gap(px(8.))
        // The button that closes the slip stands beside it.
        .when(time.is_none(), |row| row.pr(px(24.)))
        .children(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .t_row()
                // The end of a path or a name says more than its middle.
                .text_ellipsis_middle()
                .child(headline),
        )
        .children(time.map(|time| {
            div()
                .id("slip-time")
                .test_support()
                .role(Role::Timer)
                .aria_label(time.clone())
                .flex_none()
                .t_row()
                .font_features(tabular())
                .child(time)
        }))
}

fn sending(headline: SharedString, upload: UploadWork, desktop: &Desktop, cx: &App) -> Content {
    let state = &desktop.state;
    let picture = if state.latest.is_source {
        picture(desktop, cx)
    } else {
        tile(Lucide::Upload, cx.tk().ink_2, cx)
    };
    let name = state
        .job_file
        .as_ref()
        .map_or_else(SharedString::default, |file| words::safe(&file.name));

    Content {
        picture,
        mark: None,
        headline,
        time: None,
        detail: name,
        more: More::Progress(upload.progress),
        buttons: vec![
            cancel_button(upload, cx),
            plate("slip-show", "Show ShareR", cx).on_click(show()),
        ],
    }
}

/// The first moments of a recording, with a picture of what it films.
fn recording(desktop: &Desktop, cx: &App) -> Content {
    let t = cx.tk();
    let landing = desktop.state.landing.as_ref();
    let still = Thumbnail::new(
        "slip-picture",
        "recording",
        landing.and_then(Landing::picture),
    )
    .size(picture_size(cx));
    let is_needed = desktop.is_slip_needed();
    let (limit, time) = match &desktop.state.work {
        Work::Recording(work) => (
            words::recording_limit(*work),
            is_needed.then(|| clock(work.started.elapsed().as_secs())),
        ),

        _ => (SharedString::default(), None),
    };

    Content {
        picture: still.into_any_element(),
        mark: Some(
            div()
                .flex_none()
                .size(px(10.))
                .rounded_full()
                .bg(t.local_fill),
        ),
        headline: "Recording".into(),
        time,
        detail: if is_needed {
            "Stop it here or in ShareR.".into()
        } else {
            words::recording_ends(desktop)
        },
        more: More::Words(limit),
        buttons: vec![
            stop_recording(cx),
            plate("slip-show", "Show ShareR", cx).on_click(show()),
        ],
    }
}

fn stop_recording(cx: &App) -> Button {
    primary("slip-stop", "Stop recording", cx).on_click(|_, _, cx| {
        shell::act(cx, |desktop| {
            desktop.close_slip();
            desktop.toggle_recording();
        });
    })
}

fn refused(reason: &'static str, work: &Work, cx: &App) -> Content {
    let show = plate("slip-show", "Show ShareR", cx).on_click(show());
    let t = cx.tk();
    let (name, color, detail, stop) = if work.is_recording() {
        (
            Lucide::Video,
            t.local,
            "A recording is running.",
            Some(stop_recording(cx)),
        )
    } else {
        (Lucide::Info, t.ink_2, "", None)
    };

    Content {
        picture: tile(name, color, cx),
        mark: None,
        headline: reason.into(),
        time: None,
        detail: detail.into(),
        more: More::Words(SharedString::default()),
        buttons: stop.into_iter().chain([show]).collect(),
    }
}

/// What nobody would see until the main window opens: the keys do nothing.
fn dead_shortcuts(desktop: &Desktop, cx: &App) -> Content {
    let settings = &desktop.state.settings;
    let dead = ShortcutSlot::ALL
        .into_iter()
        .filter_map(|slot| {
            words::dead_shortcut(settings, desktop.config(), slot).map(|reason| (slot, reason))
        })
        .collect::<Vec<_>>();
    let (headline, reason) = match dead.as_slice() {
        [(slot, reason)] => (
            "A shortcut does not work".into(),
            words::sentences([
                &**reason,
                &*words::way_to_keys(settings, *slot, Setting::Shortcut(*slot).label()),
            ]),
        ),

        several => {
            let keys = several
                .iter()
                .filter_map(|(slot, _)| words::saved_shortcut(desktop.config(), *slot))
                .collect::<Vec<_>>();

            (
                format!("{} shortcuts do not work", several.len()).into(),
                keys.join(", ").into(),
            )
        }
    };

    Content {
        picture: tile(Lucide::Keyboard, cx.tk().danger, cx),
        mark: None,
        headline,
        time: None,
        detail: SharedString::default(),
        more: More::Reason(reason),
        buttons: vec![primary("slip-keys", "Change keys", cx).on_click(show())],
    }
}

/// The answer to a window that went away without ending the program.
///
/// While the setup is open no shortcut and no menu captures anything, so it says that instead.
fn still_running(desktop: &Desktop, cx: &App) -> Content {
    let is_set_up = desktop.config().behavior.onboarding_complete;
    let is_in_setup = desktop.state.wizard.visible || !is_set_up;
    // The keys have a line of their own, which breaks instead of losing some of them.
    let (detail, keys) = if !is_in_setup {
        let keys = words::shortcut(desktop, ShortcutSlot::Region)
            .map(|keys| format!("{keys} still captures."));

        (format!("Its icon is in the {TRAY}."), keys)
    } else if is_set_up {
        ("Finish or cancel the setup to capture.".to_owned(), None)
    } else {
        ("Finish the setup to capture.".to_owned(), None)
    };
    let go_on = is_in_setup.then(|| primary("slip-setup", "Continue setup", cx).on_click(show()));
    let quit = plate("slip-quit", "Quit instead", cx)
        .on_click(|_, _, cx| shell::act(cx, Desktop::quit_from_slip));
    let Size { width, height } = picture_size(cx);
    let logo = h_flex()
        .flex_none()
        .w(width)
        .h(height)
        .justify_center()
        .bg(cx.tk().wash)
        .child(img(MARK).size(px(30.)));

    Content {
        picture: logo.into_any_element(),
        mark: None,
        headline: "ShareR keeps running".into(),
        time: None,
        detail: detail.into(),
        more: More::Words(keys.unwrap_or_default().into()),
        buttons: go_on.into_iter().chain([quit]).collect(),
    }
}

/// How far the upload has come.
fn bar(share: f32, cx: &App) -> Div {
    let t = cx.tk();

    div()
        .w_full()
        .h(px(4.))
        .rounded(px(2.))
        .bg(t.wash_strong)
        .child(
            div()
                .h_full()
                .rounded(px(2.))
                .w(relative(share.clamp(0., 1.)))
                .bg(t.public_fill),
        )
}

impl Render for SlipView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_pointer(window, cx);
        // On Linux this window has no root of the kit that would set the type for it.
        window.set_rem_size(cx.theme().font_size);
        let t = cx.tk();
        let slip = self.desktop.read(cx).state.slip.as_deref().copied();
        let shown = motion::presence(
            "slip",
            self.phase == Phase::Here,
            motion::REVEAL,
            window,
            cx,
        )
        .progress;
        let mut content = slip.map(|slip| self.content(slip, cx));

        if let Some(Content {
            more: More::Progress(share),
            ..
        }) = &mut content
        {
            *share = motion::follow("slip-progress", *share, window, cx);
        }

        let card = content.map(|content| Self::card(content, cx));
        let frame = div()
            .id("slip")
            .test_support()
            .size_full()
            .font_family(theme::SANS)
            .t_body()
            .text_color(t.ink)
            .on_hover(cx.listener(|view, is_over, _, cx| {
                view.is_over = *is_over;
                cx.notify();
            }))
            // On a Mac a card that somebody has pointed at would stay forever without this.
            .child(pointer::follow_exit(&self.desktop));
        let surface = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(t.popover)
            .when(self.frame != SlipFrame::Native, |surface| {
                surface.border_1().border_color(t.hairline)
            });

        if self.frame == SlipFrame::Card {
            let surface = surface
                .left(px(14.) * (1. - shown))
                .rounded(radius::PLATE)
                .shadow(t.lift_shadow())
                .opacity(shown);

            return frame.p(SLIP_MARGIN).child(surface.children(card));
        }

        // Such a window is there at once, and only what it says comes in.
        let card = card.map(|card| card.left(px(10.) * (1. - shown)).opacity(shown));

        frame.child(surface.children(card))
    }
}
