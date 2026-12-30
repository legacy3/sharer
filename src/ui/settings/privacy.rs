//! Privacy: what a file name tells, what an upload leaves out, and its way.

use gpui_kit::{
    App, Context, Div, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div, px,
    rems,
};
use sharer::config::{AppConfig, CaptureNameMode};

use super::{
    SettingsPage,
    form::{Form, Lock, OneOf, groups, hint},
    unfold::{Steady, unfold},
};
use crate::{
    recording::ffmpeg::{self, install::DownloadSource},
    ui::{
        changes::Setting,
        options::NAME_MODES,
        widgets::{field::Field, setting::setting_group},
    },
};

impl SettingsPage {
    pub(super) fn privacy(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        groups()
            .child(self.file_names(form, window, cx))
            .child(before_upload(form))
            .child(connection(form, cx))
            .child(contacts(form, cx))
    }

    fn file_names(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mode = form.draft().capture_naming.mode;
        let is_custom = mode == CaptureNameMode::Custom;
        let field = self.custom_name(form);
        let field = unfold("custom-name-reveal", is_custom, window, cx, |_, _| {
            div().pt(px(4.)).pb(px(10.)).child(field)
        });
        let naming = &form.draft().capture_naming;
        let is_title = naming.mode == CaptureNameMode::ActiveWindow;
        let is_sent = naming.send_window_title;
        let in_uploads = unfold("window-title-reveal", is_title, window, cx, |_, _| {
            form.switch(Setting::SendWindowTitle, is_sent, |draft, is_on| {
                draft.capture_naming.send_window_title = is_on;
            })
            .help(
                "Anyone with a link can read it, except on img.fish. Titles can contain names, \
                 subjects, and addresses.",
            )
        });
        let words = SharedString::from(names(form.draft()));
        let modes = OneOf {
            options: &NAME_MODES,
            read: |config| config.capture_naming.mode,
            write: |config, mode| config.capture_naming.mode = mode,
        };
        let row = form
            .picker(Setting::FileName, rems(13.), modes)
            .help(words.clone())
            .first();

        setting_group("file-names-title", "Capture filenames")
            .child(Steady::new("file-name-row", words, row))
            .children(field)
            .children(in_uploads)
    }

    fn custom_name(&self, form: &Form) -> impl IntoElement + use<> {
        let setting = Setting::CustomName;
        let is_empty = form.draft().capture_naming.custom_name.trim().is_empty();
        let mistake = is_empty && self.inputs.custom_name.is_checked;
        let field = Field::text(setting.label(), &self.inputs.custom_name.state, |input| {
            input.id(setting.id())
        })
        .help("ShareR adds the extension and replaces characters that are not allowed.")
        .error(mistake.then_some("Enter a name for new captures"))
        .changed(form.is_changed(setting));

        form.scroller.place(setting, field)
    }
}

/// What a new capture is called, here and for others.
fn names(draft: &AppConfig) -> String {
    let is_neutral = draft.capture_naming.hides_window_title() || draft.uploader_kind.hides_names();

    match sample(draft) {
        Some(sample) if is_neutral => format!("Example: {sample}. Uploads get a neutral name."),
        Some(sample) => format!("Example: {sample}. Anyone with a link can see it."),
        None if is_neutral => "Uploads get a neutral name.".to_owned(),
        None => "Anyone with a link can see the name.".to_owned(),
    }
}

/// The name of a file under the drafted rule, once there is one.
fn sample(draft: &AppConfig) -> Option<String> {
    const WINDOW: &str = "Release checklist";
    const RANDOM: &str = "9f2c41d87ab05e36c1f4a2e98d7b6035";

    let naming = &draft.capture_naming;
    let stem = match naming.mode {
        CaptureNameMode::Custom if naming.custom_name.trim().is_empty() => return None,
        CaptureNameMode::Custom => crate::naming::window_title_stem(&naming.custom_name),
        CaptureNameMode::ActiveWindow => crate::naming::window_title_stem(WINDOW),
        CaptureNameMode::Friendly => "quiet-otter-4821".to_owned(),
        CaptureNameMode::Random => RANDOM.to_owned(),
    };

    Some(format!("{}.png", in_short(&stem)))
}

/// Without its middle, if the name would fill several lines of help.
fn in_short(stem: &str) -> String {
    const LONGEST: usize = 24;
    const KEPT: usize = 8;

    let letters: Vec<char> = stem.chars().collect();

    if letters.len() <= LONGEST {
        return stem.to_owned();
    }

    let start: String = letters[..KEPT].iter().collect();
    let end: String = letters[letters.len() - KEPT..].iter().collect();

    format!("{start}\u{2026}{end}")
}

fn before_upload(form: &Form) -> Div {
    let is_on = form.draft().privacy.remove_exif;

    setting_group("before-upload-title", "Before an upload").child(
        form.switch(Setting::RemoveMetadata, is_on, |draft, is_on| {
            draft.privacy.remove_exif = is_on;
        })
        .help(
            "Camera, location, and comments in JPEG, PNG, WebP, and GIF. ShareR asks before it \
             uploads photos, videos, and SVG that it cannot clean.",
        )
        .first(),
    )
}

fn connection(form: &Form, cx: &App) -> Div {
    let is_required = form.draft().privacy.require_tor;
    let is_forced = form.now.is_proxy_forced;
    let words = if is_forced {
        "Required by --require-proxy until ShareR quits."
    } else if is_required {
        "SOCKS5 on 127.0.0.1, port 9050 or 9150. Without a proxy, nothing is uploaded."
    } else {
        "A local SOCKS5 proxy goes first if ShareR finds one. Otherwise, the proxy rules of your \
         environment or system apply."
    };
    let row = if is_forced {
        form.locked(Setting::RequireProxy, Lock::AlwaysOn)
    } else {
        form.switch(Setting::RequireProxy, is_required, |draft, is_on| {
            draft.privacy.require_tor = is_on;
        })
    };
    let row = Steady::new("require-proxy-row", words, row.help(words).first());
    let group = setting_group("connection-title", "Connection").child(row);
    let group = if is_forced {
        let saved = if is_required {
            "Your saved setting requires a proxy as well."
        } else {
            "Your saved setting does not require a proxy. It applies again without the option."
        };

        group.child(hint(saved, cx))
    } else {
        group
    };

    group.child(hint(
        "ShareR checks that a proxy responds, not where it leads. Use one you trust.",
        cx,
    ))
}

/// Everybody that `ShareR` ever talks to.
fn contacts(form: &Form, cx: &App) -> Div {
    let is_on = form.draft().privacy.check_for_updates;
    let row = form
        .switch(Setting::CheckForUpdates, is_on, |draft, is_on| {
            draft.privacy.check_for_updates = is_on;
        })
        .help("Asks GitHub for the latest version. Sends no captures and no filenames.")
        .first();

    setting_group("contacts-title", "What ShareR contacts")
        .child(row)
        .child(hint(others(ffmpeg::install::source().ok().as_ref()), cx))
}

/// Whom it talks to only after a click or a capture.
fn others(source: Option<&DownloadSource>) -> String {
    let download = source.map_or_default(|source| {
        format!(", and {} if you let it download FFmpeg", source.provider)
    });

    format!("Apart from that, ShareR contacts only the host you upload to{download}.")
}

#[cfg(test)]
mod tests {
    use sharer::upload::UploaderKind;

    use super::*;

    #[test]
    fn everybody_that_is_contacted_is_named() {
        assert_eq!(
            others(None),
            "Apart from that, ShareR contacts only the host you upload to."
        );

        if let Ok(source) = ffmpeg::install::source() {
            assert!(others(Some(&source)).contains(source.provider));
        }
    }

    #[test]
    fn the_sample_follows_the_rules_for_file_names() {
        let mut draft = AppConfig::default();

        assert_eq!(
            names(&draft),
            "Example: Release-checklist.png. Uploads get a neutral name."
        );

        // img.fish would show the name, so it never gets one.
        draft.capture_naming.send_window_title = true;
        assert_eq!(
            names(&draft),
            "Example: Release-checklist.png. Uploads get a neutral name."
        );

        draft.uploader_kind = UploaderKind::Catbox;
        assert_eq!(
            names(&draft),
            "Example: Release-checklist.png. Anyone with a link can see it."
        );

        draft.capture_naming.mode = CaptureNameMode::Custom;
        draft.capture_naming.custom_name = "my project: final".to_owned();
        assert_eq!(sample(&draft).as_deref(), Some("my-project-final.png"));

        draft.capture_naming.mode = CaptureNameMode::Random;
        assert_eq!(
            sample(&draft).as_deref(),
            Some("9f2c41d8\u{2026}8d7b6035.png")
        );

        draft.capture_naming.mode = CaptureNameMode::Custom;
        draft.capture_naming.custom_name = " ".to_owned();
        assert_eq!(sample(&draft), None);
    }
}
