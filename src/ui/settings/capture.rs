//! Capture: where new captures go, how screenshots are saved, and how recordings are made.

use gpui_kit::{
    AnyElement, App, Context, Div, IntoElement, ParentElement as _, SharedString, Styled as _,
    Window,
    component::{Disableable as _, button::Button, h_flex, input::NumberInput, v_flex},
    div, px, rems,
};
use sharer::config::AppConfig;

use super::{
    SettingsPage, checks,
    form::{Form, Lock, edit, groups, hint},
    illustration::Illustration,
    pictures as drawings,
    presets::{common, presets},
    unfold::{Alternatives, Steady, lasting, unfold},
};
use crate::{
    app::{desktop::Desktop, region::NO_RECORDING, shell, state::Tone},
    ui::{
        changes::Setting,
        lifetime::time_in_words,
        options::{FORMATS, QUALITIES, RESOLUTIONS, word_of},
        theme::{Palette as _, TypeRoles as _},
        widgets::{
            actions::plate,
            field::Field,
            in_view::shown_as_a_whole,
            note::Note,
            segments::segments,
            setting::{SettingRow, setting_group},
        },
        words::{self, COMPUTER},
    },
};

const FRAME_RATES: [(u32, &str); 3] = [(15, "15 fps"), (30, "30 fps"), (60, "60 fps")];
/// The limit is counted in the larger unit, but hardly anybody calls it so.
const LARGEST: [(u32, &str); 3] = [(1, "1 GB"), (2, "2 GB"), (3, "3 GB")];

impl SettingsPage {
    pub(super) fn capture(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        groups()
            .child(self.new_captures(form, window, cx))
            .child(screenshots(form, window, cx))
            .child(self.recordings(form, window, cx))
    }

    fn new_captures(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let behavior = &form.draft().behavior;
        let (is_uploaded, is_saved) = (behavior.auto_upload_captures, behavior.save_captures);
        let upload = form
            .switch(Setting::UploadCaptures, is_uploaded, |draft, is_on| {
                draft.behavior.auto_upload_captures = is_on;
                // Otherwise the capture would be nowhere.
                draft.behavior.save_captures |= !is_on;
            })
            .help("Every new capture gets a public link right away.")
            .first();
        let has_nowhere_to_go = !is_uploaded && !is_saved;
        let save = if is_uploaded || has_nowhere_to_go {
            form.switch(Setting::SaveCaptures, is_saved, |draft, is_on| {
                draft.behavior.save_captures = is_on;
            })
            .help("Keeps a local copy, even after the link expires.")
            .error(has_nowhere_to_go.then_some("Choose at least one place for new captures"))
        } else {
            form.locked(Setting::SaveCaptures, Lock::AlwaysOn)
                .help("Required while captures are not uploaded.")
        };

        setting_group("new-captures-title", "New captures")
            .child(upload)
            .child(save)
            .child(places(form, window, cx))
            .child(self.folder(form, cx))
            .children(missing_host(form, window, cx))
    }

    fn folder(&self, form: &Form, cx: &App) -> Div {
        let setting = Setting::Folder;
        let is_used = form.draft().behavior.save_captures;
        let mistake = checks::mistake_in_folder(form.draft(), &form.now.saved)
            .filter(|_| self.inputs.folder.is_checked)
            .or_else(|| checks::refused_folder(&form.now.settings));
        let choose = plate("choose-folder", "Change\u{2026}", cx)
            .accessibility_label("Change capture folder")
            .disabled(!is_used)
            .on_click(|_, _, cx| shell::act(cx, Desktop::choose_capture_folder));
        let open = plate("open-folder", "Open folder", cx)
            .disabled(!is_used)
            .on_click(|_, _, cx| shell::act(cx, Desktop::open_capture_folder));
        let field = Field::text(setting.label(), &self.inputs.folder.state, |input| {
            input.id(setting.id()).disabled(!is_used)
        })
        .beside(choose)
        .beside(open)
        .help("ShareR creates a subfolder for every month.")
        .error(mistake)
        .changed(form.is_changed(setting));

        div().pt(px(10.)).child(form.scroller.place(setting, field))
    }

    fn recordings(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let draft = form.draft();
        let format = segments(
            Setting::Format.id(),
            Setting::Format.label(),
            FORMATS.map(|(_, words)| words),
            FORMATS
                .iter()
                .position(|(format, _)| *format == draft.recording_format),
            |index, _, cx| {
                if let Some((format, _)) = FORMATS.get(index) {
                    edit(cx, |draft| draft.recording_format = *format);
                }
            },
        );
        let words = if checks::needs_ffmpeg(draft) {
            "Smaller files without sound. Needs FFmpeg, which ShareR can download for you."
        } else {
            "Plays in every browser, without sound. Nothing to install."
        };
        let format = form.row(Setting::Format, format).help(words).first();

        setting_group("recordings-title", "Recordings")
            .children((!form.now.abilities.records).then(|| hint(format!("{NO_RECORDING}."), cx)))
            .child(Steady::new("format-row", words, format))
            .child(self.frame_rate(form, window, cx))
            .child(pointer(form))
            .child(self.limits(form, cx))
            .children(refused_recordings(draft, window, cx))
    }

    fn frame_rate(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let setting = Setting::FrameRate;
        let rate = form.draft().recording_fps;
        let common = common(FRAME_RATES, rate, self.inputs.has_own_rate);
        let page = cx.weak_entity();
        let segments = presets(setting, FRAME_RATES, common, move |rate, window, cx| {
            // The page is there as long as its segments are.
            let _ = page.update(cx, |page, cx| page.choose_rate(rate, window, cx));
        });
        let row = form
            .row(setting, segments)
            .help("Higher rates look smoother but make larger files.");
        let exact = unfold("exact-rate", common.is_none(), window, cx, |_, cx| {
            let number = NumberInput::new(&self.inputs.frame_rate.state)
                .accessibility_label("Frame rate, 1 to 60")
                .suffix(unit("fps", cx))
                .bg(cx.tk().well);
            // The input of the kit grows and shrinks, whatever width it is given.
            let number = h_flex().flex_none().w(rems(9.)).child(number);

            SettingRow::new("Custom frame rate", number)
                .help("Up to 60 fps.")
                .first()
        });

        let area = v_flex().items_stretch().w_full().child(row).children(exact);

        form.scroller.place(setting, area)
    }

    fn choose_rate(&mut self, rate: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.inputs.has_own_rate = rate.is_none();
        cx.notify();

        if let Some(rate) = rate {
            edit(cx, |draft| draft.recording_fps = rate);
        } else {
            let state = self.inputs.frame_rate.state.clone();

            self.unfolded(Setting::FrameRate, cx);
            super::type_after_click(&state, window, cx);
        }
    }

    /// Either the way to the limits, or their controls.
    fn limits(&self, form: &Form, cx: &mut Context<Self>) -> Alternatives {
        let draft = form.draft();
        let in_short = || {
            SettingRow::new(
                "Limits",
                more("change-limits", "limits", Setting::LongestRecording, cx),
            )
            .help(limits(draft))
            .changed(
                form.is_changed(Setting::LongestRecording)
                    || form.is_changed(Setting::LargestRecording),
            )
        };
        let in_full = || {
            let longest = self
                .inputs
                .longest_recording
                .controls("Maximum length, up to one hour", cx);
            let largest = segments(
                Setting::LargestRecording.id(),
                Setting::LargestRecording.label(),
                LARGEST.map(|(_, words)| words),
                LARGEST
                    .iter()
                    .position(|(size, _)| *size == draft.recording_max_gib),
                |index, _, cx| {
                    if let Some((size, _)) = LARGEST.get(index) {
                        edit(cx, |draft| draft.recording_max_gib = *size);
                    }
                },
            );

            v_flex()
                .items_stretch()
                .child(
                    form.row(Setting::LongestRecording, longest)
                        .help("Up to one hour."),
                )
                .child(
                    form.row(Setting::LargestRecording, largest)
                        .help("The recording stops at whichever limit comes first."),
                )
        };

        Alternatives::new("limits", form.all)
            .short(in_short)
            .full(in_full)
    }
}

/// The pointer shows others what somebody does. Not every recording is about that.
fn pointer(form: &Form) -> SettingRow {
    form.switch(
        Setting::RecordPointer,
        form.draft().behavior.record_pointer,
        |draft, is_on| draft.behavior.record_pointer = is_on,
    )
    .help("Viewers see where you point and click.")
}

/// Uploads are on, but the host still has to be told something.
fn missing_host(
    form: &Form,
    window: &mut Window,
    cx: &mut Context<SettingsPage>,
) -> Option<impl IntoElement + use<>> {
    let problem = form
        .connection()
        .problem()
        .filter(|_| form.draft().behavior.auto_upload_captures);
    let is_missing = problem.is_some();
    let setting = problem
        .as_ref()
        .and_then(|problem| problem.field)
        .map_or(Setting::Host, Setting::Connection);
    let words = problem.map(|problem| format!("{}.", problem.words).into());
    let words = lasting::<SharedString>("missing-host-words", words, window, cx);
    let action = plate("complete-host", "Set up host", cx).on_click(cx.listener(
        move |page, _, window, cx| {
            page.lead_to(setting, window, cx);
        },
    ));

    unfold("missing-host", is_missing, window, cx, |_, _| {
        shown_as_a_whole(div())
            .relative()
            .pt(px(14.))
            .pb(px(2.))
            .child(
                Note::new("host-is-missing", Tone::Caution, "Uploads need a host")
                    .detail(words)
                    .action(action),
            )
    })
}

/// Where a new capture goes, and how long it stays there.
fn places(form: &Form, window: &mut Window, cx: &mut App) -> Illustration {
    let draft = form.draft();
    let connection = form.connection();
    let is_saved = draft.behavior.save_captures;
    let is_wanted = draft.behavior.auto_upload_captures;
    let is_uploaded = is_wanted && connection.problem().is_none();
    let host = match words::host(draft) {
        host if host == words::OWN_SERVER => "Your server".into(),
        host => host,
    };
    let destinations = drawings::Destinations {
        is_saved,
        is_uploaded,
        host: host.clone(),
    };
    let picture = drawings::places(destinations, window, cx);

    Illustration::new("places", picture)
        .showing(if is_uploaded {
            format!("New captures are uploaded to {host}")
        } else {
            "New captures are not uploaded".to_owned()
        })
        .fact(
            format!("On this {COMPUTER}"),
            if is_saved {
                "Until you delete it"
            } else {
                "Only if the upload fails"
            },
        )
        .fact(
            "Public link",
            if is_uploaded {
                connection.link_time(draft.uploader_kind).words
            } else if is_wanted {
                "Not yet".into()
            } else {
                "None".into()
            },
        )
}

/// Imgur, for example, only takes pictures.
fn refused_recordings(
    draft: &AppConfig,
    window: &mut Window,
    cx: &mut App,
) -> Option<impl IntoElement + use<>> {
    let is_refused = draft.behavior.auto_upload_captures && checks::host_refuses_recordings(draft);
    let words = is_refused.then(|| {
        let host = draft.uploader_kind.name();

        format!("{host} does not accept recordings").into()
    });
    let words = lasting::<SharedString>("recordings-refused-words", words, window, cx);

    unfold("refused-recordings", is_refused, window, cx, |_, _| {
        div().pt(px(12.)).pb(px(2.)).child(
            Note::new("recordings-refused", Tone::Caution, words)
                .detail("They are not uploaded until you choose another host."),
        )
    })
}

fn screenshots(form: &Form, window: &mut Window, cx: &mut Context<SettingsPage>) -> Div {
    let behavior = &form.draft().behavior;
    let is_replaced = behavior.auto_upload_captures && behavior.copy_link_after_upload;
    let use_of_copy = if is_replaced {
        "Ready to paste right away. After the upload, the link takes its place."
    } else {
        "Ready to paste right after the capture."
    };
    let copy = form
        .switch(
            Setting::CopyImage,
            behavior.copy_image_after_capture,
            |draft, is_on| draft.behavior.copy_image_after_capture = is_on,
        )
        .help(use_of_copy)
        .first();
    let group = setting_group("pictures-title", "Screenshots")
        .child(Steady::new("copy-image-row", use_of_copy, copy))
        // Only Windows gives captures with the full brightness of a display.
        .children(cfg!(windows).then(|| standard_color(form)));

    if cfg!(target_os = "macos") {
        let quality = quality(form, window, cx);
        let in_full = || {
            v_flex()
                .items_stretch()
                .child(retina(form))
                .children(quality)
        };

        let retina = Alternatives::new("retina", form.all)
            .short(|| retina_in_short(form, cx))
            .full(in_full);

        group.child(retina)
    } else {
        group
    }
}

fn standard_color(form: &Form) -> impl IntoElement + use<> {
    let is_on = form.draft().behavior.force_sdr_captures;
    let words = if is_on {
        "They look the same in every app."
    } else {
        "Chrome and Edge show their full brightness. Other apps may show a standard version."
    };
    let color = form
        .switch(Setting::StandardColor, is_on, |draft, is_on| {
            draft.behavior.force_sdr_captures = is_on;
        })
        .help(words);

    Steady::new("convert-hdr-row", words, color)
}

/// Leads to a control that is somewhere else, or only there with all options.
///
/// Every such button looks the same, so only `what` tells them apart for a screen reader.
pub(super) fn more(
    id: &'static str,
    what: &str,
    setting: Setting,
    cx: &Context<SettingsPage>,
) -> Button {
    let button = plate(id, "Change\u{2026}", cx).accessibility_label(format!("Change {what}"));

    button.on_click(cx.listener(move |page, _, window, cx| {
        page.lead_to(setting, window, cx);
    }))
}

/// What the smaller pictures of Retina displays are set to, while its controls are hidden.
fn retina_in_short(form: &Form, cx: &Context<SettingsPage>) -> SettingRow {
    let behavior = &form.draft().behavior;
    let size = word_of(&RESOLUTIONS, &behavior.capture_resolution);
    let words = if checks::is_resized(form.draft()) {
        format!("{size}, {}", word_of(&QUALITIES, &behavior.resize_quality))
    } else {
        size.to_owned()
    };

    SettingRow::new(
        Setting::Resolution.label(),
        more("change-resolution", "resolution", Setting::Resolution, cx),
    )
    .help(words)
    .changed(form.is_changed(Setting::Resolution) || form.is_changed(Setting::ResizeQuality))
}

fn retina(form: &Form) -> SettingRow {
    let size = segments(
        Setting::Resolution.id(),
        Setting::Resolution.label(),
        RESOLUTIONS.map(|(_, words)| words),
        RESOLUTIONS
            .iter()
            .position(|(size, _)| *size == form.draft().behavior.capture_resolution),
        |index, _, cx| {
            if let Some((size, _)) = RESOLUTIONS.get(index) {
                edit(cx, |draft| draft.behavior.capture_resolution = *size);
            }
        },
    );

    form.row(Setting::Resolution, size)
        .help("Size on screen makes smaller files.")
}

/// Only a picture that is made smaller has a quality.
fn quality(form: &Form, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let is_resized = checks::is_resized(form.draft());
    let row = unfold("resize-quality-row", is_resized, window, cx, |_, _| {
        let quality = segments(
            Setting::ResizeQuality.id(),
            Setting::ResizeQuality.label(),
            QUALITIES.map(|(_, words)| words),
            QUALITIES
                .iter()
                .position(|(quality, _)| *quality == form.draft().behavior.resize_quality),
            |index, _, cx| {
                if let Some((quality, _)) = QUALITIES.get(index) {
                    edit(cx, |draft| draft.behavior.resize_quality = *quality);
                }
            },
        );

        form.row(Setting::ResizeQuality, quality)
            .help("Sharp keeps text crisp. Fast finishes sooner.")
    })?;

    Some(row.into_any_element())
}

/// The unit behind a number that is typed.
fn unit(words: &'static str, cx: &App) -> Div {
    div()
        .t_small()
        .text_color(cx.tk().ink_2)
        .pr(px(4.))
        .child(words)
}

/// "5 minutes or 2 GB", whichever comes first.
fn limits(draft: &AppConfig) -> String {
    let time = time_in_words(draft.recording_max_seconds);

    format!("{time} or {} GB", draft.recording_max_gib)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_written_in_the_unit_that_fits() {
        let mut draft = AppConfig::default();

        assert_eq!(limits(&draft), "5 minutes or 2 GB");

        draft.recording_max_seconds = 90;
        draft.recording_max_gib = 1;
        assert_eq!(limits(&draft), "1 min 30 s or 1 GB");
    }
}
