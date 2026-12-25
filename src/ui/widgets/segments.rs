//! A few options side by side, of which exactly one applies.
//!
//! Use it for two to five short options that fit on one line.
//! With more or longer ones take a select, and for yes or no a switch.
//!
//! It is a radio group, because it holds a value and does not lead anywhere.
//! Tab reaches it once, and the arrow keys choose. The pages and lists have tabs instead.

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    App, Bounds, ElementId, FocusHandle, InteractiveElement as _, IntoElement, Orientation,
    ParentElement as _, Pixels, Rems, RenderOnce, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, canvas,
    component::{ActiveTheme as _, h_flex, tooltip::Tooltip},
    div, fill, point,
    prelude::FluentBuilder as _,
    px, rems,
};

use super::{
    Named,
    actions::icon,
    focus::ring_inside,
    radio::{self, Choice},
    setting::Control,
};
use crate::ui::{
    assets::Lucide,
    motion,
    number::float,
    theme::{Palette as _, TypeRoles as _, radius},
};

/// The mark keeps this distance to the edge of the track.
const INSET: Pixels = px(4.);
/// The mark glides over so many logical pixels for every option, whatever their widths are.
const STEP: f32 = 100.;

type Choose = Rc<dyn Fn(usize, &mut Window, &mut App)>;
/// Where the options are, as they were laid out in this frame.
type Places = Rc<RefCell<Vec<Bounds<Pixels>>>>;

/// `label` names the setting. Every option is announced together with it.
///
/// Without a `selected` option no mark is drawn.
pub(crate) fn segments<O>(
    id: &'static str,
    label: &str,
    options: impl IntoIterator<Item = O>,
    selected: Option<usize>,
    choose: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Segments
where
    O: Into<SharedString>,
{
    let faces = options.into_iter().map(|option| {
        let words: SharedString = option.into();

        Face {
            spoken: format!("{label}: {words}").into(),
            words,
            glyph: None,
        }
    });

    Segments {
        id,
        label: SharedString::from(label.to_owned()),
        faces: faces.collect(),
        selected,
        about: None,
        height: rems(2.),
        is_narrow: false,
        choose: Rc::new(choose),
    }
}

/// The same with a picture for every option, and its words in a tooltip.
pub(crate) fn picture_segments<const N: usize>(
    id: &'static str,
    label: &'static str,
    options: [(Lucide, &'static str); N],
    selected: Option<usize>,
    choose: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Segments {
    let faces = options.map(|(glyph, words)| Face {
        spoken: words.into(),
        words: words.into(),
        glyph: Some(glyph),
    });

    Segments {
        id,
        label: label.into(),
        faces: faces.into(),
        selected,
        about: None,
        height: rems(1.5),
        is_narrow: false,
        choose: Rc::new(choose),
    }
}

/// How one option looks, and what a screen reader says about it.
#[derive(Debug)]
struct Face {
    words: SharedString,
    spoken: SharedString,
    glyph: Option<Lucide>,
}

/// Built by [`segments`] and [`picture_segments`].
#[derive(IntoElement)]
pub(crate) struct Segments {
    id: &'static str,
    label: SharedString,
    faces: Vec<Face>,
    selected: Option<usize>,
    /// The line about the setting. It belongs to the option that has the focus.
    about: Option<SharedString>,
    height: Rems,
    is_narrow: bool,
    choose: Choose,
}

impl Segments {
    /// The words stand closer together where there is little room.
    pub(crate) const fn narrow(mut self, is_narrow: bool) -> Self {
        self.is_narrow = is_narrow;
        self
    }

    fn option(
        &self,
        place: usize,
        places: &Places,
        focus: &FocusHandle,
        is_reached: bool,
        cx: &App,
    ) -> Named {
        let t = cx.tk();
        let Face {
            words,
            spoken,
            glyph,
        } = &self.faces[place];
        let is_chosen = self.selected == Some(place);
        let choose = Rc::clone(&self.choose);
        let places = Rc::clone(places);
        let measure = canvas(
            move |bounds, _, _| {
                if let Some(known) = places.borrow_mut().get_mut(place) {
                    *known = bounds;
                }
            },
            |_, (), _, _| {},
        );

        let choice = Choice {
            id: ElementId::from((self.id, place)),
            label: spoken.clone(),
            is_chosen,
            place,
        };
        let face = h_flex()
            .relative()
            // In a group that is wider than its options, they share what is left.
            .flex_auto()
            .justify_center()
            .h_full()
            .rounded(radius::CONTROL);
        let option = radio::option(face, choice, focus, is_reached, move |window, cx| {
            if !is_chosen {
                choose(place, window, cx);
            }
        });
        let about = self.about.clone().filter(|_| is_reached);
        let option = ring_inside(option, cx)
            .when_some(about, Named::aria_description)
            .t_body()
            .whitespace_nowrap()
            .text_color(if is_chosen { t.ink } else { t.ink_2 })
            .hover(|option| option.text_color(t.ink))
            .child(measure.absolute().inset_0());

        if let Some(glyph) = glyph {
            let words = words.clone();

            option
                .w(rems(1.75))
                .child(icon(*glyph))
                .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
        } else {
            option
                .px(rems(if self.is_narrow { 0.5 } else { 0.75 }))
                .child(words.clone())
        }
    }
}

impl Control for Segments {
    fn described(mut self, about: SharedString) -> Self {
        self.about = Some(about);
        self
    }
}

impl RenderOnce for Segments {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let places = Places::new(RefCell::new(vec![Bounds::default(); self.faces.len()]));
        let mark = self.selected.map(|selected| {
            let way = px(STEP * float(selected));
            let way = motion::glide((self.id, "mark"), way, window, cx) / px(STEP);

            mark(way, Rc::clone(&places), cx)
        });
        let focuses = (0..self.faces.len())
            .map(|place| {
                window
                    .use_keyed_state((self.id, place), cx, |_, cx| cx.focus_handle())
                    .read(cx)
                    .clone()
            })
            .collect::<Vec<_>>();
        let reached = radio::reached(&focuses, self.selected, window);
        let options = focuses
            .iter()
            .enumerate()
            .map(|(place, focus)| self.option(place, &places, focus, place == reached, cx))
            .collect::<Vec<_>>();
        let Self {
            label,
            selected,
            choose,
            ..
        } = self;

        div()
            .id(self.id)
            .role(Role::RadioGroup)
            .aria_label(label)
            .aria_orientation(Orientation::Horizontal)
            .aria_size_of_set(focuses.len())
            .on_key_down(move |event, window, cx| {
                let Some(next) = radio::walk(event, &focuses, window) else {
                    return;
                };

                focuses[next].focus(window, cx);

                if selected != Some(next) {
                    choose(next, window, cx);
                }

                cx.stop_propagation();
            })
            .flex_none()
            .child(
                h_flex()
                    .relative()
                    .h(self.height)
                    .px(INSET)
                    .gap(px(2.))
                    .rounded(radius::CONTROL)
                    .bg(cx.tk().track)
                    .children(mark)
                    .children(options),
            )
    }
}

impl std::fmt::Debug for Segments {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Segments")
            .field("id", &self.id)
            .field("faces", &self.faces)
            .field("selected", &self.selected)
            .finish_non_exhaustive()
    }
}

/// The plate behind the chosen option.
///
/// `way` counts options and is between two of them while the plate glides.
/// It is painted after the options have found their places, so it never lags behind them.
fn mark(way: f32, places: Places, cx: &App) -> impl IntoElement + use<> {
    let plate = cx.theme().background;
    let shadow = cx.tk().mark_shadow();

    canvas(
        |_, _, _| {},
        move |track, (), window, _| {
            let places = places.borrow();
            let way = way.clamp(0., float(places.len().saturating_sub(1)));
            let share = |place: usize| (1. - (way - float(place)).abs()).max(0.);
            let between = |edge: fn(&Bounds<Pixels>) -> Pixels| {
                places
                    .iter()
                    .enumerate()
                    .fold(px(0.), |sum, (place, bounds)| {
                        sum + edge(bounds) * share(place)
                    })
            };
            let area = Bounds::from_corners(
                point(between(Bounds::left), track.top() + INSET),
                point(between(Bounds::right), track.bottom() - INSET),
            );
            let corners = (radius::CONTROL - px(2.)).into();

            window.paint_drop_shadows(area, corners, &shadow);
            window.paint_quad(fill(area, plate).corner_radii(corners));
        },
    )
    .absolute()
    .inset_0()
}
