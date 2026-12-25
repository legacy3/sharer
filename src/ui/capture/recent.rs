//! The readout before anything was captured: the newest records with their pictures.

use gpui_kit::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    RenderOnce, SharedString, Size, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
    component::{
        Disableable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex, v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, rems, size,
};

use super::{
    CapturePage, View,
    parts::{column, ended_attempt},
};
use crate::{
    app::{
        desktop::Desktop,
        history::{HistoryRow, RowToken},
        picture_file::Picture,
        shell,
        state::{HistoryLoad, HistoryState, Page, ShortcutSlot, Tone},
    },
    ui::{
        assets::Lucide,
        changes::Setting,
        lifetime::LinkState,
        number::float,
        theme::{Palette as _, TypeRoles as _, layout, ring},
        widgets::{
            actions::{current_hint, plate, quiet_icon},
            heading::section_heading,
            note::Note,
            row::pressable_row,
            spoken::Spoken as _,
            thumbnail::Thumbnail,
            verbs,
        },
        window::show_setting,
        words,
    },
};

/// Pictures in the strip below a result.
const COUNT: usize = 4;
const GAP: Pixels = px(6.);
/// Height of a picture in relation to its width.
const PROPORTION: f32 = 0.68;

impl CapturePage {
    pub(super) fn idle(&self, cx: &App) -> Div {
        let state = self.state(cx);
        let t = cx.tk();
        let recent = &state.history.recent;
        let above = |note: AnyElement| {
            div()
                .pb(px(14.))
                .mb(px(14.))
                .border_b_1()
                .border_color(t.hairline)
                .child(note)
        };
        // A failure without a result has no other place.
        let has_failed = match &state.latest.ended {
            Some(failure) => failure.stage.tone().needs_attention(),
            None => state.latest.unsent.is_some(),
        };
        let failed = if has_failed {
            ended_attempt(self.desktop.read(cx), cx).map(IntoElement::into_any_element)
        } else {
            dead_shortcut(self.desktop.read(cx), cx)
        }
        .map(above);

        if recent.is_empty() {
            let words = nothing_recent(&state.history).map(|words| {
                div()
                    .id("nothing-recent")
                    .test_support()
                    .spoken(words)
                    .mt(px(4.))
                    .t_small()
                    .text_color(t.ink_2)
                    .child(words)
            });

            return column().children(failed).child(heading()).children(words);
        }

        let rows = recent
            .iter()
            .map(|row| recent_row(row, &state.history, cx))
            .collect::<Vec<_>>();

        column().children(failed).child(heading_with_way()).child(
            // The surface of a row reaches into the margin of the column.
            v_flex()
                .mt(px(6.))
                .mx(-layout::EDGE)
                .items_stretch()
                .children(rows),
        )
    }

    /// The newest other captures below the result. They stand there only where nothing has to move.
    pub(super) fn strip_of_recent(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        let state = self.state(cx);
        let shown = &state.latest.receipt;
        let others = state
            .history
            .recent
            .iter()
            .filter(|row| row.token.entry_id != shown.entry_id)
            .take(COUNT)
            .collect::<Vec<_>>();

        if others.is_empty() || View::of(state) != View::Result {
            return None;
        }

        let room = layout::readout_width(window) - px(1.) - layout::EDGE * 2.;
        let width = ((room - GAP * float(COUNT - 1)) / float(COUNT)).floor();
        let picture = size(width, (width * PROPORTION).floor());
        let refusal = verbs::job_refusal(state);
        let pictures = others
            .into_iter()
            .map(|row| SmallPicture::new(row, &state.history, picture, refusal.clone()))
            .collect::<Vec<_>>();

        Some(
            v_flex()
                .items_stretch()
                .p(layout::EDGE)
                .gap(px(6.))
                .child(heading_with_way())
                .child(h_flex().gap(GAP).children(pictures)),
        )
    }
}

/// Why no records are listed. Nothing is said while they are still being read.
fn nothing_recent(history: &HistoryState) -> Option<&'static str> {
    match history.load {
        HistoryLoad::Loaded => {
            Some("No captures yet. They appear here, ready to copy, open, or share.")
        }

        HistoryLoad::Failed => Some("The list of your captures could not be read."),

        HistoryLoad::Idle | HistoryLoad::Checking | HistoryLoad::Cancelled => None,
    }
}

/// The first shortcut that does nothing, with the way to other keys.
fn dead_shortcut(desktop: &Desktop, cx: &App) -> Option<AnyElement> {
    let (slot, reason) = ShortcutSlot::ALL.into_iter().find_map(|slot| {
        let reason = words::dead_shortcut(&desktop.state.settings, desktop.config(), slot)?;

        Some((slot, reason))
    })?;
    let setting = Setting::Shortcut(slot);
    let change = plate("change-shortcut", "Change keys", cx)
        .small()
        .on_click(move |_, window, cx| show_setting(setting, window, cx));
    let note = Note::new("dead-shortcut", Tone::Caution, reason)
        .detail(words::way_to_keys(
            &desktop.state.settings,
            slot,
            setting.label(),
        ))
        .action(change);

    Some(note.into_any_element())
}

fn heading() -> Div {
    h_flex()
        .h(rems(1.5))
        .justify_between()
        .child(section_heading("recent-title", "Recent captures"))
}

fn heading_with_way() -> Div {
    let all = quiet_icon(
        "show-history",
        Lucide::RotateCcwClock,
        "Show all in History",
    )
    .mr(-layout::OUTSET)
    .on_click(|_, _, cx| shell::act(cx, |desktop| desktop.show_page(Page::History)));

    heading().child(all)
}

/// A picture that brings its capture back onto the bench. The tooltip says which one it is.
#[derive(IntoElement)]
struct SmallPicture {
    token: RowToken,
    name: SharedString,
    /// Its name and where it can be seen.
    words: SharedString,
    picture: Option<Picture>,
    is_awaited: bool,
    size: Size<Pixels>,
    /// Why nothing else can be shown now.
    refusal: Option<SharedString>,
}

impl SmallPicture {
    fn new(
        row: &HistoryRow,
        history: &HistoryState,
        size: Size<Pixels>,
        refusal: Option<SharedString>,
    ) -> Self {
        let entry_id = row.token.entry_id;

        Self {
            token: row.token,
            name: row.filename.clone(),
            words: with_link(&row.filename, &LinkState::of_row(row)),
            picture: history.thumbnails.get(&entry_id).cloned(),
            is_awaited: history.awaited.contains(&entry_id),
            size,
            refusal,
        }
    }
}

impl RenderOnce for SmallPicture {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = cx.tk();
        let token = self.token;
        let key = element_key(token.entry_id);
        let is_refused = self.refusal.is_some();
        let hint = self.refusal.unwrap_or_else(|| self.words.clone());
        let hint = current_hint(("small-recent", key), Some(hint), window, cx);
        let thumbnail = Thumbnail::new(("small-picture", key), self.name, self.picture.as_ref())
            .awaited(self.is_awaited)
            .size(self.size);

        // The picture covers the surface of the button, so a line around it answers the pointer.
        let group = SharedString::from(format!("small-recent-{key}"));
        let outline = div()
            .id("outline")
            .absolute()
            .inset_0()
            .group_hover(group.clone(), |line| line.shadow(ring(t.control)))
            .group_active(group.clone(), |line| line.shadow(ring(t.ink)));

        let surface = Button::new(("small-recent", key))
            .ghost()
            .group(group)
            .relative()
            .flex_none()
            .p_0()
            .w(self.size.width)
            .h(self.size.height)
            .rounded(px(0.));

        surface
            // The kit reads a tooltip as the name where there is none, and otherwise after it.
            .when(is_refused || hint.is_none(), |button| {
                button.accessibility_label(self.words)
            })
            .when_some(hint, Button::tooltip)
            .disabled(is_refused)
            .when(is_refused, |button| button.opacity(0.5))
            .child(thumbnail)
            .when(!is_refused, |button| button.child(outline))
            .on_click(move |_, _, cx| shell::act(cx, |desktop| desktop.open_recent(token)))
    }
}

/// The name of a capture, and how public it is unless it never was.
fn with_link(name: &str, link: &LinkState) -> SharedString {
    if *link == LinkState::Private {
        name.to_owned().into()
    } else {
        format!("{name}, {}", link.short()).into()
    }
}

fn recent_row(row: &HistoryRow, history: &HistoryState, cx: &App) -> impl IntoElement {
    let t = cx.tk();
    let picture = history.thumbnails.get(&row.token.entry_id);
    let link = LinkState::of_row(row);
    let token = row.token;
    let fact = if link.works() {
        words::short_link(&row.link)
    } else {
        // The record brings its extent along, so the line does not change with the picture.
        let head = history.heads.get(&row.token.entry_id);

        head.map(|head| head.extent)
            .or_else(|| picture.map(|picture| picture.natural))
            .map_or_else(
                || row.size.clone(),
                |(width, height)| format!("{}, {}", words::pixels(width, height), row.size).into(),
            )
    };
    // The address says to the eye that there is a link. In words it says little.
    let spoken = if link == LinkState::Private {
        format!("{}, {fact}", row.filename).into()
    } else {
        with_link(&row.filename, &link)
    };
    let words = v_flex()
        .flex_1()
        .min_w_0()
        .items_stretch()
        .child(
            div()
                .t_row()
                .text_ellipsis_middle()
                .child(row.filename.clone()),
        )
        .child(
            div()
                .t_small()
                .text_color(if link.works() { t.public } else { t.ink_2 })
                .text_ellipsis_middle()
                .child(fact),
        );

    pressable_row(("recent", element_key(token.entry_id)), spoken, false, cx)
        .py(px(5.))
        .gap(px(10.))
        .on_click(move |_, _, cx| shell::act(cx, |desktop| desktop.open_recent(token)))
        .child(
            Thumbnail::new(
                ("recent-picture", element_key(token.entry_id)),
                row.filename.clone(),
                picture,
            )
            .awaited(history.awaited.contains(&token.entry_id)),
        )
        .child(words)
}

/// Records have positive numbers.
fn element_key(entry_id: i64) -> u64 {
    entry_id.unsigned_abs()
}
