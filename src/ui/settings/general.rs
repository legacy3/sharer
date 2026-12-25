//! General: shortcuts, the tray, what follows an upload, the look, and the program.

use gpui_kit::{
    AnyElement, App, Context, Div, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Pixels, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
    component::{ThemeStyled as _, button::Button, h_flex, v_flex},
    div,
    prelude::FluentBuilder as _,
    px, relative, rems,
};
use sharer::config::Appearance;

use super::{
    SettingsPage,
    form::{Form, Lock, OneOf, edit, groups, hint},
    illustration::Illustration,
    pictures::{self, TrayIcon},
    scroller::Target,
    unfold::{Steady, lasting, unfold},
};
use crate::{
    app::{
        desktop::Desktop,
        shell,
        state::{Tone, UpdateState},
    },
    ui::{
        assets::Lucide,
        changes::{self, Setting},
        motion::{self, motion_id},
        number::float,
        options::{APPEARANCES, TRAY_CLICKS},
        theme::{Palette as _, TypeRoles as _, radius},
        voice::News,
        widgets::{
            actions::{danger_plate, icon, plate, refuse},
            field::Field,
            focus::is_ringed,
            radio::{self, Choice},
            setting::{SettingRow, setting_group},
        },
        words::{self, TRAY, by_system},
    },
};

/// Linux tells no program about clicks on its icon. Every one of them opens the menu.
const HEARS_CLICKS: bool = !cfg!(target_os = "linux");

/// Why `ShareR` cannot go on without its window. Some Linux desktops are like that.
const NO_TRAY: &str = by_system(
    "This desktop has no menu bar, so closing the window quits ShareR.",
    "This desktop has no tray, so closing the window quits ShareR.",
);

/// Width of the picture of an appearance with the plate around it.
const TILE: Pixels = px(154.);

/// What opens the setup, and has to know first what becomes of the draft.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Errand {
    Restart,
    Reset,
}

impl Errand {
    /// The ids of its button, of its question, and of the three answers.
    const fn ids(self) -> [&'static str; 5] {
        match self {
            Self::Restart => [
                "restart-setup",
                "restart-question",
                "save-and-restart",
                "discard-and-restart",
                "do-not-restart",
            ],

            Self::Reset => [
                "reset-settings",
                "reset-question",
                "save-and-reset",
                "discard-and-reset",
                "do-not-reset",
            ],
        }
    }

    /// The focus of its button.
    const fn index(self) -> usize {
        match self {
            Self::Restart => 0,
            Self::Reset => 1,
        }
    }

    /// The name of its row, and what happens.
    const fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Restart => ("Setup", "Starts from your current settings."),

            Self::Reset => (
                "Reset",
                "Review the defaults before anything changes. Keys, history, and captures are \
                 kept.",
            ),
        }
    }

    fn run(self, cx: &mut App) {
        shell::act(cx, |desktop| match self {
            Self::Restart => desktop.restart_setup(),
            Self::Reset => desktop.reset_settings(),
        });
    }
}

impl SettingsPage {
    /// The button that has opened the setup, for the focus after it.
    pub(in crate::ui) fn way_back(&mut self, cx: &mut Context<Self>) -> Option<FocusHandle> {
        let errand = self.left_for.take()?;

        // The band that says how the setup ended would rise over it.
        self.unfolded(Target::Question(errand), cx);

        Some(self.errands[errand.index()].clone())
    }

    pub(super) fn general(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        groups()
            .child(self.shortcuts(form, window, cx))
            .child(tray(form, window, cx))
            .child(after_upload(form))
            .child(self.appearance(form, window, cx))
            .child(self.about(form, window, cx))
    }

    /// Take the question away. Whoever was about to answer it is back at its button.
    pub(super) fn stop_asking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(errand) = self.asks.take() else {
            return;
        };

        // The answers are still there while the area closes, and nobody can see them.
        if self.question.contains_focused(window, cx) {
            self.errands[errand.index()].focus(window, cx);
        }

        cx.notify();
    }

    /// The choice is shown on this window at once, and taken back with the draft.
    fn appearance(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let setting = Setting::Appearance;
        let current = form.draft().appearance;
        let tiles = (0..APPEARANCES.len())
            .map(|place| self.look(place, current, window, cx))
            .collect::<Vec<_>>();
        let mark = mark(current, window, cx);
        let choices = h_flex()
            .id("appearances")
            .role(Role::RadioGroup)
            .aria_label(setting.label())
            .aria_size_of_set(APPEARANCES.len())
            .relative()
            .w_full()
            .max_w(TILE * float(APPEARANCES.len()))
            // The pictures stand on the edge of the column, and the chosen plate outside of it.
            .mx(px(-8.))
            .on_key_down(cx.listener(Self::walk_appearances))
            .child(mark)
            .children(tiles);
        let field = Field::new(setting.label(), div().child(choices))
            .named_by_heading()
            .changed(form.is_changed(setting));
        // The other two do what they are called.
        let follows = current == Appearance::System;
        let words = lasting(
            "followed-look-words",
            follows.then(|| followed_look(cx)),
            window,
            cx,
        );
        let words = unfold("followed-look", follows, window, cx, |_, cx| {
            hint(words, cx).pt(px(6.))
        });

        setting_group("appearance-title", setting.label())
            .child(form.scroller.place(setting, field))
            .children(words)
    }

    /// A small window with its name. The whole tile is the option.
    fn look(
        &self,
        place: usize,
        current: Appearance,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let t = cx.tk();
        let (appearance, name) = APPEARANCES[place];
        let is_chosen = appearance == current;
        let focus = &self.looks[place];
        let picture = pictures::window_in(appearance, px(78.))
            .border_1()
            .border_color(t.hairline);
        let mark = is_chosen.then(|| icon(Lucide::Check));
        let caption = h_flex()
            .h(rems(1.25))
            .justify_between()
            .t_row()
            .child(name)
            .children(mark);
        let tile = v_flex()
            .flex_1()
            .min_w_0()
            .p(px(8.))
            .gap(px(7.))
            .items_stretch()
            .rounded(radius::CONTROL)
            .child(picture)
            .child(caption);
        let choice = Choice {
            id: motion_id("appearance", name),
            label: format!("Appearance: {name}").into(),
            is_chosen,
            place,
        };
        let tile = radio::option(tile, choice, focus, is_chosen, move |_, cx| {
            edit(cx, |draft| draft.appearance = appearance);
        });
        let tile = if is_chosen {
            tile
        } else {
            tile.text_color(t.ink_2).hover(move |tile| tile.bg(t.wash))
        };

        tile.when(is_ringed(focus, window), |tile| {
            tile.focus_ring_style(window, cx)
        })
    }

    fn walk_appearances(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = self.now.settings.draft.appearance;
        let current = APPEARANCES.iter().position(|(other, _)| *other == chosen);

        if let Some(next) = radio::step(&event.keystroke, current, APPEARANCES.len()) {
            self.looks[next].focus(window, cx);
            edit(cx, |draft| draft.appearance = APPEARANCES[next].0);
            cx.stop_propagation();
        }
    }

    fn about(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let version = concat!("ShareR ", env!("CARGO_PKG_VERSION"));
        let news = update_words(&form.now.update);
        let row = SettingRow::new(version, update_button(&form.now.update, cx))
            .help(news.clone())
            .first();

        setting_group("about-title", "About")
            .child(Steady::new("version-row", news, row))
            .child(self.errand(Errand::Restart, form, window, cx))
            .child(self.errand(Errand::Reset, form, window, cx))
            .child(quit(form, cx))
    }

    /// A button that leads into the setup, and the question that can come before it.
    fn errand(
        &self,
        errand: Errand,
        form: &Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let [id, question, ..] = errand.ids();
        let (name, consequence) = errand.words();
        let wait = form.wait("You can run setup again");
        let button = match errand {
            Errand::Restart => plate(id, "Run setup again\u{2026}", cx),
            // Red words would look as if it could be pressed.
            Errand::Reset if wait.is_some() => plate(id, "Reset settings\u{2026}", cx),
            Errand::Reset => danger_plate(id, "Reset settings\u{2026}", cx),
        };
        let button = button
            .track_focus(&self.errands[errand.index()])
            .on_click(cx.listener(move |page, _, window, cx| {
                if page.now.settings.dirty {
                    page.ask(errand, window, cx);
                } else {
                    page.leave_for(errand, cx);
                }
            }));
        let button = refuse(button, wait);
        let answers = self.answers_to(errand, form, cx);
        let is_asked = self.asks == Some(errand);
        let question = unfold(question, is_asked, window, cx, |_, _| answers);

        form.scroller
            .place(
                Target::Question(errand),
                SettingRow::new(name, button).help(consequence),
            )
            .children(question)
            .when(is_asked, |area| {
                area.on_key_down(cx.listener(|page, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        page.stop_asking(window, cx);
                        cx.stop_propagation();
                    }
                }))
            })
    }

    fn ask(&mut self, errand: Errand, window: &mut Window, cx: &mut Context<Self>) {
        self.asks = Some(errand);
        self.unfolded(Target::Question(errand), cx);
        self.first_answer.focus(window, cx);
        cx.notify();
    }

    fn answers_to(&self, errand: Errand, form: &Form, cx: &mut Context<Self>) -> AnyElement {
        let [_, _, save, discard, close] = errand.ids();
        let question = match changes::count(&form.now.settings, &form.now.saved) {
            0 | 1 => SharedString::from("Your change is not saved yet."),
            count => format!("Your {count} changes are not saved yet.").into(),
        };
        let is_asked = self.asks == Some(errand);
        let save = plate(save, "Save and continue", cx)
            .when(is_asked, |save| save.track_focus(&self.first_answer))
            .on_click(cx.listener(move |page, _, window, cx| page.go_on(errand, true, window, cx)));
        let discard = danger_plate(discard, "Discard and continue", cx).on_click(
            cx.listener(move |page, _, window, cx| page.go_on(errand, false, window, cx)),
        );
        let close = plate(close, "Cancel", cx)
            .on_click(cx.listener(|page, _, window, cx| page.stop_asking(window, cx)));
        let words = div()
            .id("unsaved-question")
            .test_support()
            .role(Role::Alert)
            .aria_label(question.clone())
            .flex_1()
            .min_w(px(170.))
            .t_body()
            .child(question);
        let buttons = h_flex()
            .flex_none()
            .gap(px(8.))
            .child(save)
            .child(discard)
            .child(close);

        h_flex()
            .when(is_asked, |area| area.track_focus(&self.question))
            .flex_wrap()
            .gap(px(8.))
            // The shadows of the buttons need some room.
            .pt(px(2.))
            .pb(px(12.))
            .child(words)
            .child(buttons)
            .into_any_element()
    }

    /// Decide about the draft, and open the setup if that has worked.
    fn go_on(&mut self, errand: Errand, saves: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_asking(window, cx);

        if saves {
            self.save(window, cx);
        } else {
            self.discard(window, cx);
        }

        // Otherwise the save bar says what is in the way.
        if !self.desktop.read(cx).state.settings.dirty {
            self.leave_for(errand, cx);
        }

        cx.notify();
    }

    fn leave_for(&mut self, errand: Errand, cx: &mut App) {
        self.left_for = Some(errand);
        errand.run(cx);
    }
}

/// What the system has now. The window shows a new choice at once.
fn followed_look(cx: &App) -> SharedString {
    const SYSTEM: &str = if cfg!(windows) {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "your desktop"
    };

    let look = if cx.tk().dark { "dark" } else { "light" };

    format!("Follows {SYSTEM}, {look} now.").into()
}

/// The plate under the chosen appearance. It glides to another one, like that of a host.
fn mark(chosen: Appearance, window: &mut Window, cx: &mut App) -> Div {
    let t = cx.tk();
    let count = float(APPEARANCES.len());
    let place = APPEARANCES
        .iter()
        .position(|(other, _)| *other == chosen)
        .unwrap_or_default();
    // A small window makes the tiles narrower, so only the share of the way counts.
    let left = motion::glide("chosen-appearance", TILE * float(place), window, cx);

    div()
        .absolute()
        .top_0()
        .left(relative(left / (TILE * count)))
        .w(relative(1. / count))
        .h_full()
        .rounded(radius::CONTROL)
        .bg(t.plate)
        .shadow(t.key_shadow())
}

fn tray(form: &Form, window: &mut Window, cx: &mut App) -> Div {
    let has_tray = form.now.has_tray;
    let behavior = &form.draft().behavior;
    let words = match (has_tray, behavior.minimize_to_tray) {
        (false, _) => NO_TRAY,

        (true, true) => "To quit ShareR, use the icon's menu.",

        (true, false) if form.now.abilities.hears_shortcuts => {
            "Shortcuts stop working when you close the window."
        }

        (true, false) => "Closing the window quits ShareR.",
    };
    let keep_running = if has_tray {
        form.switch(
            Setting::KeepRunning,
            behavior.minimize_to_tray,
            |draft, is_on| draft.behavior.minimize_to_tray = is_on,
        )
    } else {
        form.locked(Setting::KeepRunning, Lock::NotAvailable)
    };
    let notifications = form
        .switch(
            Setting::Notifications,
            behavior.show_notifications,
            |draft, is_on| draft.behavior.show_notifications = is_on,
        )
        .help("In a corner of the screen, while you work in another program.");
    let start = form
        .switch(
            Setting::StartAtLogin,
            behavior.start_at_login,
            |draft, is_on| draft.behavior.start_at_login = is_on,
        )
        .help(form.now.login.clone())
        .first();

    setting_group("tray-title", format!("In the {TRAY}"))
        .child(start)
        .child(Steady::new(
            "keep-running-row",
            words,
            keep_running.help(words),
        ))
        .child(notifications)
        .children((HEARS_CLICKS && has_tray).then(|| click_on_icon(form)))
        .child(clicks(form, window, cx))
}

fn click_on_icon(form: &Form) -> SettingRow {
    let actions = OneOf {
        options: &TRAY_CLICKS,
        read: |config| config.behavior.tray_click_action,
        write: |config, action| config.behavior.tray_click_action = action,
    };

    form.picker(Setting::TrayClick, rems(12.), actions)
        .help("Responds after a short delay, because a double-click shows ShareR.")
}

/// The icon where it lives, and what happens around it.
fn clicks(form: &Form, window: &mut Window, cx: &mut App) -> Illustration {
    let behavior = &form.draft().behavior;
    let stays = behavior.minimize_to_tray && form.now.has_tray;
    let icon = match (form.now.has_tray, stays) {
        (false, _) => TrayIcon::Missing,
        (true, true) => TrayIcon::Stays,
        (true, false) => TrayIcon::Leaves,
    };
    let strip = Illustration::new("tray-clicks", pictures::tray(icon, window, cx));
    let closing = if stays {
        "ShareR keeps running"
    } else {
        "Quits ShareR"
    };

    if !form.now.has_tray {
        return strip.fact("Closing the window", closing);
    }

    if !HEARS_CLICKS {
        return strip
            .fact("Closing the window", closing)
            .fact("Clicking the icon", "Opens its menu");
    }

    if !stays {
        return strip
            .fact("Closing the window", closing)
            .fact("Double-clicking the icon", "Shows ShareR");
    }

    let click = TRAY_CLICKS
        .iter()
        .find(|(offered, _)| *offered == behavior.tray_click_action)
        .map_or("Do nothing", |(_, words)| words);

    strip
        .fact("Click", click)
        .fact("Double-click", "Show ShareR")
        .fact("Right-click", "Menu")
}

fn after_upload(form: &Form) -> Div {
    let behavior = &form.draft().behavior;
    let copy = form
        .switch(
            Setting::CopyLink,
            behavior.copy_link_after_upload,
            |draft, is_on| draft.behavior.copy_link_after_upload = is_on,
        )
        .help("The public link is ready to paste.")
        .first();
    let sound = form
        .switch(Setting::Sound, behavior.completion_sound, |draft, is_on| {
            draft.behavior.completion_sound = is_on;
        })
        .help("A short chime when an upload finishes.");

    setting_group("after-upload-title", "After an upload")
        .child(copy)
        .child(sound)
}

/// The way out that needs neither the icon nor its menu.
fn quit(form: &Form, cx: &App) -> SettingRow {
    let shortcuts = if form.now.abilities.hears_shortcuts {
        " Shortcuts stop until you start it again."
    } else {
        ""
    };
    let keys = by_system(" \u{2318}Q does the same.", " Ctrl+Q does the same.");
    let keys = if cfg!(windows) { "" } else { keys };
    let button = plate("quit-sharer", "Quit ShareR", cx)
        .on_click(|_, _, cx| shell::act(cx, Desktop::quit_requested));

    SettingRow::new("Quit", button).help(format!("Ends ShareR completely.{shortcuts}{keys}"))
}

/// What is known about a newer version.
fn update_words(update: &UpdateState) -> SharedString {
    match update {
        UpdateState::Unknown => "ShareR has not looked for a newer version.".into(),

        UpdateState::Checking => "Checking for updates\u{2026}".into(),

        UpdateState::Current => "You have the latest version.".into(),

        UpdateState::NoProxy => {
            "Could not check for updates. A local proxy is required, and none responds.".into()
        }

        UpdateState::Failed => "Could not check for updates.".into(),

        UpdateState::Available { version, .. } => {
            format!("Version {} is available.", words::safe(version)).into()
        }
    }
}

/// The answer to somebody who has asked for the latest version.
pub(in crate::ui) fn spoken_update(desktop: &Desktop) -> News {
    match (desktop.state.update_requests, &desktop.state.update) {
        (0, _) => News::Nothing,

        (_, UpdateState::Checking) => News::Pending,

        (request, update) => {
            News::of(Tone::Neutral, [update_words(update).as_ref()]).numbered(request)
        }
    }
}

/// The way to a newer version, or to the question whether there is one.
///
/// It is one button, so that the focus stays on it while the answer comes.
fn update_button(update: &UpdateState, cx: &App) -> Button {
    if matches!(update, UpdateState::Available { .. }) {
        return plate("version-action", "View release", cx)
            .icon(icon(Lucide::ExternalLink))
            .on_click(|_, _, cx| shell::act(cx, Desktop::open_update));
    }

    plate("version-action", "Check now", cx)
        .on_click(|_, _, cx| shell::act(cx, Desktop::check_for_updates))
}
