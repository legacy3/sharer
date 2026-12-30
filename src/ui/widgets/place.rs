//! Square and circle: where a file is.
//!
//! The shape carries the meaning and the color repeats it.
//! Use the glyph wherever something is said to be on this computer or public.

use gpui_kit::{
    App, Div, Hsla, IntoElement, ParentElement as _, SharedString, Styled as _, component::h_flex,
    div, px,
};

use sharer::config::AppConfig;

use crate::ui::theme::{Palette as _, Tokens, TypeRoles as _};

/// Where a file is, or where new captures go.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Place {
    /// One pixel: on this computer.
    Here,
    /// A node of the network: there is a public link.
    Public,
    /// The node that is not there yet.
    NotPublic,
}

impl Place {
    /// Where new captures go. A host that is not set up makes nothing public.
    pub(crate) fn of_new_captures(config: &AppConfig) -> Self {
        if !config.behavior.auto_upload_captures {
            Self::Here
        } else if config.upload_target().validate().is_ok() {
            Self::Public
        } else {
            Self::NotPublic
        }
    }

    /// The color of a frame around something that goes there.
    pub(crate) const fn frame(self, t: &Tokens) -> Hsla {
        match self {
            Self::Here | Self::NotPublic => t.local_fill,
            Self::Public => t.public_fill,
        }
    }
}

/// The glyph in a box of 10 px, so that text beside it lines up.
pub(crate) fn glyph(place: Place, cx: &App) -> Div {
    let t = cx.tk();

    let shape = match place {
        Place::Here => div().size(px(9.)).rounded(px(1.5)).bg(t.local_fill),

        Place::Public => div().size(px(10.)).rounded_full().bg(t.public_fill),

        Place::NotPublic => div()
            .size(px(10.))
            .rounded_full()
            .border(px(1.5))
            .border_color(t.control),
    };

    h_flex()
        .flex_none()
        .size(px(10.))
        .justify_center()
        .child(shape)
}

/// Glyph and words on one small line, for list rows.
pub(crate) fn place_line(
    place: Place,
    words: impl Into<SharedString>,
    cx: &App,
) -> impl IntoElement {
    let t = cx.tk();
    let color = if place == Place::Public {
        t.public
    } else {
        t.ink_2
    };

    h_flex()
        .gap(px(8.))
        .min_w_0()
        .child(glyph(place, cx))
        .child(
            div()
                .t_small()
                .text_color(color)
                .truncate()
                .child(words.into()),
        )
}

#[cfg(test)]
mod tests {
    use sharer::upload::UploaderKind;

    use super::*;

    #[test]
    fn a_frame_is_only_public_if_a_host_can_take_the_capture() {
        let place = |uploads, host| {
            let mut config = AppConfig {
                uploader_kind: host,
                ..AppConfig::default()
            };

            config.behavior.auto_upload_captures = uploads;
            Place::of_new_captures(&config)
        };

        assert_eq!(place(false, UploaderKind::Litterbox), Place::Here);
        assert_eq!(place(true, UploaderKind::Litterbox), Place::Public);
        // Its address is missing.
        assert_eq!(place(true, UploaderKind::Custom), Place::NotPublic);

        for t in [false, true].map(Tokens::of) {
            assert_eq!(Place::Public.frame(&t), t.public_fill);
            assert_eq!(Place::NotPublic.frame(&t), t.local_fill);
        }
    }
}
