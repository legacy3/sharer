//! Files that have no picture to show.
//!
//! That is ordinary for a PDF or an archive, so it never looks like an error.
//! In lists use the [`Thumbnail`](super::thumbnail::Thumbnail), which falls back to the same icon.

use gpui_kit::{
    App, Div, IntoElement, ParentElement as _, Pixels, RenderOnce, SharedString, Size, Styled as _,
    Window,
    component::{h_flex, v_flex},
    div, px,
};

use super::actions::icon;
use crate::ui::{
    assets::Lucide,
    theme::{Palette as _, TypeRoles as _, radius, sheet_shadow},
    words,
};

/// The icon that stands for a type of file, chosen by its name.
pub(crate) fn file_icon(name: &str) -> Lucide {
    // The type is written the way people do, for example "WebP".
    let Some(extension) = words::extension(name).map(|name| name.to_ascii_uppercase()) else {
        return Lucide::File;
    };

    match extension.as_str() {
        "PNG" | "JPEG" | "GIF" | "BMP" | "WEBP" | "AVIF" | "HEIC" | "TIFF" | "SVG" => {
            Lucide::FileImage
        }

        "MP4" | "MKV" | "WEBM" | "MOV" | "AVI" => Lucide::Film,

        "MP3" | "FLAC" | "OGG" | "WAV" | "M4A" | "OPUS" => Lucide::Music,

        "ZIP" | "TAR" | "GZ" | "XZ" | "ZST" | "7Z" | "RAR" => Lucide::FileArchive,

        "RS" | "JS" | "TS" | "PY" | "C" | "H" | "CPP" | "GO" | "JSON" | "TOML" | "YAML" | "YML"
        | "HTML" | "CSS" | "SH" => Lucide::FileCode,

        "PDF" | "TXT" | "MD" | "DOC" | "DOCX" | "ODT" | "RTF" | "CSV" | "LOG" => Lucide::FileText,

        _ => Lucide::File,
    }
}

/// A sheet that stands for the file on the bench, with type, name, and facts.
#[derive(Clone, Debug, IntoElement)]
pub(crate) struct FileTile {
    name: SharedString,
    detail: SharedString,
    /// The first lines of a text, and how much room there is for them.
    excerpt: Option<(SharedString, Size<Pixels>)>,
}

impl FileTile {
    /// `name` decides the icon; both texts have to be safe to display.
    pub(crate) fn new(name: impl Into<SharedString>, detail: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            detail: detail.into(),
            excerpt: None,
        }
    }

    /// Show how a text begins, on a larger sheet if there is `room`.
    pub(crate) fn excerpt(mut self, text: Option<SharedString>, room: Size<Pixels>) -> Self {
        self.excerpt = text.map(|text| (text, room));
        self
    }

    fn sheet(&self, cx: &App) -> Div {
        /// Name and facts stand below the sheet.
        const WORDS: Pixels = px(64.);

        let t = cx.tk();
        let flag = words::extension(&self.name).map(|extension| {
            div()
                .absolute()
                .top(px(10.))
                .left(px(-1.))
                .px(px(6.))
                .py(px(1.))
                .rounded_r(radius::FLAG)
                .bg(t.ink)
                .text_color(t.chassis)
                .t_small()
                .child(extension)
        });

        let sheet = v_flex()
            .relative()
            .flex_none()
            .bg(t.plate)
            .shadow(sheet_shadow());

        let sheet = if let Some((text, room)) = &self.excerpt {
            let text = div()
                .size_full()
                .overflow_hidden()
                .t_small()
                .text_color(t.ink)
                .child(text.clone());

            sheet
                .w((room.width * 0.8).min(px(420.)))
                .h((room.height - WORDS).min(px(260.)).max(px(72.)))
                .pt(px(40.))
                .px(px(16.))
                .pb(px(12.))
                .child(text)
        } else {
            sheet
                .w(px(116.))
                .h(px(148.))
                .items_center()
                .justify_center()
                .child(
                    icon(file_icon(&self.name))
                        .size(px(38.))
                        .text_color(t.ink_2),
                )
        };

        sheet.children(flag)
    }
}

impl RenderOnce for FileTile {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let sheet = self.sheet(cx);
        let name = h_flex()
            .mt(px(14.))
            .w_full()
            .justify_center()
            .t_row()
            .text_color(cx.tk().bench_ink)
            .child(div().min_w_0().text_ellipsis_middle().child(self.name));
        let detail = div()
            .t_small()
            .text_center()
            .text_color(cx.tk().bench_ink_2)
            .child(self.detail);

        v_flex()
            .min_w(px(260.))
            .items_center()
            .child(sheet)
            .child(name)
            .child(detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_is_recognized_regardless_of_its_case() {
        assert_eq!(file_icon("Report.PDF"), Lucide::FileText);
        assert_eq!(file_icon("clip.Mp4"), Lucide::Film);
        assert_eq!(file_icon("photo.jpg"), Lucide::FileImage);
        assert_eq!(file_icon("region.webp"), Lucide::FileImage);
        assert_eq!(file_icon("README"), Lucide::File);
    }
}
