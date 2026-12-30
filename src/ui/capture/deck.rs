//! The key deck: captures on the left, uploads beside them.

use gpui_kit::{
    App, Context, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, TestSupportExt as _, Window, component::h_flex, px,
};

use super::{CapturePage, View};
use crate::{
    app::{
        desktop::Desktop,
        region::NO_RECORDING,
        shell,
        state::{DeadShortcut, SettingsSection, ShortcutSlot},
    },
    ui::{
        assets::Lucide,
        lifetime::Promise,
        theme::{Palette as _, layout},
        widgets::{
            bench::Aim,
            keys::{Key, KeyFace, KeyRole},
            place::Place,
            reach,
            verbs::job_refusal,
        },
        words,
    },
};

const CHOOSE_HOST: &str = "Choose a host first";

/// Focus of the keys that show on the bench what they would take.
#[derive(Debug)]
pub(super) struct DeckKeys {
    region: FocusHandle,
    screen: FocusHandle,
    recording: FocusHandle,
}

impl DeckKeys {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            region: cx.focus_handle(),
            screen: cx.focus_handle(),
            recording: cx.focus_handle(),
        }
    }

    /// What the key with the keyboard focus would take.
    pub(super) fn aim(&self, window: &Window) -> Option<Aim> {
        if !window.last_input_was_keyboard() {
            None
        } else if self.screen.is_focused(window) {
            Some(Aim::Screen)
        } else if self.region.is_focused(window) || self.recording.is_focused(window) {
            Some(Aim::Region)
        } else {
            None
        }
    }
}

/// What the keys share in one frame.
struct Deck {
    is_compact: bool,
    view: View,
    is_recording: bool,
    capture_refusal: Option<SharedString>,
    recording_refusal: Option<SharedString>,
    upload_refusal: Option<SharedString>,
    /// Uploads lead to the settings while no host is complete.
    has_host: bool,
    /// What an upload leads to.
    consequence: SharedString,
    shortcuts: [SharedString; 4],
}

impl Deck {
    fn new(desktop: &Desktop, is_compact: bool) -> Self {
        let state = &desktop.state;
        let config = desktop.config();
        let has_host = state.settings.uploader_ready;
        let consequence = if has_host {
            Promise::of(config).consequence(&words::host(config))
        } else {
            CHOOSE_HOST.into()
        };
        let dead = &state.settings.dead_shortcuts;
        let shortcut = |slot| {
            if !state.abilities.hears_shortcuts {
                return SharedString::default();
            }

            // The keys stay readable, because they are what has to change.
            words::saved_shortcut(config, slot).map_or_else(
                || "No shortcut".into(),
                |keys| match dead.get(&slot) {
                    None => keys,

                    Some(DeadShortcut::Taken | DeadShortcut::TakenByWindows) => {
                        format!("{keys} is taken").into()
                    }

                    Some(_) => format!("{keys} is not active").into(),
                },
            )
        };

        Self {
            is_compact,
            view: View::of(state),
            is_recording: state.work.is_recording(),
            capture_refusal: capture_refusal(desktop),
            recording_refusal: recording_refusal(desktop),
            upload_refusal: job_refusal(state),
            has_host,
            consequence,
            shortcuts: [
                shortcut(ShortcutSlot::Region),
                shortcut(ShortcutSlot::Screen),
                shortcut(ShortcutSlot::Recording),
                shortcut(ShortcutSlot::Clipboard),
            ],
        }
    }

    /// Let the keys stand as if nothing was in their way.
    fn stand_up(&mut self) {
        self.capture_refusal = None;
        self.recording_refusal = None;
        self.upload_refusal = None;
    }

    fn region(&self) -> Key {
        let is_main = self.view == View::Idle && self.capture_refusal.is_none();
        let [keys, ..] = &self.shortcuts;
        let face = KeyFace {
            id: "capture-region",
            label: "Capture region".into(),
            second: keys.clone(),
            icon: Lucide::Crop,
            place: Place::Here,
        };

        Key::new(face, |_, cx| shell::act(cx, Desktop::capture_region))
            .role(if is_main {
                KeyRole::Main
            } else {
                KeyRole::Normal
            })
            .compact(self.is_compact)
            .refuse(self.capture_refusal.clone())
    }

    fn screen(&self) -> Key {
        let [_, keys, ..] = &self.shortcuts;
        let face = KeyFace {
            id: "capture-screen",
            label: "Full screen".into(),
            second: keys.clone(),
            icon: Lucide::Monitor,
            place: Place::Here,
        };

        Key::new(face, |_, cx| shell::act(cx, Desktop::capture_screen))
            .compact(self.is_compact)
            .refuse(self.capture_refusal.clone())
    }

    fn recording(&self) -> Key {
        let [_, _, keys, _] = &self.shortcuts;
        let (label, icon, role) = if self.is_recording {
            ("Stop recording", Lucide::CircleStop, KeyRole::Live)
        } else {
            ("Record region", Lucide::Video, KeyRole::Normal)
        };
        let face = KeyFace {
            id: "record-region",
            label: label.into(),
            second: keys.clone(),
            icon,
            place: Place::Here,
        };
        let refusal = self
            .recording_refusal
            .clone()
            .filter(|_| !self.is_recording);

        Key::new(face, |_, cx| shell::act(cx, Desktop::toggle_recording))
            .role(role)
            .compact(self.is_compact)
            .refuse(refusal)
    }

    fn clipboard(&self) -> Key {
        let face = KeyFace {
            id: "upload-clipboard",
            label: "Upload clipboard".into(),
            second: self.consequence.clone(),
            icon: Lucide::ClipboardPaste,
            place: Place::Public,
        };

        self.upload(face, Desktop::upload_clipboard)
    }

    fn file(&self) -> Key {
        let face = KeyFace {
            id: "upload-file",
            label: "Upload file\u{2026}".into(),
            second: self.consequence.clone(),
            icon: Lucide::FileUp,
            place: Place::Public,
        };

        self.upload(face, Desktop::choose_file)
    }

    fn upload(&self, face: KeyFace, start: fn(&mut Desktop)) -> Key {
        let has_host = self.has_host;

        Key::new(face, move |_, cx| {
            shell::act(cx, |desktop| {
                if has_host {
                    start(desktop);
                } else {
                    desktop.show_settings(SettingsSection::Upload);
                }
            });
        })
        .compact(self.is_compact)
        .wide()
        .refuse(self.upload_refusal.clone())
    }
}

impl CapturePage {
    pub(super) fn deck(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tk();
        let is_compact = layout::is_compact(window);
        let mut deck = Deck::new(self.desktop.read(cx), is_compact);

        // They would only lie down for a moment.
        if self.restraint.holds(cx) {
            deck.stand_up();
        }

        let gap = px(if is_compact { 6. } else { 8. });
        let between = px(if is_compact { 16. } else { 24. });
        let hover = |aim: Aim| {
            cx.listener(move |page: &mut Self, is_inside: &bool, _, cx| {
                page.hovered = is_inside.then_some(aim);
                cx.notify();
            })
        };
        let (region, screen, recording) =
            (hover(Aim::Region), hover(Aim::Screen), hover(Aim::Region));
        // Their words are short and always the same, so only the uploads give way to a lack of room.
        let captures = reach::beside(h_flex())
            .flex_none()
            .gap(gap)
            .child(
                deck.region()
                    .track_focus(&self.keys.region)
                    .on_hover(move |is_inside, window, cx| region(&is_inside, window, cx)),
            )
            .child(
                deck.screen()
                    .track_focus(&self.keys.screen)
                    .on_hover(move |is_inside, window, cx| screen(&is_inside, window, cx)),
            )
            .child(
                deck.recording()
                    .track_focus(&self.keys.recording)
                    .on_hover(move |is_inside, window, cx| recording(&is_inside, window, cx)),
            );
        let uploads = reach::beside(h_flex())
            .min_w_0()
            .gap(gap)
            .child(deck.clipboard())
            .child(deck.file());

        h_flex()
            .id("deck")
            .test_support()
            .flex_none()
            .w_full()
            .h(layout::deck_height(window))
            .px(layout::EDGE)
            .gap(between)
            .border_t_1()
            .border_color(t.hairline)
            .child(reach::bar())
            .children([captures, uploads])
    }
}

/// The same for a recording, which not every desktop allows.
fn recording_refusal(desktop: &Desktop) -> Option<SharedString> {
    if desktop.state.abilities.records {
        capture_refusal(desktop)
    } else {
        Some(NO_RECORDING.into())
    }
}

/// Why nothing can be captured right now.
pub(super) fn capture_refusal(desktop: &Desktop) -> Option<SharedString> {
    job_refusal(&desktop.state).or_else(|| missing_destination(desktop))
}

/// What has to be chosen before a new capture has a place.
pub(super) fn missing_destination(desktop: &Desktop) -> Option<SharedString> {
    let behavior = &desktop.config().behavior;

    if behavior.auto_upload_captures {
        (!desktop.state.settings.uploader_ready)
            .then(|| "Choose a host, or keep new captures here".into())
    } else {
        (!behavior.save_captures).then(|| "Choose where captures go first".into())
    }
}
