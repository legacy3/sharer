//! One frame of the overlay, on its way to the current arrangement.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, Bounds, Context, Corners, ElementId, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Point, Styled as _, TestSupportExt as _, Window,
    base::ElementExt as _, canvas, div, point, size,
};

use super::{RegionOverlay, arrangement::pixel_area, listen};
use crate::ui::{
    motion,
    selection::{
        aim::Grid,
        hint::{self, Lesson},
        layout::{self, Flag, Side},
        scene::{self, Light},
    },
    theme::Palette as _,
    widgets::{
        Named,
        crosshair::crosshair,
        loupe::{self, Loupe, Measures, Reading},
        spoken::Spoken as _,
    },
};

/// How dark the desktop becomes while something is offered.
const SHADE: f32 = 0.42;
/// The same while a frame is drawn.
const SHADE_OF_DRAG: f32 = 0.55;

/// Everything of one frame that is on its way, in positions of the window.
struct Scene {
    grid: Grid,
    screen: Bounds<Pixels>,
    /// The color of the place where the capture goes.
    ///
    /// It is the color of a danger if the capture cannot be taken.
    color: Hsla,
    /// From the untouched picture to the complete overlay, and back again at the end.
    arrival: f32,
    shade: f32,
    frame: Option<Bounds<Pixels>>,
    extents: f32,
    /// What a click would take, and how much of its outline is there.
    offered: Option<(Bounds<Pixels>, f32)>,
    /// Where the flag is, and how much of it.
    flag: Option<(Flag, f32)>,
    /// The pixel under the pointer.
    pixel: Option<Bounds<Pixels>>,
    loupe: Option<Bounds<Pixels>>,
}

impl RegionOverlay {
    /// Everything on this display, from the back to the front.
    pub(super) fn composition(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let scene = self.scene(window, cx);
        let lessons = self.lessons(&scene, window, cx);
        let mut elements = vec![self.desktop(&scene, cx).into_any_element()];

        elements.extend(self.flag(&scene).map(IntoElement::into_any_element));
        elements.extend(self.loupe(&scene, cx).map(IntoElement::into_any_element));
        elements.extend(lessons);
        elements
    }

    fn scene(&self, window: &mut Window, cx: &mut Context<Self>) -> Scene {
        let desk = self.desk.read(cx);
        let (grid, is_decided) = (desk.grid(self.screen), desk.is_decided());
        let color = if self.arrangement.is_refused {
            cx.tk().danger_fill
        } else {
            self.table.goal.fill(&cx.tk())
        };
        let screen = Bounds::new(Point::default(), window.viewport_size());
        // The picture is there first, exactly as the desktop was. Then the rest comes.
        // At the end it is the same the other way round.
        let is_shown = (!self.is_still() || cx.reduce_motion()) && !is_decided;
        let arrival = if is_shown { 1. } else { 0. };
        let arrival = motion::ease("arrival", arrival, motion::FAST, window, cx);
        let drag = self.arrangement.frame;
        let frame = drag.map(|(pixels, _)| scene::snapped(grid.area(pixels), window));
        let shade = if drag.is_some() { SHADE_OF_DRAG } else { SHADE };
        let shade = motion::ease("shade", shade, motion::QUICK, window, cx);
        let extents = motion::presence("extents", drag.is_some(), motion::QUICK, window, cx);
        let offered = self.offered(&grid, window, cx);
        let flag = self.flag_on_its_way(offered.map(|(_, strength)| strength), window, cx);
        let pixel = self
            .arrangement
            .pixel
            .map(|pixel| pixel_area(pixel, &grid, window));
        let loupe = pixel.map(|pixel| self.place_of_loupe(pixel.center(), window, cx));

        Scene {
            grid,
            screen,
            color,
            arrival,
            shade,
            frame,
            extents: extents.progress,
            offered,
            flag,
            pixel: pixel.filter(|_| drag.is_none()),
            loupe,
        }
    }

    /// The outline of what is offered glides from one window to the next.
    fn offered(
        &self,
        grid: &Grid,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<(Bounds<Pixels>, f32)> {
        let arrangement = &self.arrangement;
        let presence = motion::presence("offer", arrangement.is_offered, motion::QUICK, window, cx);
        let to = grid.area(arrangement.offer.as_ref()?.area);

        if !presence.should_render() {
            return None;
        }

        let mut glide = |name, to| motion::glide(self.of_outline(name), to, window, cx);
        let origin = point(glide("offer-x", to.left()), glide("offer-y", to.top()));
        let extent = size(
            glide("offer-width", to.size.width),
            glide("offer-height", to.size.height),
        );

        Some((
            scene::snapped(Bounds::new(origin, extent), window),
            presence.progress,
        ))
    }

    /// The flag stands still at a frame, and glides together with an outline.
    fn flag_on_its_way(
        &self,
        offered: Option<f32>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<(Flag, f32)> {
        let (_, flag) = self.arrangement.flag.as_ref()?;

        if self.arrangement.frame.is_some() {
            return Some((*flag, 1.));
        }

        let strength = offered?;
        let mut glide = |name, to| motion::glide(self.of_outline(name), to, window, cx);
        let origin = point(
            glide("flag-x", flag.area.left()),
            glide("flag-y", flag.area.top()),
        );
        let mut flag = *flag;

        flag.area.origin = window.pixel_snap_point(origin);

        Some((flag, strength))
    }

    /// The name of a movement that begins anew with every outline.
    fn of_outline(&self, name: &'static str) -> ElementId {
        (name, self.arrangement.outlines).into()
    }

    /// The loupe follows the pointer at once and only glides when it changes its side.
    fn place_of_loupe(
        &self,
        pointer: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Bounds<Pixels> {
        let loupe = self.arrangement.loupe;
        let extent = Measures::new(window.scale_factor()).size();
        let area = layout::loupe_area(pointer, loupe.side, extent);
        let offset = area.origin - pointer;
        let beside = pointer
            + point(
                motion::glide("loupe-x", offset.x, window, cx),
                motion::glide("loupe-y", offset.y, window, cx),
            );
        let share = if loupe.is_docked { 1. } else { 0. };
        let share = motion::ease("loupe-dock", share, motion::QUICK, window, cx);
        // The place at the frame may change its side as well.
        let origin = loupe.dock.map_or(beside, |dock| {
            let dock = point(
                motion::glide("loupe-dock-x", dock.left(), window, cx),
                motion::glide("loupe-dock-y", dock.top(), window, cx),
            );

            beside + (dock - beside) * share
        });
        let screen = Bounds::new(Point::default(), window.viewport_size());

        // On its way to the other side it lags behind a quick hand, but never beyond an edge.
        layout::on_display(Bounds::new(origin, extent), screen)
    }

    fn flag(&self, scene: &Scene) -> Option<Named> {
        let (flag, strength) = scene.flag?;
        let (label, _) = self.arrangement.flag.as_ref()?;
        let (label, color) = (Rc::clone(label), scene.color);

        Some(
            plate("region-size", flag.area)
                .spoken(label.words.clone())
                .unheard()
                .opacity(strength * scene.arrival)
                .child(whole(move |bounds, window, cx| {
                    label.paint(bounds, flag.side, color, window, cx);
                })),
        )
    }

    fn loupe(&self, scene: &Scene, cx: &App) -> Option<Named> {
        let desk = self.desk.read(cx);
        let picture = desk.picture(self.screen)?.clone();
        let (area, pixel) = (scene.loupe?, self.arrangement.pixel?);
        let (extent, color) = (scene.grid.extent(), scene.color);
        let reading = Reading {
            pixel: Some(pixel),
            frame: self.arrangement.frame.map(|(frame, _)| (frame, color)),
            copied: desk.copied().cloned(),
        };
        let position = format!("Position {}, {}", pixel.x, pixel.y);
        let words = loupe::exact_color(&picture, extent, pixel).map_or_else(
            || position.clone(),
            |(_, name)| format!("{position}, color {name}"),
        );

        Some(
            plate("region-loupe", area)
                .spoken(words)
                .unheard()
                .opacity(scene.arrival)
                .child(whole(move |bounds, window, cx| {
                    Loupe {
                        picture: &picture,
                        extent,
                        reading: &reading,
                    }
                    .paint(bounds, &cx.tk(), window, cx);
                })),
        )
    }

    /// The current lesson, and the last one while it leaves.
    fn lessons(
        &self,
        scene: &Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let desk = self.desk.read(cx);
        // It is measured before it is needed, so that everything can avoid it at once.
        let measured = desk
            .lesson(cx)
            .or_else(|| self.hint.get().is_none().then_some(Lesson::Begin));
        let (current, clarity) = motion::swap("lesson", self.arrangement.lesson, window, cx);
        let mut plates = Vec::new();

        for lesson in Lesson::ALL {
            let is_current = current == Some(lesson);

            if !is_current && measured != Some(lesson) {
                continue;
            }

            let opacity = if is_current { clarity } else { 0. };
            let plate = lesson
                .plate(self.desk.read(cx), cx)
                .opacity(opacity * scene.arrival);
            let plate = if measured == Some(lesson) {
                plate.on_prepaint(self.measure_hint(cx))
            } else {
                plate
            };

            plates.push(
                hint::row(self.foot)
                    .id(lesson.id())
                    .child(plate)
                    .into_any_element(),
            );
        }

        plates
    }

    /// Report where the instruction lies, so that nothing crosses it.
    fn measure_hint(
        &self,
        cx: &Context<Self>,
    ) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static + use<> {
        let (place, overlay) = (Rc::clone(&self.hint), cx.weak_entity());

        move |bounds, window, cx| {
            if place.replace(Some(bounds)) != Some(bounds) {
                window.defer(cx, move |window, cx| {
                    let _ = overlay.update(cx, |overlay, cx| overlay.arrange(window, cx));
                });
            }
        }
    }

    /// The picture with everything that is drawn on it.
    fn desktop(&self, scene: &Scene, cx: &App) -> impl IntoElement + use<> {
        let desk = self.desk.clone();
        let number = self.screen;
        let picture = desk.read(cx).picture(number).cloned();
        let (screen, arrival, shade, color) =
            (scene.screen, scene.arrival, scene.shade, scene.color);
        let (frame, extents, offered, pixel) =
            (scene.frame, scene.extents, scene.offered, scene.pixel);
        let lights = frame
            .map(|area| (area, 1.))
            .into_iter()
            .chain(offered)
            .map(|(area, strength)| Light { area, strength })
            .collect::<Vec<_>>();
        let flagged = self
            .arrangement
            .frame
            .zip(scene.flag)
            .filter(|(_, (flag, _))| flag.side != Side::Loose)
            .map(|((_, open), (flag, _))| (open.x < 0, flag.side == Side::Below));
        let hint = self.arrangement.lesson.and_then(|_| self.hint.get());
        let taken = [scene.flag.map(|(flag, _)| flag.area), scene.loupe, hint]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();

        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                if let Some(picture) = picture {
                    let _ =
                        window.paint_image(bounds, bounds, Corners::default(), picture, 0, false);
                }

                scene::shade(screen, &lights, shade * arrival, window);

                if let Some((area, strength)) = offered {
                    scene::outline(area, screen, color.opacity(strength * arrival), window);
                }

                if let Some(pixel) = pixel {
                    crosshair(pixel, screen, &taken, arrival, window);
                }

                if let Some(frame) = frame {
                    let color = color.opacity(arrival);

                    scene::extents(frame, screen, color.opacity(extents), window);
                    scene::frame(frame, screen, flagged, color, window);
                }

                listen(&desk, number, window);
            },
        )
        .absolute()
        .size_full()
    }
}

/// Something that lies on the picture and paints itself.
fn plate(id: &'static str, area: Bounds<Pixels>) -> Named {
    div()
        .id(id)
        .test_support()
        .absolute()
        .left(area.left())
        .top(area.top())
        .w(area.size.width)
        .h(area.size.height)
}

fn whole(paint: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| paint(bounds, window, cx),
    )
    .size_full()
}
