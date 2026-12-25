//! Where somebody finds out what a host has to be told.

use gpui_kit::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    base::MotionReveal,
    component::{ActiveTheme as _, button::Button, h_flex, v_flex},
    div, px, rems,
};
use sharer::upload::UploaderKind;

use crate::{
    app::{launch::HelpPage, shell},
    ui::{
        assets::Lucide,
        motion,
        theme::{Palette as _, TypeRoles as _, layout, radius},
        widgets::{
            actions::{icon, plate, quiet_line},
            answers::{Answers, CopyButton, CopyLook},
            in_view::shown_as_a_whole,
        },
    },
};

/// One upload as `docs/custom-uploaders.md` describes it, with the answer to it.
const EXAMPLE: &str = r#"curl -F "file=@capture.png" "https://uploads.example/upload?time=86400"

{
  "data": {
    "originalName": "capture.png",
    "size": 12345,
    "link": "https://files.example/capture.png",
    "deleteLink": "https://files.example/delete/a1b2c3",
    "expiresAt": "2030-01-31T12:00:00Z"
  }
}"#;

/// The way to the page on which a host shows its key.
pub(crate) fn key_page(kind: UploaderKind) -> Option<Button> {
    let label = match kind {
        UploaderKind::Imgur => "Open your Imgur applications",
        UploaderKind::Pixeldrain => "Open your Pixeldrain API keys",
        UploaderKind::Sul => "Open your s-ul account",
        _ => return None,
    };

    Some(outside(label, HelpPage::KeyOf(kind)))
}

/// The way to the description of the own server, where no example fits.
pub(crate) fn server_page() -> Button {
    outside("What your server has to answer", HelpPage::OwnServer)
}

fn outside(label: &'static str, page: HelpPage) -> Button {
    quiet_line("host-help", Lucide::ExternalLink, label)
        .on_click(move |_, _, cx| shell::act(cx, |desktop| desktop.open_help(page)))
}

/// A line that unfolds an example for the own server.
#[derive(IntoElement)]
pub(crate) struct ServerExample {
    is_open: bool,
    answers: Entity<Answers>,
    toggle: Box<dyn Fn(&mut App)>,
}

impl ServerExample {
    /// `answers` are those of the page. The page is drawn again when something was copied.
    pub(crate) fn new(
        is_open: bool,
        answers: &Entity<Answers>,
        toggle: impl Fn(&mut App) + 'static,
    ) -> Self {
        Self {
            is_open,
            answers: answers.clone(),
            toggle: Box::new(toggle),
        }
    }

    fn example(&self, cx: &App) -> AnyElement {
        let t = cx.tk();
        // The lines keep their spaces. A narrow window moves them sideways.
        let lines = EXAMPLE.lines().map(|line| {
            div()
                .min_h(rems(1.125))
                .whitespace_nowrap()
                .child(line.replace(' ', "\u{a0}"))
        });
        let text = div()
            .p(px(12.))
            .rounded(radius::CONTROL)
            .border_1()
            .border_color(t.hairline)
            .bg(t.well)
            .t_small()
            .font_family(cx.theme().mono_font_family.clone())
            .children(lines);
        let text = text
            .id("server-example-text")
            .test_support()
            .role(Role::Code)
            .aria_label(EXAMPLE)
            .overflow_x_scroll();
        let copy = CopyButton {
            label: "Copy example",
            icon: Lucide::Copy,
            look: CopyLook::Plate,
            answers: &self.answers,
        };
        let copy = copy.build("copy-server-example", cx, |desktop| {
            desktop.copy_example(EXAMPLE);
        });
        let page = plate("server-docs", "Open documentation", cx)
            .icon(icon(Lucide::ExternalLink))
            .on_click(|_, _, cx| {
                shell::act(cx, |desktop| desktop.open_help(HelpPage::OwnServer));
            });

        v_flex()
            .w_full()
            .items_stretch()
            .gap(px(8.))
            // The shadows of the buttons would be cut off while the area unfolds.
            .pt(px(6.))
            .pb(px(2.))
            .child(text)
            .child(
                shown_as_a_whole(h_flex())
                    .flex_wrap()
                    .gap(px(8.))
                    .child(copy)
                    .child(page),
            )
            .into_any_element()
    }
}

impl RenderOnce for ServerExample {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (share, glyph) = if self.is_open {
            (1., Lucide::ChevronDown)
        } else {
            (0., Lucide::ChevronRight)
        };
        let share = motion::ease("server-example-share", share, motion::REVEAL, window, cx);
        let example =
            (share > 0.).then(|| MotionReveal::new("server-example", share, self.example(cx)));
        let toggle = self.toggle;
        let line = quiet_line("server-example", glyph, "Example request and answer")
            .ml(-layout::OUTSET)
            .aria_expanded(self.is_open)
            .on_click(move |_, _, cx| toggle(cx));

        v_flex()
            .items_stretch()
            .child(shown_as_a_whole(h_flex()).child(line))
            .children(example)
    }
}

impl std::fmt::Debug for ServerExample {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ServerExample")
            .field("is_open", &self.is_open)
            .field("answers", &self.answers)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both show the same answer, and only the document is read by many.
    #[test]
    fn the_example_is_the_one_of_the_documentation() {
        const DOCUMENT: &str = include_str!("../../../docs/custom-uploaders.md");

        for name in ["originalName", "size", "link", "deleteLink", "expiresAt"] {
            assert!(EXAMPLE.contains(&format!("\"{name}\"")), "{name}");
            assert!(DOCUMENT.contains(&format!("\"{name}\"")), "{name}");
        }

        assert!(DOCUMENT.contains("multipart field named `file`"));
        assert!(DOCUMENT.contains("`time` query parameter"));
    }
}
