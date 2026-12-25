//! The one menu of a capture, and how every other menu opens.
//!
//! Its button in the readout, the button of a history row, and a right click show the same.
//! What is impossible is left out, and what has to wait stands there with its reason.

use gpui_kit::{
    Anchor, App, ElementId, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    Styled, Window, component::button::Button, rems,
};

use super::{
    actions::{icon, quiet_icon},
    answers::{self, Answers},
    commands,
    menu_button::MenuButton,
    menu_layer::RightClick,
    popup::{Entry, Menu},
    verbs::{self, Subject, Verb},
};
use crate::{
    app::{desktop::Desktop, state::Page},
    ui::{assets::Lucide, words},
};

/// What a capture is there for, in the order of the menu.
const USES: [Verb; 8] = [
    Verb::CopyLink,
    Verb::OpenLink,
    Verb::CopyImage,
    Verb::CopyFile,
    Verb::Open,
    Verb::ShowInFolder,
    Verb::CopyPath,
    Verb::Upload,
];

/// Everything that can be done with one capture, and the button that answers for it.
#[derive(Clone, Debug)]
pub(crate) struct CaptureMenu {
    /// Of the button, which says "Copied" for the whole menu.
    pub id: ElementId,
    pub subject: Subject,
    pub desktop: Entity<Desktop>,
    pub answers: Entity<Answers>,
}

impl CaptureMenu {
    /// The button without its menu, see [`Self::below`].
    pub(crate) fn button(&self, cx: &App) -> Button {
        let (words, glyph) = if self.answers.read(cx).is_answered(&self.id) {
            (words::COPIED, Lucide::Check)
        } else {
            ("More actions", Lucide::Ellipsis)
        };

        quiet_icon(self.id.clone(), glyph, words)
    }

    /// Open the menu below this button. `name` is that of the capture.
    pub(crate) fn below(self, button: Button, name: SharedString) -> impl IntoElement {
        opening(button, Anchor::TopRight, move |cx| self.fill(&name, cx))
    }

    /// Open the menu of an element on a right click, or with the menu key.
    pub(crate) fn on_right_click<E>(
        self,
        element: E,
        name: SharedString,
    ) -> impl IntoElement + use<E>
    where
        E: InteractiveElement + ParentElement + Styled + IntoElement + 'static,
    {
        RightClick::new(element, move |cx| self.fill(&name, cx))
    }

    /// Do what the menu offers, also for a key. The button answers if something was copied.
    pub(crate) fn run(&self, verb: Verb, window: &mut Window, cx: &mut App) {
        if verb.copies() {
            answers::run(&self.answers, self.id.clone(), cx, |desktop| {
                verb.act(self.subject.target, desktop);
            });
        } else {
            verb.run(self.subject, window, cx);
        }
    }

    fn fill(&self, name: &str, cx: &App) -> Menu {
        let desktop = self.desktop.read(cx);
        let is_large = desktop.state.page == Page::Capture;
        let is_offered = |verb: &Verb| {
            self.subject.offers(*verb)
                && match verb {
                    Verb::ShowLarge => !is_large,
                    Verb::ShowInHistory => is_large,
                    _ => true,
                }
        };
        let offered = |verbs: &[Verb]| {
            let verbs = verbs.iter().copied().filter(is_offered);

            verbs
                .map(|verb| self.entry(verb, desktop))
                .collect::<Vec<_>>()
        };

        Menu::new(format!("Actions for {name}"))
            .width(rems(14.))
            .group(offered(&[Verb::ShowLarge, Verb::ShowInHistory]))
            .group(offered(&USES))
            .group(offered(&[Verb::CopyDeletionLink, Verb::OpenDeletionPage]))
            .group(offered(&[Verb::RemoveFromHistory, Verb::DeleteLocalFile]))
    }

    fn entry(&self, verb: Verb, desktop: &Desktop) -> Entry {
        let menu = self.clone();

        Entry::new(label(verb, self.subject, desktop), move |window, cx| {
            menu.run(verb, window, cx);
        })
        .icon(icon(verb.icon()))
        .danger(verb == Verb::DeleteLocalFile)
        .key(commands::key_of(verb, self.subject))
        .refused(verbs::refusal(verb, self.subject, &desktop.state))
    }
}

/// Open a menu below a button, or above it where there is no room.
pub(crate) fn opening(
    button: Button,
    anchor: Anchor,
    fill: impl Fn(&App) -> Menu + 'static,
) -> impl IntoElement {
    MenuButton::new(button, anchor, fill)
}

/// Name of a command. Without a host the upload leads to the settings.
fn label(verb: Verb, subject: Subject, desktop: &Desktop) -> SharedString {
    if verb != Verb::Upload {
        return verb.label().into();
    }

    if desktop.state.settings.uploader_ready {
        verbs::upload_label(subject, &words::host(desktop.config()))
    } else {
        "Choose a host\u{2026}".into()
    }
}
