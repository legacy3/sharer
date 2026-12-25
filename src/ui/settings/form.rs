//! What a frame is drawn from, and what the rows of every section share.

use std::rc::Rc;

use gpui_kit::{
    App, Div, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Rems, RenderOnce,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Toggled,
    Window,
    base::A11yDisabledExt as _,
    component::{h_flex, v_flex},
    prelude::FluentBuilder as _,
    px,
};
use sharer::config::{AppConfig, SettingsMode};

use super::{
    inputs::{Read, Write},
    scroller::Scroller,
    unfold::Opening,
};
use crate::{
    app::{
        command_line::command,
        desktop::Desktop,
        shell,
        state::{Abilities, SettingsState, ShortcutSlot, UpdateState, Work},
    },
    ui::{
        assets::Lucide,
        changes::Setting,
        hosts::Connection,
        theme::{Palette as _, TypeRoles as _, layout},
        widgets::{
            Named,
            actions::icon,
            picker::{Choices, Picker},
            setting::{Control, SettingRow},
            spoken::text,
            switch::switch,
        },
        words,
    },
};

/// Everything of the controller that the page shows.
///
/// The page takes a new one only when something in it has changed.
/// The progress of an upload, for example, is none of its business.
pub(super) struct Snapshot {
    pub settings: SettingsState,
    pub saved: AppConfig,
    /// When something can be changed again, as the end of a sentence.
    pub busy: Option<&'static str>,
    pub is_proxy_forced: bool,
    pub has_tray: bool,
    pub abilities: Abilities,
    /// What starting at login leads to.
    pub login: SharedString,
    /// What the desktop can run instead of a shortcut that `ShareR` never hears.
    pub commands: Vec<(ShortcutSlot, SharedString)>,
    pub update: UpdateState,
}

/// What the rows are built from. It goes through all sections of the page.
pub(super) struct Form {
    pub now: Rc<Snapshot>,
    /// How much of "Show all options" is there.
    pub all: Opening,
    pub is_narrow: bool,
    pub scroller: Scroller,
}

/// Everything that a setting can be, and where it is kept.
#[derive(Clone, Copy)]
pub(super) struct OneOf<T, const N: usize>
where
    T: 'static,
{
    /// The values with their names.
    pub options: &'static [(T, &'static str); N],
    pub read: Read<T>,
    pub write: Write<T>,
}

/// What stands in place of a switch that nobody can turn.
#[derive(Clone, Copy, Debug)]
pub(super) enum Lock {
    AlwaysOn,
    NotAvailable,
}

impl Snapshot {
    pub(super) fn new(desktop: &Desktop) -> Self {
        let state = &desktop.state;

        Self {
            settings: state.settings.clone(),
            saved: desktop.config().clone(),
            busy: until(&state.work),
            is_proxy_forced: desktop.proxy_is_forced(),
            has_tray: state.tray_available,
            abilities: state.abilities,
            login: words::start_at_login(state),
            commands: commands(state.abilities),
            update: state.update.clone(),
        }
    }

    /// Whether another one would say the same.
    pub(super) fn is_of(&self, desktop: &Desktop) -> bool {
        let state = &desktop.state;

        self.settings == state.settings
            && self.saved == *desktop.config()
            && self.busy == until(&state.work)
            && self.is_proxy_forced == desktop.proxy_is_forced()
            && self.has_tray == state.tray_available
            && self.abilities == state.abilities
            && self.login == words::start_at_login(state)
            && self.update == state.update
    }

    /// Whether every option is shown and not only the common ones.
    pub(super) fn is_advanced(&self) -> bool {
        self.saved.settings_mode == SettingsMode::Advanced
    }
}

/// The commands of everything that this desktop can do.
fn commands(abilities: Abilities) -> Vec<(ShortcutSlot, SharedString)> {
    if abilities.hears_shortcuts {
        return Vec::new();
    }

    ShortcutSlot::ALL
        .into_iter()
        .filter(|slot| abilities.records || *slot != ShortcutSlot::Recording)
        .map(|slot| (slot, words::safe(&command(slot))))
        .collect()
}

impl Form {
    pub(super) fn draft(&self) -> &AppConfig {
        &self.now.settings.draft
    }

    /// What the drafted host was told so far.
    pub(super) fn connection(&self) -> Connection<'_> {
        Connection::of(self.draft())
    }

    /// Why something that needs an idle `ShareR` has to wait.
    ///
    /// `what` is a sentence without its end, for example "You can save".
    pub(super) fn wait(&self, what: &str) -> Option<SharedString> {
        self.now.busy.map(|until| format!("{what} {until}").into())
    }

    pub(super) fn is_changed(&self, setting: Setting) -> bool {
        setting.is_changed(self.draft(), &self.now.saved)
    }

    /// A setting with its name, and its mark while saving would change it.
    ///
    /// If something unfolds below it, both together go into [`Scroller::place`].
    pub(super) fn row(&self, setting: Setting, control: impl Control + 'static) -> SettingRow {
        let scroller = (!setting.unfolds()).then_some(&self.scroller);

        SettingRow::new(setting.label(), control)
            .changed(self.is_changed(setting))
            .behind(scroller.and_then(|scroller| scroller.watch(setting)))
    }

    /// A setting that is one of a few values. A menu offers them.
    pub(super) fn picker<T, const N: usize>(
        &self,
        setting: Setting,
        width: Rems,
        values: OneOf<T, N>,
    ) -> SettingRow
    where
        T: Copy + PartialEq + 'static,
    {
        let OneOf {
            options,
            read,
            write,
        } = values;
        let current = read(self.draft());
        let choices = Choices {
            id: setting.id().into(),
            name: setting.label().into(),
            width,
            options: options.iter().map(|(_, words)| *words).collect(),
            chosen: options.iter().position(|(value, _)| *value == current),
        };
        let choose = move |place: usize, _: &mut Window, cx: &mut App| {
            if let Some((value, _)) = options.get(place) {
                edit(cx, |draft| write(draft, *value));
            }
        };

        self.row(setting, Picker::new(choices, choose))
    }

    /// The same for yes or no. The whole row can be pressed.
    pub(super) fn switch(
        &self,
        setting: Setting,
        is_on: bool,
        write: fn(&mut AppConfig, bool),
    ) -> SettingRow {
        let control = switch(setting.id(), setting.label(), is_on, move |is_on, _, cx| {
            edit(cx, |draft| write(draft, is_on));
        });

        self.row(setting, control)
            .on_press(move |_, cx| edit(cx, |draft| write(draft, !is_on)))
    }

    /// The same where something else decides about it.
    ///
    /// A switch that is on and faded looks like one that is off, so words say it.
    pub(super) fn locked(&self, setting: Setting, lock: Lock) -> SettingRow {
        let control = Locked {
            setting,
            lock,
            about: None,
        };

        self.row(setting, control)
    }
}

/// Stands where the switch of a setting would be.
#[derive(IntoElement)]
struct Locked {
    setting: Setting,
    lock: Lock,
    about: Option<SharedString>,
}

impl Control for Locked {
    fn described(mut self, about: SharedString) -> Self {
        self.about = Some(about);
        self
    }
}

impl RenderOnce for Locked {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (state, words) = match self.lock {
            Lock::AlwaysOn => (Toggled::True, "Always on"),
            Lock::NotAvailable => (Toggled::False, "Not available"),
        };

        let face = h_flex()
            .gap(px(6.))
            .t_body()
            .text_color(cx.tk().ink_2)
            .child(icon(Lucide::Lock).size(px(14.)))
            .child(words);

        face.id(self.setting.id())
            .test_support()
            .role(Role::Switch)
            .aria_label(self.setting.label())
            .aria_toggled(state)
            .when_some(self.about, Named::aria_description)
            .a11y_disabled(true)
    }
}

/// When the work of this moment is over.
const fn until(work: &Work) -> Option<&'static str> {
    match work {
        Work::Idle => None,

        Work::ReadingClipboard | Work::Uploading(_) => Some("when the upload is finished"),

        Work::Recording(_) => Some("when the recording is stopped"),

        Work::EncoderSetup => Some("when FFmpeg is set up"),

        Work::Selecting(_) | Work::CapturingScreen | Work::Saving | Work::Encoding => {
            Some("when this capture is finished")
        }
    }
}

/// Change the draft. Nothing is saved by it.
pub(super) fn edit(cx: &mut App, change: impl FnOnce(&mut AppConfig)) {
    shell::act(cx, |desktop| desktop.edit_settings(change));
}

/// The last row adds room of its own. So 40 pixels lie above the next heading.
pub(super) const BETWEEN_GROUPS: Pixels = px(31.);

/// The column of a section. The space between its groups is larger than within them.
pub(super) fn groups() -> Div {
    v_flex()
        .items_stretch()
        .w_full()
        .max_w(layout::FORM)
        .mx_auto()
        .gap(BETWEEN_GROUPS)
}

/// An explanation that belongs to a whole group.
pub(super) fn hint(words: impl Into<SharedString>, cx: &App) -> Named {
    text(words).t_small().text_color(cx.tk().ink_2)
}
