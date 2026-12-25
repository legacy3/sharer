//! The Settings page: a draft of the configuration beside the list of its sections.
//!
//! The controller owns the draft, so it survives a closed window.
//! This page owns what only matters while it is looked at.
//! That is the scroll position of every section, what is being typed, and what was unfolded.
//!
//! Each section is a file of its own in `src/ui/settings/`.

mod bands;
mod capture;
mod checks;
mod form;
mod general;
mod host_details;
mod host_table;
mod illustration;
mod inputs;
mod pictures;
mod presets;
mod privacy;
mod quantity;
mod save_bar;
mod scroller;
mod sections;
mod shortcuts;
mod unfold;
mod upload;

use std::rc::Rc;

use global_hotkey::hotkey::Modifiers;
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, Role, ScrollHandle,
    StatefulInteractiveElement as _, Styled, Subscription, Task, Window, canvas,
    component::{h_flex, input::InputState, v_flex},
    div, fill, px,
};

use self::{
    bands::News,
    form::{Form, Snapshot},
    general::Errand,
    host_table::HOSTS,
    inputs::Inputs,
    save_bar::Answer,
    scroller::{Scroller, Target},
    sections::SECTIONS,
    unfold::Opening,
};
use super::{
    changes::{self, Setting},
    hosts::{HostDraft, HostField, HostFields, WITH_CONNECTION},
    messages,
    motion::{self, Beat, Pulse},
    options::APPEARANCES,
    theme::{Palette as _, layout},
    widgets::{
        answers::Answers, commands::are_arrows_taken, heading::page_heading, paint::rect, reach,
        scroll::scrolling_column,
    },
};
use crate::app::{
    desktop::Desktop,
    shell,
    shortcut_recorder::{RecordedKey, ShortcutRecorder},
    state::{SettingsSection, ShortcutSlot},
};

#[rustfmt::skip]
pub(super) use save_bar::spoken as spoken_draft;
#[rustfmt::skip]
pub(super) use general::spoken_update;
pub(super) use shortcuts::{spoken_dead_shortcuts, spoken_keys};

/// The parts of the hosts that somebody has opened.
#[derive(Clone, Copy, Debug, Default)]
struct ShownHosts {
    /// Hosts that need an account are there, also while none of them is chosen.
    all: bool,
    /// The example for an own server.
    example: bool,
    /// The header of the own server. It is there without all options, too.
    header: bool,
}

/// Edits the draft in `state.settings`. Nothing is used before it is saved.
pub(super) struct SettingsPage {
    desktop: Entity<Desktop>,
    /// What the controller said when something that is shown here changed last.
    now: Rc<Snapshot>,
    focus: FocusHandle,
    /// One for each entry of the list. Only the current one is reached with Tab.
    entries: [FocusHandle; SECTIONS.len()],
    scrolls: [ScrollHandle; SECTIONS.len()],
    inputs: Inputs,
    /// One for each field of a shortcut, in the order of [`ShortcutSlot::ALL`].
    shortcuts: [FocusHandle; ShortcutSlot::ALL.len()],
    /// One for each appearance and for each host. Only the chosen one is reached with Tab.
    looks: [FocusHandle; APPEARANCES.len()],
    host_rows: [FocusHandle; HOSTS.len()],
    hosts: Entity<HostFields>,
    shown: ShownHosts,
    recorder: Option<ShortcutRecorder>,
    /// The modifiers that are held while a shortcut is recorded.
    held: Modifiers,
    scroller: Scroller,
    was_dirty: bool,
    answer: Option<Answer>,
    /// Takes the answer away after a while.
    settling: Option<Task<()>>,
    /// Ends the scrolling towards a setting.
    arrival: Option<Task<()>>,
    /// Waits for a decision about the draft.
    asks: Option<Errand>,
    /// Around that question, on its first answer, and on the buttons that lead to it.
    question: FocusHandle,
    first_answer: FocusHandle,
    errands: [FocusHandle; 2],
    /// The control that has changed the draft last.
    edited: Option<FocusHandle>,
    /// Around the buttons that decide about the draft.
    decision: FocusHandle,
    /// What the setup was opened for, which covers this page now.
    left_for: Option<Errand>,
    /// What the other pages have to tell, in a band above the save bar.
    news: Option<News>,
    /// Which button has just copied something.
    answers: Entity<Answers>,
    /// Keeps the end of a link right that would be made now.
    clock: Pulse,
    _subscriptions: [Subscription; 5],
}

impl SettingsPage {
    /// Created when the page is shown for the first time in a window.
    pub(super) fn new(
        desktop: Entity<Desktop>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hosts = cx.new(|cx| HostFields::new(desktop.clone(), HostDraft::Settings, window, cx));
        let answers = Answers::new(cx);
        let now = Rc::new(Snapshot::new(desktop.read(cx)));

        Self {
            focus: cx.focus_handle(),
            entries: SECTIONS.map(|_| cx.focus_handle()),
            scrolls: SECTIONS.map(|_| ScrollHandle::new()),
            inputs: Inputs::new(&now, window, cx),
            shortcuts: ShortcutSlot::ALL.map(|_| cx.focus_handle()),
            looks: APPEARANCES.map(|_| cx.focus_handle()),
            host_rows: HOSTS.map(|_| cx.focus_handle()),
            shown: ShownHosts {
                all: WITH_CONNECTION.contains(&now.settings.draft.uploader_kind),
                ..Default::default()
            },
            recorder: None,
            held: Modifiers::empty(),
            scroller: Scroller::new(cx.focus_handle()),
            was_dirty: now.settings.dirty,
            answer: None,
            settling: None,
            arrival: None,
            asks: None,
            question: cx.focus_handle(),
            first_answer: cx.focus_handle(),
            errands: [cx.focus_handle(), cx.focus_handle()],
            edited: None,
            decision: cx.focus_handle(),
            left_for: None,
            news: News::follow(None, messages::unread(cx)),
            _subscriptions: [
                cx.observe_in(&desktop, window, |page, _, window, cx| {
                    page.follow(window, cx);
                }),
                cx.observe(&hosts, |_, _, cx| cx.notify()),
                cx.observe(&answers, |_, _, cx| cx.notify()),
                messages::observe(cx, Self::hear_news),
                // From here on the page shows what has the focus.
                cx.observe_keystrokes(|page, event, _, _| {
                    if event.keystroke.key == "tab" {
                        page.scroller.arrive();
                    }
                }),
            ],
            answers,
            clock: Pulse::default(),
            hosts,
            now,
            desktop,
        }
    }

    /// Scroll with a key that nothing with the focus has used.
    pub(super) fn scroll_with(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_taken = are_arrows_taken(window) || self.recorder.is_some();

        if is_taken || event.keystroke.modifiers.modified() {
            return;
        }

        let scroll = self.scroll(self.now.settings.section).clone();

        if self.scroller.follow_key(&event.keystroke.key, &scroll) {
            // Nobody waits for the last target any more.
            self.arrival = None;
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Go to a setting, wherever it is, and put the focus on it.
    pub(super) fn lead_to(
        &mut self,
        setting: Setting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_elsewhere = setting.section() != self.now.settings.section;

        self.shown.header |= matches!(
            setting,
            Setting::Connection(HostField::HeaderName | HostField::HeaderValue)
        );

        shell::act(cx, |desktop| {
            desktop.show_settings(setting.section());

            if setting.is_advanced() {
                desktop.set_settings_mode(sharer::config::SettingsMode::Advanced);
            }
        });
        // A page that was only made for this may not hear of it any more.
        self.follow(window, cx);
        self.scroller.lead_to(setting, is_elsewhere);
        self.settle_scroller(cx);

        // The controls hear about the new section first, and forget where they were.
        cx.defer_in(window, move |page, window, cx| {
            page.focus_on(setting, window, cx);
        });
    }

    /// The controller has changed, perhaps because of something that was done here.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let desktop = self.desktop.read(cx);

        if self.now.is_of(desktop) {
            return;
        }

        let before = std::mem::replace(&mut self.now, Rc::new(Snapshot::new(desktop)));

        self.fill_numbers(window, cx);
        self.follow_recording(window, cx);
        self.keep_change_visible(cx);
        self.keep_answer_visible(&before, cx);
        self.follow_draft();

        if self.now.settings.dirty && self.now.settings.draft != before.settings.draft {
            // A menu that has changed something gives the focus back to its field first.
            cx.defer_in(window, |page, window, cx| page.edited = window.focused(cx));
        }

        // The rows stay when a host without an account is chosen again.
        self.shown.all |= WITH_CONNECTION.contains(&self.now.settings.draft.uploader_kind);

        // The question about the draft has answered itself.
        if !self.now.settings.dirty {
            self.stop_asking(window, cx);
        }

        cx.notify();
    }

    fn hear_news(&mut self, message: Option<messages::Message>, cx: &mut Context<Self>) {
        self.news = News::follow(self.news.take(), message);
        cx.notify();
    }

    /// The save bar rises over the lowest rows.
    fn keep_change_visible(&mut self, cx: &mut Context<Self>) {
        let settings = &self.now.settings;

        if !settings.dirty || self.was_dirty {
            return;
        }

        if let Some(setting) = changes::first(&settings.draft, &self.now.saved) {
            self.unfolded(setting, cx);
        }
    }

    /// Keys that cannot be used are answered below their field, perhaps below the lower edge.
    fn keep_answer_visible(&mut self, before: &Snapshot, cx: &mut Context<Self>) {
        let answer = |now: &Snapshot| {
            let settings = &now.settings;
            let has_answer = settings.conflict.is_some() || !settings.recording_hint.is_empty();

            settings.recorded.filter(|_| has_answer)
        };

        if let Some(slot) = answer(&self.now).filter(|slot| answer(before) != Some(*slot)) {
            self.unfolded(Setting::Shortcut(slot), cx);
        }
    }

    /// Something opens below a setting, and has to be seen.
    fn unfolded(&mut self, place: impl Into<Target>, cx: &mut Context<Self>) {
        self.scroller.keep(place);
        self.settle_scroller(cx);
    }

    /// Show the values of the draft again, for example after a number was left empty.
    fn fill_numbers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Rc::clone(&self.now);

        self.inputs.follow(&now, window, cx);
    }

    /// Take the keyboard exactly as long as the controller listens for a shortcut.
    fn follow_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slot) = self.now.settings.recording else {
            self.recorder = None;
            self.held = Modifiers::empty();

            return;
        };

        if self.recorder.is_none() {
            // A click alone leaves the focus wherever it was, for example in a text field.
            self.keys_of(slot).focus(window, cx);

            let page = cx.weak_entity();
            let recorder = ShortcutRecorder::start(window, cx, move |key, _, cx| {
                // A page that is gone does not listen any more.
                let _ = page.update(cx, |page, cx| page.hear(key, cx));
            });

            self.recorder = Some(recorder);
        }
    }

    fn hear(&mut self, key: RecordedKey, cx: &mut Context<Self>) {
        match key {
            RecordedKey::Held(modifiers) => {
                self.held = modifiers;
                cx.notify();
            }

            RecordedKey::Pressed { modifiers, code } => {
                self.held = Modifiers::empty();
                shell::act(cx, |desktop| desktop.record_shortcut_key(modifiers, code));
            }

            RecordedKey::FocusLost => shell::act(cx, Desktop::finish_shortcut_recording),
        }
    }

    fn settle_scroller(&mut self, cx: &mut Context<Self>) {
        self.arrival = Some(cx.spawn(async move |page, cx| {
            // Rows above the setting may still be opening or closing.
            cx.background_executor().timer(motion::REVEAL * 2).await;

            let _ = page.update(cx, |page, _| page.scroller.arrive());
        }));
    }

    fn focus_on(&mut self, setting: Setting, window: &mut Window, cx: &mut Context<Self>) {
        let input = match setting {
            Setting::Connection(field) => {
                self.hosts
                    .update(cx, |hosts, cx| hosts.show(field, window, cx));

                return;
            }

            Setting::Folder => self.inputs.folder.state.clone(),

            Setting::CustomName => self.inputs.custom_name.state.clone(),

            Setting::LongestRecording => self.inputs.longest_recording.number.clone(),

            _ => {
                self.scroller.focus.focus(window, cx);

                return;
            }
        };

        self.inputs.check(&input);
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// The focus of the field that records a shortcut.
    fn keys_of(&self, slot: ShortcutSlot) -> &FocusHandle {
        let index = ShortcutSlot::ALL.iter().position(|other| *other == slot);

        &self.shortcuts[index.unwrap_or_default()]
    }

    /// The scroll position of a section.
    fn scroll(&self, section: SettingsSection) -> &ScrollHandle {
        &self.scrolls[sections::index(section)]
    }

    fn section(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        match form.now.settings.section {
            SettingsSection::General => self.general(form, window, cx),
            SettingsSection::Capture => self.capture(form, window, cx),
            SettingsSection::Upload => self.upload(form, window, cx),
            SettingsSection::Privacy => self.privacy(form, window, cx),
        }
    }

    /// Title, section, and the decision about the draft, all on the same edges.
    fn column(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let margin = Margin::of(window);
        let bar = if layout::is_compact(window) {
            layout::grown(px(47.), window)
        } else {
            layout::grown(px(59.), window)
        };
        let section = form.now.settings.section;
        let title = margin
            .beside(h_flex().flex_none().h(bar))
            .child(reach::bar())
            .child(
                page_heading("settings-title", sections::name(section))
                    .w_full()
                    .max_w(layout::FORM)
                    .mx_auto(),
            );
        let content = margin
            .beside(v_flex().w_full().items_stretch())
            .pt(px(6.))
            .pb(px(32.))
            .child(self.section(form, window, cx));
        let scroll = self.scroll(section);
        let content = scrolling_column("settings-content", scroll, content, cx);

        v_flex()
            .flex_1()
            .min_w_0()
            .items_stretch()
            .child(title)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    // Whoever turns the wheel wants to be somewhere else.
                    .on_scroll(cx.listener(|page, _, _, _| page.scroller.arrive()))
                    .child(content)
                    .child(edge_of_title(scroll, cx))
                    .child(form.scroller.pull()),
            )
            .child(self.foot(form, margin, window, cx))
    }
}

/// The space beside the column, and beside everything that shares its edges.
#[derive(Clone, Copy, Debug)]
struct Margin {
    left: Pixels,
    right: Pixels,
}

impl Margin {
    /// A chosen host reaches over the column. In a narrow window the scrollbar is near.
    fn of(window: &Window) -> Self {
        if layout::is_narrow(window) {
            Self {
                left: px(20.),
                right: px(27.),
            }
        } else {
            Self {
                left: px(32.),
                right: px(32.),
            }
        }
    }

    fn beside<E>(self, element: E) -> E
    where
        E: Styled,
    {
        element.pl(self.left).pr(self.right)
    }
}

/// The line under the title, which is only there while something is hidden above it.
fn edge_of_title(scroll: &ScrollHandle, cx: &App) -> impl IntoElement + use<> {
    let color = cx.tk().hairline;
    let scroll = scroll.clone();

    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let hidden = -scroll.offset().y;
            let line = rect(bounds.left(), bounds.top(), bounds.size.width, px(1.));

            window.paint_quad(fill(line, color.opacity((hidden / px(12.)).clamp(0., 1.))));
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .w_full()
    .h(px(1.))
}

/// Whoever chooses "Other" with the mouse wants to type.
///
/// The arrow keys only pass by, and Tab leads on to the field.
fn type_after_click(input: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    if !window.last_input_was_keyboard() {
        input.update(cx, |input, cx| input.focus(window, cx));
    }
}

impl std::fmt::Debug for SettingsPage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The inputs are left out, because they hold credentials.
        formatter
            .debug_struct("SettingsPage")
            .field("is_recording", &self.recorder.is_some())
            .field("scroller", &self.scroller)
            .field("answer", &self.answer)
            .finish_non_exhaustive()
    }
}

impl Focusable for SettingsPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_narrow = layout::is_narrow(window);
        let settings = &self.now.settings;
        let shows_end = settings.section == SettingsSection::Upload
            && host_table::has_fixed_time(settings.draft.uploader_kind);

        self.clock
            .set(shows_end.then_some(Beat::Every(motion::EXPIRY)), cx);

        let form = Form {
            now: Rc::clone(&self.now),
            all: Opening::new("all-options-height", self.now.is_advanced(), window, cx),
            is_narrow,
            scroller: self.scroller.within(self.scroll(self.now.settings.section)),
        };
        let list = self.sections(&form, window, cx);
        let column = self.column(&form, window, cx);

        h_flex()
            .size_full()
            .items_stretch()
            .id("settings-page")
            .role(Role::Group)
            .aria_label(format!("Settings, {}", sections::name(settings.section)))
            .track_focus(&self.focus)
            .child(list)
            .child(column)
    }
}
