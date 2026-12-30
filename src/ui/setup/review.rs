//! Step two: what follows from the choice, and the shortcut of the first capture.
//!
//! A setup that was opened again also names every setting that gets another value.
//! Resetting changes some that nobody was asked about, and those nobody would look for.

use gpui_kit::{
    App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, component::v_flex, div, prelude::FluentBuilder as _, px,
};

use sharer::config::AppConfig;

use super::{SetupView, Wish, choice::INSET, draft::Occasion};
use crate::{
    app::shell,
    ui::{
        changes::{self, Setting},
        theme::{Palette as _, TypeRoles as _, radius},
        widgets::{
            actions::plate,
            heading::{page_heading, section_heading},
            setting::SettingRow,
            switch,
        },
        words::COMPUTER,
    },
};

impl SetupView {
    pub(super) fn review(&self, cx: &Context<Self>) -> Div {
        let t = cx.tk();
        let is_reset = self.draft.occasion == Occasion::Reset;
        let compares = self.draft.occasion != Occasion::FirstRun;
        let (title, introduction) = self.review_words();
        let footnote = if is_reset {
            "Your hosts, keys, capture folder, and history are kept.".to_owned()
        } else {
            format!(
                "You can change all of this in Settings. Your history stays on this \
                     {COMPUTER}."
            )
        };

        v_flex()
            .items_stretch()
            .child(page_heading("setup-title", title).track_focus(&self.heading))
            .child(
                div()
                    .mt(px(4.))
                    .t_body()
                    .text_color(t.ink_2)
                    .child(introduction),
            )
            // Switches above a list that they change would push it about.
            .children((!is_reset).then(|| self.switches(cx)))
            .children(compares.then(|| self.changes(cx)))
            .child(
                div()
                    .mt(px(16.))
                    .when(!compares, |note| {
                        note.mt(px(4.))
                            .pt(px(12.))
                            .border_t_1()
                            .border_color(t.hairline)
                    })
                    .t_small()
                    .text_color(t.ink_2)
                    .child(footnote),
            )
    }

    fn review_words(&self) -> (&'static str, SharedString) {
        match (self.draft.occasion, &self.draft.shortcut) {
            (Occasion::FirstRun, Some(keys)) => (
                "Ready for your first capture",
                format!("Press {keys} now, or later in any app.").into(),
            ),

            (Occasion::FirstRun, None) => (
                "Ready for your first capture",
                self.draft.dead_shortcut.as_ref().map_or_else(
                    || self.draft.keyless.into(),
                    |reason| {
                        format!(
                            "{reason}. Start it from the Capture page, or choose other keys in \
                             Settings."
                        )
                        .into()
                    },
                ),
            ),

            (Occasion::Restart, _) => (
                "Review your choices",
                "Cancel keeps everything as it was.".into(),
            ),

            (Occasion::Reset, _) => (
                "Reset settings",
                "These settings will change. Cancel keeps everything as it was.".into(),
            ),
        }
    }

    /// Every setting that gets another value, with what concerns others first.
    fn changes(&self, cx: &Context<Self>) -> Div {
        let t = cx.tk();
        let changes = &self.draft.changes;
        let is_reset = self.draft.occasion == Occasion::Reset;
        let content = if changes.is_empty() {
            let words = if is_reset {
                "All settings are already at their defaults."
            } else {
                "Nothing has changed."
            };

            div()
                .py(px(10.))
                .t_body()
                .text_color(t.ink_2)
                .child(words)
                .into_any_element()
        } else {
            changes::list("setup-changes", changes, cx).into_any_element()
        };
        let plate = div()
            .px(INSET)
            .py(px(3.))
            .rounded(radius::PLATE)
            .bg(t.plate)
            .shadow(t.key_shadow())
            .child(content);

        v_flex()
            .items_stretch()
            .mt(px(16.))
            .children(
                (!is_reset)
                    .then(|| section_heading("setup-changes-title", "What changes").pb(px(8.))),
            )
            .child(plate)
    }

    fn switches(&self, cx: &Context<Self>) -> Div {
        let draft = &self.draft;
        // Without uploads this is the only trace of the host behind the button.
        let host = (!draft.uploads).then(|| {
            let change = plate("setup-host-change", "Change\u{2026}", cx)
                .accessibility_label("Change the host for the Upload button")
                .on_click(cx.listener(|setup, _, _, cx| setup.change_host(cx)));

            SettingRow::new("Upload button", change).help(draft.on_request.clone())
        });
        let sound = switch(
            "setup-sound",
            Setting::Sound,
            draft.habits.plays_sound,
            |draft, is_on| draft.behavior.completion_sound = is_on,
        );
        let login = switch(
            "setup-login",
            Setting::StartAtLogin,
            draft.habits.starts_at_login,
            |draft, is_on| draft.behavior.start_at_login = is_on,
        );

        v_flex()
            .items_stretch()
            .mt(px(14.))
            .children(host)
            .child(sound.help("ShareR makes no other sounds."))
            .child(login.help(draft.login.clone()))
    }

    /// Choose the host of the button "Upload" without asking for uploads.
    ///
    /// One that has closed is not replaced here. The list says so and has nothing chosen.
    fn change_host(&mut self, cx: &mut Context<Self>) {
        if self.is_turning {
            return;
        }

        let host = self.draft.button;

        self.wish = Some(Wish::OtherHost);
        shell::act(cx, |desktop| {
            desktop.edit_wizard(|wizard| wizard.provider = Some(host));
            desktop.return_to_destination();
        });
    }
}

/// Yes or no. The whole row can be pressed, as in the settings.
fn switch(
    id: &'static str,
    setting: Setting,
    is_on: bool,
    write: fn(&mut AppConfig, bool),
) -> SettingRow {
    let control = switch::switch(id, setting.name(), is_on, move |is_on, _, cx| {
        edit(cx, |draft| write(draft, is_on));
    });

    SettingRow::new(setting.name(), control)
        .on_press(move |_, cx| edit(cx, |draft| write(draft, !is_on)))
}

fn edit(cx: &mut App, change: impl FnOnce(&mut AppConfig)) {
    shell::act(cx, |desktop| {
        desktop.edit_wizard(|wizard| change(&mut wizard.draft));
    });
}
