//! The messages that float over the lower edge of a page.
//!
//! They lie inside the main view.
//! So its shortcuts work while a message has the focus, and menus and dialogs open above them.
//! The kit has notifications as well, but draws them outside, over everything.
//!
//! A message holds the focus only for whoever went there.
//! When it leaves, the focus returns to where it was before.

use gpui_kit::{
    App, BoxShadow, ClickEvent, Context, Div, ElementId, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, WeakFocusHandle, Window, canvas,
    component::{Sizable as _, h_flex},
    div, px,
};

use super::{Announced, Message, Topic, close, hold};
use crate::{
    app::{shell, state::Page},
    ui::{
        assets::Lucide,
        motion,
        theme::{Palette as _, layout, radius},
        widgets::{
            Named,
            actions::{plate, quiet_icon},
            note::Note,
        },
    },
};

/// Between two messages.
const GAP: Pixels = px(8.);
/// How far a message rises while it appears.
const WAY: Pixels = px(12.);
/// A line of the detail is still easy to read.
const WIDTH: Pixels = px(420.);

/// All messages that float at the moment, and those that are just leaving.
#[derive(Debug)]
pub(in crate::ui) struct Layer {
    /// The newest one comes last, and stands next to the edge.
    cards: Vec<Card>,
    /// What had the focus before a message got it.
    before: Option<WeakFocusHandle>,
    _announced: Subscription,
}

/// One message on the screen.
#[derive(Debug)]
struct Card {
    topic: Topic,
    /// Every message has another one, also with the same words.
    number: u64,
    message: Message,
    focus: FocusHandle,
    height: Pixels,
    /// How much of it is there while it comes and goes.
    share: f32,
    is_leaving: bool,
    is_below_pointer: bool,
    /// Somebody is busy with it, so its time does not run out.
    is_held: bool,
}

impl Layer {
    /// Show what nobody has read yet, also from a window before this one.
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut layer = Self {
            cards: Vec::new(),
            before: None,
            _announced: cx.observe_global_in::<Announced>(window, Self::follow),
        };

        layer.follow(window, cx);

        layer
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let floating = cx.global::<Announced>().floating();
        let mut had_focus = false;

        for card in &mut self.cards {
            let is_there = floating.iter().any(|(_, number, _)| *number == card.number);

            if !is_there && !card.is_leaving {
                card.is_leaving = true;
                had_focus |= card.focus.contains_focused(window, cx);
            }
        }

        for (topic, number, message) in floating {
            if self.cards.iter().any(|card| card.number == number) {
                continue;
            }

            // A new one takes the place of the old one.
            self.cards.retain(|card| card.topic != topic);
            self.cards.push(Card {
                topic,
                number,
                message,
                focus: cx.focus_handle(),
                height: px(0.),
                share: 0.,
                is_leaving: false,
                is_below_pointer: false,
                is_held: false,
            });
        }

        if had_focus {
            self.return_focus(window, cx);
        }

        cx.notify();
    }

    fn return_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.before.take().and_then(|before| before.upgrade());

        match before {
            Some(before) => before.focus(window, cx),
            // The main view knows what to do with a lost focus.
            None => window.blur(cx),
        }
    }

    /// Remember where the focus was, and let nothing leave that somebody is busy with.
    fn watch(&mut self, window: &Window, cx: &mut Context<Self>) {
        let mut has_focus = false;

        for card in &mut self.cards {
            let is_focused = card.focus.contains_focused(window, cx);
            let is_held = card.is_below_pointer || is_focused;

            has_focus |= is_focused;

            if std::mem::replace(&mut card.is_held, is_held) != is_held {
                let topic = card.topic;

                cx.defer(move |cx| hold(topic, is_held, cx));
            }
        }

        if !has_focus {
            self.before = window.focused(cx).map(|focus| focus.downgrade());
        }
    }

    /// Draw one message `lift` above the lowest place.
    fn card(card: &Card, lift: Pixels, cx: &Context<Self>) -> Named {
        let topic = card.topic;
        let number = card.number;
        let Message {
            tone,
            headline,
            detail,
            leads_to_capture,
            ..
        } = card.message.clone();
        let note = Note::new("message", tone, headline).detail(detail);
        let show = leads_to_capture.then(|| {
            plate("show-capture", "Show", cx)
                .small()
                .on_click(move |_, _, cx| {
                    close(topic, cx);
                    shell::act(cx, |desktop| desktop.show_page(Page::Capture));
                })
        });
        let dismiss = quiet_icon("close-message", Lucide::X, "Dismiss")
            .on_click(move |_, _, cx| close(topic, cx));
        let layer = cx.entity().downgrade();
        let measure = canvas(
            move |place, window, cx| {
                let is_new = layer.update(cx, |layer, _| layer.measure(number, place.size.height));

                if let Ok(true) = is_new {
                    window.request_animation_frame();
                }
            },
            |_, (), _, _| {},
        );
        let surface = surface(card.share, cx)
            .bottom(lift - WAY * (1. - card.share))
            .child(measure.absolute().inset_0())
            .child(div().flex_1().min_w_0().child(note))
            .children(show)
            .child(dismiss);

        surface
            .id(topic.id())
            .test_support()
            .track_focus(&card.focus)
            .on_hover(cx.listener(move |layer, is_over, _, cx| {
                layer.point_at(number, *is_over);
                cx.notify();
            }))
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                if super::is_escape(event) {
                    cx.stop_propagation();
                    close(topic, cx);
                }
            })
            .on_aux_click(move |event: &ClickEvent, _, cx| {
                if event.is_middle_click() {
                    close(topic, cx);
                }
            })
    }

    fn point_at(&mut self, number: u64, is_over: bool) {
        for card in &mut self.cards {
            if card.number == number {
                card.is_below_pointer = is_over;
            }
        }
    }

    /// Take over how high a message is. Returns whether that is new.
    fn measure(&mut self, number: u64, height: Pixels) -> bool {
        self.cards
            .iter_mut()
            .find(|card| card.number == number)
            .is_some_and(|card| std::mem::replace(&mut card.height, height) != height)
    }
}

impl Render for Layer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.watch(window, cx);

        self.cards.retain_mut(|card| {
            let id = ElementId::from(("message", card.number));
            let presence = motion::presence(id, !card.is_leaving, motion::REVEAL, window, cx);

            card.share = presence.progress;

            presence.should_render()
        });

        let mut drawn = Vec::new();
        let mut below = px(0.);

        // Whoever stands higher makes room for a new one, and comes down when that has left.
        for card in self.cards.iter().rev() {
            let lift = motion::glide(
                ElementId::from(("message-lift", card.number)),
                below,
                window,
                cx,
            );

            below += card.height + GAP;
            drawn.push(Self::card(card, lift, cx));
        }

        // The oldest one is the first that Tab reaches, as it stands above the others.
        drawn.reverse();

        let edge = cx.global::<Announced>().bar + layout::MESSAGE;

        h_flex()
            .absolute()
            .bottom(edge)
            .left(layout::EDGE)
            .right(layout::EDGE)
            .justify_center()
            .children(drawn)
    }
}

/// The plate of a message. `share` says how much of it is there.
fn surface(share: f32, cx: &App) -> Div {
    let t = cx.tk();
    // A plate that is still clear does not hide its own shadow. It would show as a dark slab.
    let shadow = t
        .float_shadow()
        .into_iter()
        .map(|shadow| BoxShadow {
            color: shadow.color.opacity(share.powi(3)),
            ..shadow
        })
        .collect();
    let plate = h_flex()
        .rounded(radius::PLATE)
        .border_1()
        .border_color(t.hairline)
        .bg(t.popover)
        .shadow(shadow)
        .opacity(share);

    plate
        .absolute()
        .occlude()
        .w(cx.grown(WIDTH))
        .max_w_full()
        .px(px(14.))
        .py(px(12.))
        .gap(px(12.))
}

impl Topic {
    const fn id(self) -> &'static str {
        match self {
            Self::Status => "status-message",
            Self::Notice => "notice-message",
        }
    }
}
