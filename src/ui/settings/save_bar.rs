//! What becomes of the draft: its problems, the number of changes, and the decision.
//!
//! The bar rises when something was changed. It answers "Saved" and goes down again.

use gpui_kit::{
    AnyElement, App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    component::{Disableable as _, Icon, h_flex, v_flex},
    div, px,
};

use super::{Margin, SettingsPage, checks, form::Form, unfold::unfold};
use crate::{
    app::{
        desktop::Desktop,
        shell,
        state::{Page, Tone},
    },
    ui::{
        assets::Lucide,
        changes::{self, Setting},
        motion,
        theme::{Palette as _, TypeRoles as _, layout},
        voice::News,
        widgets::{
            actions::{icon, is_single, plate, primary, refuse},
            bar::action_bar,
            note::tone_mark,
            reach,
        },
    },
};

/// How a draft came to its end.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Answer {
    Saved,
    Discarded,
    /// Every change was taken back by hand.
    Undone,
}

/// What the bar has to say, from the most to the least urgent.
enum Message {
    Answered(Answer),
    Busy(SharedString),
    Recording,
    Problem(Setting, SharedString),
    /// The last attempt has failed, and another one can work.
    Refused(Setting, SharedString),
    Changes(usize),
}

/// What the bar counts, or what has to be corrected first.
pub(in crate::ui) fn spoken(desktop: &Desktop) -> News {
    let state = &desktop.state;
    let (settings, saved) = (&state.settings, desktop.config());

    if state.page != Page::Settings || state.wizard.visible || !settings.dirty {
        return News::Nothing;
    }

    // The draft is not complete until the keys are known.
    if settings.recording.is_some() {
        return News::Pending;
    }

    let words = checks::problem(&settings.draft, saved).map_or_else(
        || counted(changes::count(settings, saved)),
        |(_, words)| words,
    );

    News::of(Tone::Neutral, [words.as_ref()])
}

impl SettingsPage {
    /// Save the draft, or lead to what is wrong with it.
    pub(in crate::ui) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let desktop = self.desktop.read(cx);
        let settings = &desktop.state.settings;

        if !settings.dirty || desktop.state.work.is_busy() || settings.recording.is_some() {
            return;
        }

        if let Some((setting, _)) = checks::problem(&settings.draft, desktop.config()) {
            self.lead_to(setting, window, cx);

            return;
        }

        shell::act(cx, Desktop::save_settings);

        if checks::refused_folder(&self.desktop.read(cx).state.settings).is_some() {
            self.lead_to(Setting::Folder, window, cx);
        } else {
            self.answered(Answer::Saved, window, cx);
        }
    }

    pub(super) fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        shell::act(cx, Desktop::discard_settings);
        self.answered(Answer::Discarded, window, cx);
    }

    /// Notice that a draft began or ended somewhere else.
    pub(super) fn follow_draft(&mut self) {
        let is_dirty = self.now.settings.dirty;

        if is_dirty {
            self.answer = None;
            self.settling = None;
        } else if self.was_dirty {
            // The answer to a button of this bar replaces this one.
            self.answer = Some(Answer::Undone);
        }

        self.was_dirty = is_dirty;
    }

    /// Everything below the column, as far as it has risen.
    pub(super) fn foot(
        &self,
        form: &Form,
        margin: Margin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_there = form.now.settings.dirty || self.settling.is_some();
        let decision = self.decision(form, window, cx);
        let bar = unfold("save-bar-rises", is_there, window, cx, |_, cx| {
            // The column of the form and this bar have the same edges.
            let line = h_flex()
                .w_full()
                .max_w(layout::FORM)
                .mx_auto()
                .child(decision);

            margin.beside(action_bar("save-bar", cx)).child(line)
        });

        v_flex()
            .flex_none()
            .items_stretch()
            .children(self.news(margin, window, cx))
            .children(self.refusal(form, margin, window, cx))
            .children(bar)
    }

    /// Say what happened, if it did.
    fn answered(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        if self.desktop.read(cx).state.settings.dirty {
            return;
        }

        // The buttons leave now, and the work goes on where it was.
        if self.decision.contains_focused(window, cx) {
            self.edited
                .as_ref()
                .filter(|edited| self.focus.contains(edited, window))
                .unwrap_or(&self.focus)
                .clone()
                .focus(window, cx);
        }

        self.was_dirty = false;
        self.answer = Some(answer);
        self.settling = Some(cx.spawn(async move |page, cx| {
            cx.background_executor().timer(motion::CONFIRM).await;

            // The window can be closed by then.
            let _ = page.update(cx, |page, cx| {
                page.settling = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn message(&self, form: &Form) -> Message {
        let settings = &form.now.settings;
        let problem = || checks::problem(&settings.draft, &form.now.saved);

        if let Some(answer) = self.answer {
            Message::Answered(answer)
        } else if let Some(words) = form.wait("You can save") {
            Message::Busy(words)
        } else if settings.recording.is_some() {
            Message::Recording
        } else if let Some((setting, words)) = problem() {
            Message::Problem(setting, words)
        } else if let Some(words) = checks::refused_folder(settings) {
            Message::Refused(Setting::Folder, words)
        } else {
            Message::Changes(changes::count(settings, &form.now.saved))
        }
    }

    fn decision(&self, form: &Form, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let message = self.message(form);
        let (mark, words) = describe(&message, cx);
        // Beside the buttons a whole sentence would need more lines than the bar is high.
        let shown = message
            .place()
            .filter(|_| layout::is_narrow(window))
            .map_or_else(
                || words.clone(),
                |setting| checks::brief(setting, form.draft()),
            );
        let is_answered = matches!(message, Message::Answered(_));
        let can_save = matches!(message, Message::Changes(_) | Message::Refused(..));
        let text = h_flex()
            .id("save-bar-message")
            .test_support()
            .role(Role::Status)
            .aria_label(words.clone())
            .flex_1()
            .min_w_0()
            .gap(px(8.))
            .t_row()
            .children(mark)
            .child(div().min_w_0().child(shown));
        let show = message.place().map(|setting| {
            plate("show-problem", "Show", cx).on_click(cx.listener(move |page, _, window, cx| {
                page.lead_to(setting, window, cx);
            }))
        });
        let discard = plate("discard-settings", "Discard", cx).on_click(cx.listener(
            |page, event, window, cx| {
                if is_single(event) {
                    page.discard(window, cx);
                }
            },
        ));
        let save = primary("save-settings", "Save changes", cx)
            .disabled(!can_save)
            .on_click(cx.listener(|page, event, window, cx| {
                if is_single(event) {
                    page.save(window, cx);
                }
            }));
        let buttons = (!is_answered).then(|| {
            reach::beside(h_flex())
                .flex_none()
                .track_focus(&self.decision)
                .gap(px(8.))
                .children(show)
                // The settings of a running job stay as they are, see the controller.
                .child(refuse(discard, form.wait("You can discard your changes")))
                .child(save)
        });

        h_flex()
            .w_full()
            .gap(px(12.))
            .child(text)
            .children(buttons)
            .into_any_element()
    }
}

impl Message {
    /// Where "Show" leads.
    const fn place(&self) -> Option<Setting> {
        match self {
            Self::Problem(setting, _) | Self::Refused(setting, _) => Some(*setting),
            _ => None,
        }
    }
}

fn describe(message: &Message, cx: &App) -> (Option<Icon>, SharedString) {
    let t = cx.tk();
    let marked = |tone| {
        let (name, color) = tone_mark(tone, cx);

        Some(icon(name).text_color(color))
    };

    match message {
        Message::Answered(Answer::Saved) => {
            (Some(icon(Lucide::Check).text_color(t.ink)), "Saved".into())
        }

        Message::Answered(Answer::Discarded) => (None, "Changes discarded".into()),

        Message::Answered(Answer::Undone) => (None, "Nothing to save".into()),

        Message::Busy(words) => (marked(Tone::Neutral), words.clone()),

        Message::Recording => (marked(Tone::Neutral), "Finish the shortcut first".into()),

        Message::Problem(_, words) => (marked(Tone::Caution), words.clone()),

        Message::Refused(_, words) => (marked(Tone::Failure), words.clone()),

        Message::Changes(count) => (None, counted(*count)),
    }
}

fn counted(changes: usize) -> SharedString {
    match changes {
        1 => "1 unsaved change".into(),
        count => format!("{count} unsaved changes").into(),
    }
}
