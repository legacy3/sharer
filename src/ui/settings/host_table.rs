//! The hosts side by side, with their largest file and the time of a link.
//!
//! The rows never move when another one is chosen.
//! What the chosen host has to be told stands below the table, see `host_details.rs`.

use gpui_kit::{
    App, Context, Div, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    Pixels, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    component::{
        Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex, v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, relative, rems,
};
use sharer::upload::UploaderKind;

use super::{
    SettingsPage,
    form::{Form, edit},
    unfold::{Opening, Unfold, unfold},
};
use crate::ui::{
    assets::Lucide,
    changes::Setting,
    hosts::{
        Connection, Facts, HostDraft, HostField, LinkTime, SizeLimit, WITH_CONNECTION,
        WITHOUT_ACCOUNT, facts,
    },
    lifetime::LinkState,
    motion::{self, motion_id},
    number::{float, whole},
    theme::{Palette as _, TypeRoles as _, layout, radius},
    widgets::{
        actions::{icon, plate},
        focus::ring_inside,
        in_view::shown_as_a_whole,
        radio::{self, Choice},
    },
};

/// In the order of the table.
pub(super) const HOSTS: [UploaderKind; WITHOUT_ACCOUNT.len() + WITH_CONNECTION.len()] = [
    UploaderKind::ImgFish,
    UploaderKind::Catbox,
    UploaderKind::Litterbox,
    UploaderKind::Imgur,
    UploaderKind::Pixeldrain,
    UploaderKind::Sul,
    UploaderKind::Custom,
];

const ROW: Pixels = px(52.);
/// Width of the circle with its distance to the name.
const CIRCLE: Pixels = px(30.);
const COLUMNS: [&str; 5] = ["Hours", "Days", "Weeks", "Months", "Years"];
const WORKS_FOR: &str = "Link lifetime";

/// What a row needs from the draft.
struct Row {
    /// Its place in [`HOSTS`].
    place: usize,
    facts: Facts,
    note: &'static str,
    time: LinkTime,
    /// When a link of the chosen host would end if it were made now.
    end: Option<SharedString>,
    /// What is missing before the chosen host can be used.
    needs: Option<(Setting, SharedString)>,
    is_chosen: bool,
    /// How much it is the host that makes the links.
    is_public: f32,
    /// Where the bar for the time ends.
    bar: f32,
}

impl Row {
    fn new(kind: UploaderKind, form: &Form, window: &mut Window, cx: &mut App) -> Self {
        let connection = form.connection();
        let facts = facts(kind);
        let time = connection.link_time(kind);
        let is_chosen = form.draft().uploader_kind == kind;
        let needs = is_chosen
            .then(|| connection.problem())
            .flatten()
            .and_then(|problem| Some((Setting::Connection(problem.field?), problem.words)));
        let is_ready = is_chosen && connection.problem().is_none();
        let end = time
            .hours
            .filter(|_| is_ready && has_fixed_time(kind))
            .map(end_of_link);
        let ease = |channel, to, window: &mut Window, cx: &mut App| {
            motion::ease(
                motion_id(channel, facts.name),
                to,
                motion::REVEAL,
                window,
                cx,
            )
        };

        Self {
            place: HOSTS
                .iter()
                .position(|host| *host == kind)
                .unwrap_or_default(),
            note: note(kind, &facts, &connection.for_host(kind)),
            end,
            needs,
            is_chosen,
            is_public: ease("host-public", if is_ready { 1. } else { 0. }, window, cx),
            bar: ease("host-time", time.share(), window, cx),
            time,
            facts,
        }
    }

    const fn has_size_limit(&self) -> bool {
        matches!(self.facts.largest_file, SizeLimit::Known(_))
    }
}

impl SettingsPage {
    pub(super) fn host_table(
        &self,
        form: &Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let kind = form.draft().uploader_kind;
        // A choice is never hidden, and with all options nothing is.
        let must_show_all = form.now.is_advanced() || WITH_CONNECTION.contains(&kind);
        let shows_all = must_show_all || self.shown.all;
        let all = Opening::new("more-hosts-height", shows_all, window, cx);
        let (first, more) = HOSTS.split_at(WITHOUT_ACCOUNT.len());
        let rows = |hosts: &[UploaderKind], window: &mut Window, cx: &mut Context<Self>| {
            hosts
                .iter()
                .map(|kind| self.host(*kind, form, window, cx))
                .collect::<Vec<_>>()
        };
        let first = rows(first, window, cx);
        let more = all.is_there().then(|| {
            let rows = rows(more, window, cx);

            Unfold::new(
                "more-hosts-reveal",
                all.share,
                v_flex().w_full().items_stretch().children(rows),
            )
        });
        let head = if form.is_narrow {
            narrow_head(cx)
        } else {
            wide_head(cx)
        };
        let button = more_button(shows_all, cx);
        let mark = HOSTS
            .iter()
            .position(|host| *host == kind)
            .map(|place| mark(place, all, window, cx));

        v_flex()
            .items_stretch()
            .w_full()
            .child(head)
            .child(
                v_flex()
                    .id("hosts")
                    .role(Role::RadioGroup)
                    .aria_label(Setting::Host.label())
                    .aria_size_of_set(if shows_all {
                        HOSTS.len()
                    } else {
                        WITHOUT_ACCOUNT.len()
                    })
                    .relative()
                    .items_stretch()
                    .on_key_down(cx.listener(Self::walk_hosts))
                    .children(mark)
                    .children(first)
                    .children(more),
            )
            .children(unfold(
                "more-hosts-button",
                !must_show_all,
                window,
                cx,
                |_, _| button,
            ))
    }

    fn host(
        &self,
        kind: UploaderKind,
        form: &Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let row = Row::new(kind, form, window, cx);
        let focus = &self.host_rows[row.place];
        // Without a host that is offered the first one takes the focus.
        let is_reached =
            row.is_chosen || (row.place == 0 && !form.draft().uploader_kind.is_available());
        let circle = radio::circle(
            motion_id("host-circle", row.facts.name),
            row.is_chosen,
            window,
            cx,
        );
        let name = name_of(&row, circle, form, cx);
        let button = row.needs.clone().map(|(setting, words)| {
            plate("set-up-host", "Set up", cx)
                .xsmall()
                .px(px(8.))
                .accessibility_label(format!("Set up: {words}"))
                .on_click(cx.listener(move |page, _, window, cx| {
                    page.lead_to(setting, window, cx);
                }))
        });
        let face = if form.is_narrow {
            narrow_face(&row, name, cx)
        } else {
            wide_face(&row, name, cx)
        };
        let end = row
            .end
            .as_ref()
            .map_or_else(String::new, |end| format!(", {end}"));
        let choice = Choice {
            id: motion_id("host", row.facts.name),
            label: format!(
                "{}, {}, size limit: {}, link lifetime: {}{end}",
                row.facts.name,
                row.note,
                row.facts.largest_file.words(),
                row.time.words,
            )
            .into(),
            is_chosen: row.is_chosen,
            place: row.place,
        };
        let t = cx.tk();
        let page = cx.weak_entity();
        let plate = radio::option(face, choice, focus, is_reached, move |window, cx| {
            // The page is there as long as its rows are.
            let _ = page.update(cx, |page, cx| page.choose_host(kind, window, cx));
        });
        let plate = ring_inside(plate, cx)
            .rounded(radius::CONTROL)
            .when(!row.is_chosen, |plate| {
                plate.hover(move |plate| plate.bg(t.wash))
            });
        let watch = row
            .is_chosen
            .then(|| form.scroller.watch(Setting::Host))
            .flatten();

        shown_as_a_whole(div())
            .relative()
            .mx(-layout::OUTSET)
            .children(watch)
            .child(plate)
            // Beside the option and not inside, because a radio button cannot hold another control.
            .children(button.map(|button| {
                h_flex()
                    .absolute()
                    .right(layout::OUTSET)
                    .top_0()
                    .h_full()
                    .child(button)
            }))
    }

    /// Whoever presses a host that needs something goes on with that.
    ///
    /// The arrow keys only pass by, and so the focus stays among the hosts.
    fn choose_host(&mut self, kind: UploaderKind, window: &mut Window, cx: &mut Context<Self>) {
        choose(kind, cx);

        let missing = HostDraft::Settings
            .connection(self.desktop.read(cx))
            .problem()
            .and_then(|problem| problem.field);

        if let Some(field) = missing {
            // The page hears of the choice first, and would only keep the chosen row in view.
            cx.defer_in(window, move |page, window, cx| {
                page.scroller.lead_to(Setting::Connection(field), false);
                page.settle_scroller(cx);
                page.hosts
                    .update(cx, |hosts, cx| hosts.begin(field, window, cx));
            });
        }
    }

    fn walk_hosts(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.now.settings.draft.uploader_kind;
        let shows_all =
            self.shown.all || self.now.is_advanced() || WITH_CONNECTION.contains(&chosen);
        let count = if shows_all {
            HOSTS.len()
        } else {
            WITHOUT_ACCOUNT.len()
        };
        let current = HOSTS.iter().position(|kind| *kind == chosen);

        if let Some(next) = radio::step(&event.keystroke, current, count) {
            self.host_rows[next].focus(window, cx);
            choose(HOSTS[next], cx);
            cx.stop_propagation();
        }
    }
}

/// The plate under the chosen host. It glides to another one, like every mark of a selection.
fn mark(place: usize, all: Opening, window: &mut Window, cx: &mut App) -> Div {
    let t = cx.tk();
    let top = motion::glide("chosen-host", cx.grown(ROW) * float(place), window, cx);
    // The row can still be opening.
    let share = if place < WITHOUT_ACCOUNT.len() {
        1.
    } else {
        all.share
    };

    div()
        .absolute()
        .top(top)
        .left(-layout::OUTSET)
        .right(-layout::OUTSET)
        .h(cx.grown(ROW))
        .rounded(radius::CONTROL)
        .bg(t.plate)
        .shadow(t.key_shadow())
        .opacity(share)
}

fn choose(kind: UploaderKind, cx: &mut App) {
    edit(cx, |draft| draft.uploader_kind = kind);
}

/// The line below the name: what a host needs, until it has it.
///
/// It is about the values of this host, also while another one is chosen.
fn note(kind: UploaderKind, host: &Facts, connection: &Connection<'_>) -> &'static str {
    let Some(problem) = connection.problem() else {
        return host.ready;
    };

    match problem.field {
        Some(HostField::Address) if connection.has(HostField::Address) => "Check the address",
        Some(HostField::HeaderName) if kind == UploaderKind::Custom => "Check the header name",
        Some(HostField::HeaderValue) => "Check the header value",
        Some(HostField::ImgurKey) if connection.has(HostField::ImgurKey) => "Check the client ID",
        _ => host.note,
    }
}

/// Whether the end of a link is known when it is made.
///
/// The own server only gets a wish, and the others count from the last view.
pub(super) const fn has_fixed_time(kind: UploaderKind) -> bool {
    matches!(kind, UploaderKind::Litterbox)
}

/// When a link of this length would end: "until 15:06 if uploaded now".
fn end_of_link(hours: f32) -> SharedString {
    let link = LinkState::lasting(whole(hours * 3_600.).into());
    let end = link.end().unwrap_or_else(|| link.words());

    format!("{end} if uploaded now").into()
}

fn name_cell() -> Div {
    h_flex()
        .flex_none()
        .w(rems(15.375))
        .pl(layout::OUTSET)
        .min_w_0()
}

fn size_cell() -> Div {
    div().flex_none().w(rems(6.375))
}

/// The names of the columns, all on one baseline, above a small ruler of time.
fn wide_head(cx: &App) -> Div {
    let t = cx.tk();
    let units = h_flex().children(COLUMNS.map(|name| {
        // Every unit begins at a tick, and the last one ends with the ruler.
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .pb(px(9.))
            .child(name)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .bottom_0()
                    .w(px(1.))
                    .h(px(6.))
                    .bg(t.tick),
            )
    }));

    h_flex()
        .relative()
        .items_end()
        .mt(px(12.))
        .mb(px(4.))
        .mx(-layout::OUTSET)
        .t_small()
        .text_color(t.ink_2)
        .child(name_cell().pb(px(9.)).child(div().pl(CIRCLE).child("Host")))
        .child(size_cell().pb(px(9.)).child("Size limit"))
        .child(
            v_flex()
                .flex_1()
                .items_stretch()
                .pr(layout::OUTSET)
                .child(div().text_color(t.ink).child(WORKS_FOR))
                .child(units),
        )
        .child(
            div()
                .absolute()
                .bottom_0()
                .left(layout::OUTSET)
                .right(layout::OUTSET)
                .h(px(1.))
                .bg(t.hairline),
        )
}

/// Without room for columns the second line of every host has both values.
fn narrow_head(cx: &App) -> Div {
    let t = cx.tk();

    div()
        .mt(px(10.))
        .mb(px(4.))
        .pb(px(6.))
        .pl(CIRCLE)
        .border_b_1()
        .border_color(t.hairline)
        .t_small()
        .text_color(t.ink_2)
        .child("Size limit and link lifetime")
}

/// Name and one more line, with the circle before them.
fn name_of(row: &Row, circle: impl IntoElement, form: &Form, cx: &App) -> Div {
    let t = cx.tk();
    let below = if form.is_narrow {
        limits(row)
    } else {
        row.note.into()
    };
    let is_changed = row.is_chosen && form.is_changed(Setting::Host);

    h_flex()
        .min_w_0()
        .children(is_changed.then(|| changed(cx)))
        .child(h_flex().flex_none().w(CIRCLE).child(circle))
        .child(
            v_flex()
                .min_w_0()
                .items_stretch()
                .child(div().t_row().child(row.facts.name))
                .child(div().t_small().text_color(t.ink_2).truncate().child(below)),
        )
}

fn wide_face(row: &Row, name: Div, cx: &App) -> Div {
    let t = cx.tk();
    let bar = (row.bar > 0.).then(|| {
        div()
            .h(px(4.))
            .rounded_full()
            .w(relative(row.bar))
            .bg(motion::mix(t.control, t.public_fill, row.is_public))
    });
    let words = if row.bar > 0. {
        motion::mix(t.ink_2, t.public, row.is_public)
    } else {
        t.ink_2
    };
    let time = v_flex()
        .flex_1()
        .min_w_0()
        .pr(layout::OUTSET)
        .items_stretch()
        .gap(px(5.))
        .child(
            h_flex()
                .gap(px(12.))
                .t_small()
                .child(
                    div()
                        .truncate()
                        // The button at the end of the row would cover the end of the words.
                        .when(row.needs.is_some(), |words| words.pr(rems(4.5)))
                        .text_color(words)
                        .child(row.time.words.clone()),
                )
                .children(row.end.clone().map(|end| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(t.ink_2)
                        .child(end)
                })),
        )
        .children(bar);

    h_flex()
        .relative()
        .h(cx.grown(ROW))
        .child(name_cell().child(name))
        .child(
            size_cell()
                .t_body()
                .when(!row.has_size_limit(), |size| size.text_color(t.ink_2))
                .child(row.facts.largest_file.words()),
        )
        .child(time)
}

/// Without room for columns, size and time stand below the name.
fn narrow_face(row: &Row, name: Div, cx: &App) -> Div {
    let note = row.needs.is_none().then(|| {
        div()
            .flex_none()
            .t_small()
            .text_color(cx.tk().ink_2)
            .child(row.end.clone().unwrap_or_else(|| row.note.into()))
    });

    h_flex()
        .relative()
        .h(cx.grown(ROW))
        .px(layout::OUTSET)
        .gap(px(12.))
        .child(name.flex_1())
        .children(note)
}

/// Size limit and lifetime of a link in one line, without names of columns.
fn limits(row: &Row) -> SharedString {
    let size = row.facts.largest_file.words();
    let time = &row.time.words;
    let has_time = row.time.hours.is_some();

    match (row.has_size_limit(), has_time) {
        (true, true) => format!("{size}, {time}").into(),
        (true, false) => format!("{size}, lifetime {}", time.to_lowercase()).into(),
        (false, true) => time.clone(),
        // Nobody states the one without the other, so the words are the same.
        (false, false) => format!("Size and lifetime {}", time.to_lowercase()).into(),
    }
}

/// The mark of a changed setting. It stands in the margin, before the plate of the host.
fn changed(cx: &App) -> Div {
    div()
        .absolute()
        .left(px(-17.))
        .top(relative(0.5))
        .mt(px(-3.))
        .size(px(6.))
        .rounded_full()
        .bg(cx.tk().ink)
}

fn more_button(is_open: bool, cx: &Context<SettingsPage>) -> impl IntoElement + use<> {
    let (name, words) = if is_open {
        (Lucide::ChevronUp, "Show only hosts without an account")
    } else {
        (
            Lucide::ChevronDown,
            "Show 4 more, including your own server",
        )
    };

    // The arrow stands below the circles, and the words below the names.
    let face = h_flex()
        .size_full()
        .child(div().flex_none().w(CIRCLE).child(icon(name)))
        .child(div().t_body().child(words));

    shown_as_a_whole(div())
        .relative()
        .mx(-layout::OUTSET)
        .pt(px(6.))
        .child(
            Button::new("more-hosts")
                .ghost()
                .small()
                .h(rems(1.75))
                .px(layout::OUTSET)
                .accessibility_label(words)
                .child(face)
                .on_click(cx.listener(|page, event: &gpui_kit::ClickEvent, _, cx| {
                    // The second click of a double click would take back the first one.
                    if event.click_count() < 2 {
                        page.shown.all = !page.shown.all;
                        cx.notify();
                    }
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_offers_the_hosts_in_the_common_order() {
        assert!(
            HOSTS
                .iter()
                .eq(WITHOUT_ACCOUNT.iter().chain(&WITH_CONNECTION))
        );
    }
}
