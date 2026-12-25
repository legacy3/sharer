//! The small drawings of the page. Each one shows what the draft leads to.

use gpui_kit::{
    App, Bounds, ContentMask, Div, Hsla, ParentElement as _, Pixels, SharedString, Styled as _,
    Window, canvas, component::h_flex, div, fill, img, px, relative,
};
use sharer::config::Appearance;

use crate::ui::{
    assets::{Lucide, MARK},
    dates, motion,
    theme::{Palette as _, Tokens, TypeRoles as _},
    widgets::{
        actions::icon,
        paint::rect,
        place::{Place, glyph},
    },
    words::COMPUTER,
};

/// What becomes of the icon in the tray when the window is closed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TrayIcon {
    /// The desktop has no tray.
    Missing,
    Stays,
    /// It goes away with the window.
    Leaves,
}

/// Where new captures go.
#[derive(Clone, Debug)]
pub(super) struct Destinations {
    pub is_saved: bool,
    /// Only true when the upload would work. A way that ends nowhere stays empty.
    pub is_uploaded: bool,
    pub host: SharedString,
}

/// The icon where it lives, between its neighbors. It is faint when it does not stay.
pub(super) fn tray(tray: TrayIcon, window: &mut Window, cx: &mut App) -> Div {
    let share = if tray == TrayIcon::Leaves { 0.35 } else { 1. };
    let share = motion::ease("tray-icon", share, motion::REVEAL, window, cx);
    let t = cx.tk();
    let neighbor = |name: Lucide| icon(name).size(px(15.)).text_color(t.ink_2);
    let logo = div()
        .p(px(5.))
        .opacity(share)
        .rounded(px(5.))
        .bg(t.plate)
        .border_1()
        .border_color(t.hairline)
        .child(img(MARK).size(px(18.)));

    h_flex()
        .w_full()
        .justify_end()
        .gap(px(10.))
        .child(neighbor(Lucide::Wifi))
        .child(neighbor(Lucide::Volume2))
        .children((tray != TrayIcon::Missing).then_some(logo))
        .child(
            div()
                .t_small()
                .text_color(t.ink_2)
                .child(dates::time(dates::now())),
        )
}

/// The way of a new capture: to this computer, to a host, or to both.
pub(super) fn places(destinations: Destinations, window: &mut Window, cx: &mut App) -> Div {
    let Destinations {
        is_saved,
        is_uploaded,
        host,
    } = destinations;
    let t = cx.tk();
    let share = |is_on: bool| if is_on { 1. } else { 0. };
    let saved = motion::ease("way-here", share(is_saved), motion::REVEAL, window, cx);
    let uploaded = motion::ease("way-public", share(is_uploaded), motion::REVEAL, window, cx);
    let way = move |reach: f32, color: Hsla| {
        div().relative().h(px(2.)).bg(t.tick_outside).child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .h_full()
                .w(relative(reach))
                .bg(color),
        )
    };
    // Without a copy the way of the upload begins at the picture.
    let first = if is_saved {
        t.local_fill
    } else {
        t.public_fill
    };
    let name = |words: SharedString, reach: f32| {
        div()
            .absolute()
            .top(px(17.))
            .t_small()
            .text_color(motion::mix(t.ink_2, t.ink, reach))
            .overflow_hidden()
            .whitespace_nowrap()
            .child(words)
    };
    let here = if is_saved {
        Place::Here
    } else {
        Place::NotPublic
    };
    let host_place = if is_uploaded {
        Place::Public
    } else {
        Place::NotPublic
    };
    let sheet = div()
        .flex_none()
        .w(px(30.))
        .h(px(20.))
        .rounded(px(2.))
        .bg(t.plate)
        .border_1()
        .border_color(t.ink_2);
    // The names stand below their marks, like the numbers below a ruler.
    let computer = name(format!("This {COMPUTER}").into(), saved)
        .left(px(-40.))
        .w(px(90.))
        .text_center();
    let host = name(host, uploaded)
        .right_0()
        .max_w(relative(0.44))
        .text_ellipsis_middle();

    h_flex()
        .relative()
        .w_full()
        .h(px(20.))
        .mb(px(14.))
        .gap(px(8.))
        .child(sheet)
        .child(way(saved.max(uploaded), first).flex_1())
        .child(
            div()
                .relative()
                .flex_none()
                .child(glyph(here, cx))
                .child(computer.top(px(12.))),
        )
        .child(way(uploaded, t.public_fill).flex_1().flex_grow(2.))
        .child(glyph(host_place, cx))
        .child(host)
}

/// A small window in the colors of an appearance. The system's own is half of each.
pub(super) fn window_in(appearance: Appearance, height: Pixels) -> Div {
    let picture = canvas(
        |_, _, _| {},
        move |area, (), window, _| {
            if appearance != Appearance::Dark {
                paint_window(area, &Tokens::of(false), window);
            }

            if appearance != Appearance::Light {
                let is_half = appearance == Appearance::System;
                let hidden = if is_half {
                    area.size.width / 2.
                } else {
                    px(0.)
                };
                let shown = rect(
                    area.left() + hidden,
                    area.top(),
                    area.size.width - hidden,
                    area.size.height,
                );

                window.with_content_mask(Some(ContentMask { bounds: shown }), |window| {
                    paint_window(area, &Tokens::of(true), window);
                });
            }
        },
    );

    div().w_full().h(height).child(picture.size_full())
}

/// Title bar, the bench with a picture below its extent, and the readout.
fn paint_window(area: Bounds<Pixels>, t: &Tokens, window: &mut Window) {
    let unit = area.size.height / 48.;
    let bar = unit * 9.;
    let bench = rect(
        area.left() + unit * 5.,
        area.top() + bar + unit * 4.,
        area.size.width - unit * 28.,
        area.size.height - bar - unit * 4.,
    );
    let sheet = rect(
        bench.left() + unit * 8.,
        bench.top() + unit * 7.,
        bench.size.width - unit * 16.,
        bench.size.height - unit * 14.,
    );
    let below_bar = rect(area.left(), area.top() + bar, area.size.width, px(1.));
    let extent = rect(sheet.left(), bench.top(), sheet.size.width, unit * 2.);

    for (place, color) in [
        (area, t.chassis),
        (below_bar, t.hairline),
        (bench, t.bench),
        (sheet, t.bench_raised),
        (extent, t.local_fill),
    ] {
        window.paint_quad(fill(place, color));
    }

    for (line, share) in [(0., 0.8), (1., 0.55), (2., 0.65)] {
        let color = if line > 0. { t.tick_outside } else { t.ink };
        let words = rect(
            bench.right() + unit * 4.,
            bench.top() + unit * (4. + 5. * line),
            unit * 16. * share,
            unit * 2.,
        );

        window.paint_quad(fill(words, color));
    }
}
