//! Groups in which exactly one option is chosen, whatever their options look like.
//!
//! Tab reaches a group once, and the arrow keys choose another option at the same time.
//! The kit has such a group as well, but its options call themselves checked and selected.
//! A screen reader follows a selection, so it went on reading there after the focus had left.

use gpui_kit::{
    App, Div, ElementId, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    Keystroke, ParentElement as _, Pixels, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Toggled, Window, component::h_flex,
    prelude::FluentBuilder as _, px,
};

use super::{Named, actions::icon};
use crate::ui::{assets::Lucide, motion, theme::Palette as _};

/// Size of the circle, as in the radio buttons of the kit.
pub(crate) const MARK: Pixels = px(16.);

/// What an option is called, and whether it is the chosen one.
pub(crate) struct Choice {
    pub id: ElementId,
    pub label: SharedString,
    pub is_chosen: bool,
    /// Its place in the group, from zero. The group tells the screen reader how many there are.
    pub place: usize,
}

/// Make an element an option. `focus` is the handle that the view keeps for it.
///
/// `is_reached` is for the one option that Tab stops at.
/// `choose` is called for every press, also on the chosen option, and not by the arrow keys.
/// Those are for [`walk`].
pub(crate) fn option(
    element: Div,
    choice: Choice,
    focus: &FocusHandle,
    is_reached: bool,
    choose: impl Fn(&mut Window, &mut App) + 'static,
) -> Named {
    let focus = focus.clone().tab_index(0).tab_stop(is_reached);
    let state = if choice.is_chosen {
        Toggled::True
    } else {
        Toggled::False
    };

    element
        .id(choice.id)
        .test_support()
        .track_focus(&focus)
        .role(Role::RadioButton)
        .aria_label(choice.label)
        .aria_toggled(state)
        .aria_position_in_set(choice.place)
        // Enter chooses here. Only at the chosen option it means what it does around the group.
        .when(!choice.is_chosen, |option| option.on_key_down(claim_enter))
        // The second click of a double click was meant for whatever was there before.
        .on_click(move |event, window, cx| {
            if event.click_count() < 2 {
                choose(window, cx);
            }
        })
}

/// The option that Tab stops at.
///
/// It is the focused one, or else the chosen one, or else the first.
pub(crate) fn reached(focuses: &[FocusHandle], chosen: Option<usize>, window: &Window) -> usize {
    focused(focuses, window).or(chosen).unwrap_or_default()
}

/// Where an arrow key leads from the option that has the focus.
///
/// Whoever asks focuses this option and chooses it.
pub(crate) fn walk(
    event: &KeyDownEvent,
    focuses: &[FocusHandle],
    window: &Window,
) -> Option<usize> {
    // The ends are for a longer list, whose page has no use for these keys.
    if matches!(event.keystroke.key.as_str(), "home" | "end") || window.default_prevented() {
        return None;
    }

    let current = focused(focuses, window)?;

    step(&event.keystroke, Some(current), focuses.len())
}

/// Where a key leads in a group of `count` options, of which `current` is chosen.
pub(crate) fn step(keystroke: &Keystroke, current: Option<usize>, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;

    if keystroke.modifiers.modified() {
        return None;
    }

    Some(match keystroke.key.as_str() {
        "up" | "left" => current
            .and_then(|place| place.checked_sub(1))
            .unwrap_or(last),

        "down" | "right" => current.map_or(0, |place| (place + 1) % count),

        "home" => 0,

        "end" => last,

        _ => return None,
    })
}

/// The circle that shows which option is chosen.
pub(crate) fn circle(
    id: ElementId,
    is_chosen: bool,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let share = if is_chosen { 1. } else { 0. };
    let share = motion::ease(id, share, motion::QUICK, window, cx);

    mark(share, cx)
}

/// The circle of an option. It fills with a check mark while `share` goes from zero to one.
pub(crate) fn mark(share: f32, cx: &App) -> Div {
    let t = cx.tk();
    let check = icon(Lucide::Check)
        .size(px(12.) * share)
        .text_color(t.on_primary)
        .opacity(share);

    h_flex()
        .flex_none()
        .size(MARK)
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(motion::mix(t.control, t.primary, share))
        .bg(motion::mix(t.well, t.primary, share))
        .children((share > 0.).then_some(check))
}

fn focused(focuses: &[FocusHandle], window: &Window) -> Option<usize> {
    focuses.iter().position(|focus| focus.is_focused(window))
}

/// Keep Enter from whatever lies around and has an answer of its own to it.
fn claim_enter(event: &KeyDownEvent, window: &mut Window, _: &mut App) {
    if event.keystroke.key == "enter" && !event.keystroke.modifiers.modified() {
        window.prevent_default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrow_keys_go_round_in_a_group() {
        let step = |key, current, count| step(&Keystroke::parse(key).unwrap(), current, count);

        assert_eq!(step("down", Some(0), 3), Some(1));
        assert_eq!(step("right", Some(2), 3), Some(0));
        assert_eq!(step("up", Some(0), 3), Some(2));
        assert_eq!(step("home", Some(1), 3), Some(0));
        assert_eq!(step("end", None, 3), Some(2));
        assert_eq!(step("down", None, 3), Some(0));
        assert_eq!(step("a", Some(1), 3), None);
        assert_eq!(step("down", None, 0), None);
        assert_eq!(
            step("alt-left", Some(1), 3),
            None,
            "that is another command"
        );
    }
}
