//! Where new captures go, as a setting that is always in reach.
//!
//! It states and changes the future: the capture on the bench is not touched by it.
//! The button stays usable while a job runs, because that job keeps its options.

use gpui_kit::{
    Anchor, App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window,
    component::{
        Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, rems,
};

use super::{
    actions::icon,
    menu::opening,
    place::{Place, glyph},
    popup::{Entry, Menu},
};
use crate::{
    app::{desktop::Desktop, shell, state::SettingsSection},
    ui::{
        assets::Lucide,
        lifetime::Promise,
        theme::{Palette as _, TypeRoles as _},
        words::{self, COMPUTER},
    },
};

const TOOLTIP: &str = "Where new captures go";

/// The button in the title bar with its menu.
#[derive(Clone, Debug, IntoElement)]
pub(crate) struct Destination {
    uploads: bool,
    place: Place,
    host: SharedString,
    host_and_time: String,
    is_ready: bool,
    is_compact: bool,
}

impl Destination {
    /// Read the saved configuration. A draft does not count before it is saved.
    pub(crate) fn new(desktop: &Desktop, is_compact: bool) -> Self {
        let config = desktop.config();
        let host = words::host(config);

        Self {
            uploads: config.behavior.auto_upload_captures,
            place: Place::of_new_captures(config),
            host_and_time: Promise::of(config).host_and_time(&host),
            is_ready: config.upload_target().validate().is_ok(),
            host,
            is_compact,
        }
    }

    /// The whole sentence. A small window only shows its end.
    fn name(&self) -> SharedString {
        if !self.uploads {
            format!("New captures: this {COMPUTER}").into()
        } else if self.is_ready {
            format!("New captures: public on {}", self.host).into()
        } else {
            "New captures: host not set up".into()
        }
    }

    fn label(&self) -> SharedString {
        if !self.is_compact {
            self.name()
        } else if !self.uploads {
            format!("This {COMPUTER}").into()
        } else if self.is_ready {
            format!("Public on {}", self.host).into()
        } else {
            "Host not set up".into()
        }
    }

    fn fill(&self) -> Menu {
        let keep = Entry::choice(
            format!("Keep on this {COMPUTER}"),
            !self.uploads,
            |_, cx| choose(false, cx),
        );
        let upload = if self.is_ready {
            Entry::choice(
                format!("Upload right away: public on {}", self.host_and_time),
                self.uploads,
                |_, cx| choose(true, cx),
            )
        } else {
            Entry::new("Upload right away: set up a host first\u{2026}", |_, cx| {
                open_upload_settings(cx);
            })
        };

        Menu::new(TOOLTIP)
            .width(rems(16.25))
            .group([keep, upload])
            .group([Entry::new("Upload settings", |_, cx| {
                open_upload_settings(cx);
            })])
    }
}

impl RenderOnce for Destination {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = cx.tk();
        let label = self.label();
        let spoken = self.name();
        let face = h_flex()
            .gap(px(8.))
            .min_w_0()
            .child(glyph(self.place, cx))
            .child(
                div()
                    .t_body()
                    .text_color(t.ink)
                    .min_w_0()
                    .max_w(rems(16.25))
                    // The end of an address tells more than its middle.
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_middle()
                    .child(label),
            )
            .child(icon(Lucide::ChevronDown).size(px(14.)).text_color(t.ink_2));

        let button = Button::new("destination")
            .ghost()
            .small()
            .h(rems(1.75))
            .px(px(8.))
            .min_w_0()
            .when(self.is_compact, |button| button.tooltip(TOOLTIP))
            .accessibility_label(spoken)
            .child(face);

        opening(button, Anchor::TopLeft, move |_| self.fill())
    }
}

fn choose(upload: bool, cx: &mut App) {
    shell::act(cx, |desktop| desktop.upload_new_captures(upload));
}

fn open_upload_settings(cx: &mut App) {
    shell::act(cx, |desktop| desktop.show_settings(SettingsSection::Upload));
}
