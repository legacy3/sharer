//! The list of the sections, with the switch for all options at its foot.

use gpui_kit::{
    App, Context, Div, InteractiveElement as _, IntoElement, KeyDownEvent, Orientation,
    ParentElement as _, Pixels, Role, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
    component::{ThemeStyled as _, h_flex, v_flex},
    div,
    prelude::FluentBuilder as _,
    px,
};
use sharer::{config::SettingsMode, upload::UploaderKind};

use super::{SettingsPage, form::Form};
use crate::{
    app::{shell, state::SettingsSection},
    ui::{
        changes::{ALL_OPTIONS, Setting},
        hosts::HostField,
        motion,
        number::float,
        theme::{Palette as _, TypeRoles as _, layout, radius},
        widgets::{Named, focus::is_ringed, radio, switch::switch},
    },
};

/// Every section with the id and the name of its entry.
pub(super) const SECTIONS: [(SettingsSection, &str, &str); 4] = [
    (SettingsSection::General, "settings-general", "General"),
    (SettingsSection::Capture, "settings-capture", "Capture"),
    (SettingsSection::Upload, "settings-upload", "Upload"),
    (SettingsSection::Privacy, "settings-privacy", "Privacy"),
];

const ENTRY: Pixels = px(34.);

pub(super) fn index(section: SettingsSection) -> usize {
    SECTIONS
        .iter()
        .position(|(other, ..)| *other == section)
        .unwrap_or_default()
}

pub(super) fn name(section: SettingsSection) -> &'static str {
    SECTIONS[index(section)].2
}

/// Whether "Show all options" changes anything in a section.
const fn has_more_options(section: SettingsSection) -> bool {
    matches!(section, SettingsSection::Capture | SettingsSection::Upload)
}

impl SettingsPage {
    pub(super) fn sections(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = cx.tk();
        let current = index(form.now.settings.section);
        let top = motion::glide(
            "settings-section",
            cx.grown(ENTRY) * float(current),
            window,
            cx,
        );
        let mark = div()
            .absolute()
            .top(top)
            .left_0()
            .w_full()
            .h(cx.grown(ENTRY))
            .rounded(radius::CONTROL)
            .bg(t.wash_strong);
        let entries = SECTIONS
            .iter()
            .enumerate()
            .map(|(place, _)| self.entry(place, place == current, window, cx))
            .collect::<Vec<_>>();
        let list = v_flex()
            .id("settings-sections")
            .test_support()
            .role(Role::TabList)
            .aria_label("Settings sections")
            .aria_orientation(Orientation::Vertical)
            .aria_size_of_set(SECTIONS.len())
            .relative()
            .items_stretch()
            .child(mark)
            .children(entries)
            .on_key_down(cx.listener(Self::walk));
        let width = if layout::is_compact(window) {
            layout::grown(px(170.), window)
        } else {
            layout::grown(px(192.), window)
        };

        v_flex()
            .flex_none()
            .w(width)
            .items_stretch()
            .justify_between()
            .p(px(8.))
            .border_r_1()
            .border_color(t.hairline)
            .child(list)
            .children(all_options(form, window, cx))
    }

    fn entry(&self, place: usize, is_current: bool, window: &Window, cx: &App) -> Named {
        let t = cx.tk();
        let (section, id, name) = SECTIONS[place];
        // A handle brings its own place in the order of Tab, whatever the element says.
        let focus = self.entries[place]
            .clone()
            .tab_index(0)
            .tab_stop(is_current);

        let entry = h_flex()
            .id(id)
            .test_support()
            .track_focus(&focus)
            .role(Role::Tab)
            .aria_label(name)
            .aria_selected(is_current)
            .aria_position_in_set(place)
            .on_click(move |_, _, cx| open(section, cx));

        entry
            .h(cx.grown(ENTRY))
            // The text stands on the outer margin of the page.
            .px(px(8.))
            .rounded(radius::CONTROL)
            .when(is_ringed(&focus, window), |entry| {
                entry.focus_ring_style(window, cx)
            })
            .t_row()
            .text_color(if is_current { t.ink } else { t.ink_2 })
            // The mark behind the current entry already says more than a hover would.
            .when(!is_current, |entry| {
                entry.hover(move |entry| entry.bg(t.wash))
            })
            .child(name)
    }

    /// The arrow keys go through the list, as in every list of tabs.
    fn walk(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let current = index(self.desktop.read(cx).state.settings.section);
        let Some(next) = radio::step(&event.keystroke, Some(current), SECTIONS.len()) else {
            return;
        };

        self.entries[next].focus(window, cx);
        open(SECTIONS[next].0, cx);
        cx.stop_propagation();
    }

    /// The switch stands far away from what it changes, so the page goes there.
    fn show_all(&mut self, is_on: bool, cx: &mut Context<Self>) {
        let mode = if is_on {
            SettingsMode::Advanced
        } else {
            SettingsMode::Simple
        };

        shell::act(cx, |desktop| desktop.set_settings_mode(mode));

        if is_on && let Some(setting) = self.last_option() {
            self.unfolded(setting, cx);
        }
    }

    /// The lowest setting that "Show all options" brings, unless it is among the hosts.
    fn last_option(&self) -> Option<Setting> {
        let settings = &self.now.settings;

        match settings.section {
            SettingsSection::Capture => Some(Setting::LargestRecording),

            SettingsSection::Upload if settings.draft.uploader_kind == UploaderKind::Custom => {
                Some(Setting::Connection(HostField::HeaderValue))
            }

            _ => None,
        }
    }
}

fn open(section: SettingsSection, cx: &mut App) {
    shell::act(cx, |desktop| desktop.show_settings(section));
}

/// Remembered at once and no part of the draft.
///
/// It is only there where it changes something.
fn all_options(
    form: &Form,
    window: &mut Window,
    cx: &mut Context<SettingsPage>,
) -> Option<impl IntoElement + use<>> {
    let is_on = form.now.is_advanced();
    let share = if has_more_options(form.now.settings.section) {
        1.
    } else {
        0.
    };
    let share = motion::ease("all-options-there", share, motion::QUICK, window, cx);

    if share <= 0. {
        return None;
    }

    let page = cx.weak_entity();
    let line = h_flex()
        .id("all-options-line")
        .on_click(cx.listener(move |page, _, _, cx| page.show_all(!is_on, cx)))
        .opacity(share)
        .justify_between()
        .gap(px(8.))
        .pl(px(8.))
        .pr(px(4.))
        .h(cx.grown(ENTRY))
        .child(div().t_small().child(ALL_OPTIONS))
        .child(switch(
            "all-options",
            ALL_OPTIONS,
            is_on,
            move |is_on, _, cx| {
                // The page is there as long as its list is.
                let _ = page.update(cx, |page, cx| page.show_all(is_on, cx));
            },
        ));

    Some(line)
}
