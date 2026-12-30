//! Step one: what happens to new captures, and the host if they are uploaded.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, Orientation, ParentElement as _, Pixels, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    base::MotionReveal,
    canvas,
    component::{button::Button, h_flex, tooltip::Tooltip, v_flex},
    div, point,
    prelude::FluentBuilder as _,
    px, rems,
};
use sharer::upload::UploaderKind;

use super::{
    SetupView, Wish,
    choice::{Card, GAP, INSET, LINE, answer, chosen, mark, more, surface},
    draft::{Draft, Occasion},
};
use crate::{
    app::{desktop::Desktop, shell},
    ui::{
        assets::Lucide,
        changes::Setting,
        hosts::{
            Connection, HostDraft, HostField, NOT_STATED, WITH_CONNECTION, WITHOUT_ACCOUNT,
            choices, facts, guide,
        },
        motion,
        number::float,
        theme::{Palette as _, TypeRoles as _, layout},
        widgets::{
            actions::{icon, plate, quiet_line},
            field::Field,
            heading::{page_heading, section_heading},
            note::caution,
            radio::{self, Choice, MARK},
            scroll::CLEAR,
            spoken::{Spoken as _, text},
        },
        window::show_setting,
        words::by_system,
    },
};

/// Height of a host in the list without its outline. Its name and one line fit.
const ROW: gpui_kit::Rems = rems(2.75);
/// Room above a name whose host is chosen, because there is an edge now.
const ROOM_ABOVE: Pixels = px(4.);
/// Room beside the list for shadows and focus rings, which the reveal would cut off.
const BLEED: Pixels = px(8.);
/// After so many frames without a change a part counts as open. A reveal first has to be measured.
const STILL: u8 = 4;

const WHERE: &str = "Where should captures go?";
const HERE: &str = by_system("Keep captures on this Mac", "Keep captures on this PC");

/// What the first step keeps apart from the controller's draft.
#[derive(Debug)]
pub(super) struct Answers {
    /// The cards: stay here, and upload.
    cards: [FocusHandle; 2],
    /// Chooses another folder. The setup leads here if nothing can be saved in the first one.
    pub folder: FocusHandle,
    hosts: [FocusHandle; UploaderKind::AVAILABLE.len()],
    /// Hosts that need an account are listed although none of them is chosen.
    shows_all: bool,
    /// The fields for a header are open although it is empty.
    shows_header: bool,
    /// The host that "Upload every capture" stands for.
    ///
    /// One that has closed stays here. No other host is suggested for it, so one has to be chosen.
    pub suggested: UploaderKind,
    /// What opens at the moment. It is cleared as soon as all of it is in view.
    pursuit: Rc<Cell<Option<Pursuit>>>,
}

/// The column scrolls along with a part of it that opens.
#[derive(Clone, Copy, Debug)]
struct Pursuit {
    part: Opening,
    /// Height of the part, and how far the column could scroll in the last frame.
    extent: (Pixels, Pixels),
    /// For how many frames nothing has grown.
    still: u8,
}

/// A part of the list that opens below what was pressed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Opening {
    /// All of them, after somebody has asked for uploads.
    Hosts,
    /// Why nothing can be saved in the chosen folder.
    Folder,
    /// The limits and fields of the host that was chosen.
    Host(UploaderKind),
    /// The hosts that want a key or an address.
    Others,
    /// The header that an own server can ask for.
    Header,
}

impl Answers {
    pub(super) fn new(suggested: UploaderKind, cx: &mut Context<SetupView>) -> Self {
        Self {
            cards: [cx.focus_handle(), cx.focus_handle()],
            folder: cx.focus_handle(),
            hosts: UploaderKind::AVAILABLE.map(|_| cx.focus_handle()),
            shows_all: false,
            shows_header: false,
            pursuit: Rc::default(),
            suggested,
        }
    }

    /// The controller has filled its draft anew. Nothing of the last one is suggested or open.
    pub(super) fn begin(&mut self, suggested: UploaderKind) {
        self.suggested = suggested;
        self.shows_all = false;
        self.shows_header = false;
        self.pursuit.set(None);
    }

    /// Bring a part into view, and keep it there while it opens.
    pub(super) fn lead_to(&self, part: Opening) {
        self.pursuit.set(Some(Pursuit {
            part,
            extent: Default::default(),
            still: 0,
        }));
    }

    /// Where the first step begins: on the answer that is chosen.
    ///
    /// Enter then goes on. On the other card it would first change the answer.
    pub(super) const fn first(&self, uploads: bool) -> &FocusHandle {
        let [here, upload] = &self.cards;

        if uploads { upload } else { here }
    }

    pub(super) fn host(&self, kind: UploaderKind) -> &FocusHandle {
        // Every host that is listed can be chosen, so it has its place in the list.
        &self.hosts[UploaderKind::AVAILABLE
            .iter()
            .position(|other| *other == kind)
            .unwrap_or_default()]
    }

    fn focuses(&self, hosts: &[UploaderKind]) -> Vec<FocusHandle> {
        hosts.iter().map(|host| self.host(*host).clone()).collect()
    }
}

impl SetupView {
    pub(super) fn destination(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (title, introduction) = match self.draft.occasion {
            Occasion::FirstRun => (WHERE, "You can change this at any time."),

            Occasion::Restart => (WHERE, "Nothing changes until you save."),

            Occasion::Reset => (
                "Reset settings",
                "Where should captures go from now on? The next step shows everything that changes.",
            ),
        };
        // They also belong to the button "Upload", whose host can be chosen without uploads.
        let share = if self.draft.host.is_some() { 1. } else { 0. };
        let share = motion::ease("setup-hosts-height", share, motion::REVEAL, window, cx);
        let hosts = revealed(self.draft.host.is_some(), share).map(|share| {
            let hosts = div()
                .px(BLEED)
                .pb(BLEED)
                .child(self.hosts(window, cx))
                .into_any_element();

            div()
                .relative()
                .mx(-BLEED)
                .child(MotionReveal::new("setup-hosts-reveal", share, hosts))
                .child(self.follow_opening(Opening::Hosts))
        });

        v_flex()
            .items_stretch()
            .child(page_heading("setup-title", title))
            .child(
                div()
                    .mt(px(4.))
                    .t_body()
                    .text_color(cx.tk().ink_2)
                    .child(introduction),
            )
            .child(self.cards(window, cx))
            .children(self.draft.saves.then(|| self.folder(cx)))
            .children(hosts)
    }

    /// Put the cursor where the host that was just pressed needs something.
    pub(super) fn fill_in(&self, window: &mut Window, cx: &mut Context<Self>) {
        let missing = HostDraft::Setup
            .connection(self.desktop.read(cx))
            .problem()
            .and_then(|problem| problem.field);

        if let (Some(field), Some(host)) = (missing, self.draft.host) {
            self.answers.lead_to(Opening::Host(host));
            self.fields
                .update(cx, |fields, cx| fields.begin(field, window, cx));
        }
    }

    fn cards(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let uploads = self.draft.uploads;
        let suggested = self.answers.suggested;
        let [here_focus, upload_focus] = &self.answers.cards;
        let here = Card {
            id: "setup-local",
            title: HERE,
            detail: "Nothing is uploaded unless you ask.".into(),
            is_chosen: !uploads,
            place: 0,
        };
        let here = card(here, here_focus, window, cx, move |_, cx| {
            decide(false, suggested, cx);
        });
        let upload = Card {
            id: "setup-upload",
            title: "Upload every capture",
            detail: self.draft.upload_sentence().into(),
            is_chosen: uploads,
            place: 1,
        };
        let upload = card(upload, upload_focus, window, cx, move |_, cx| {
            decide(true, suggested, cx);
        });

        v_flex()
            .id("setup-destination")
            .role(Role::RadioGroup)
            .aria_label("New captures")
            .aria_orientation(Orientation::Vertical)
            .aria_size_of_set(self.answers.cards.len())
            .on_key_down(cx.listener(Self::walk_cards))
            .items_stretch()
            .mt(px(16.))
            .gap(px(8.))
            .child(here)
            .child(upload)
    }

    fn walk_cards(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = radio::walk(event, &self.answers.cards, window) else {
            return;
        };

        self.answers.cards[next].focus(window, cx);
        decide(next == 1, self.answers.suggested, cx);
        cx.stop_propagation();
    }

    /// Where captures are saved. Both answers save them, so it stands below both.
    fn folder(&self, cx: &Context<Self>) -> Div {
        let t = cx.tk();
        let folder = &self.draft.folder;
        let path = folder.path.clone();
        let (label, spoken) = if folder.error.is_some() {
            ("Choose another\u{2026}", "Choose another capture folder")
        } else {
            ("Change\u{2026}", "Change capture folder")
        };
        let name = div()
            .id("setup-folder-name")
            .test_support()
            .spoken(folder.path.clone())
            .t_small()
            .text_color(t.ink_2)
            .text_ellipsis_middle()
            .child(folder.name.clone())
            .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx));
        let words = v_flex()
            .flex_1()
            .min_w_0()
            .items_stretch()
            .child(div().t_row().child("Saved in"))
            .child(name);
        let change = plate("setup-folder-change", label, cx)
            .accessibility_label(spoken)
            .track_focus(&self.answers.folder)
            .on_click(|_, _, cx| shell::act(cx, Desktop::choose_setup_folder));
        let sign = if folder.error.is_some() {
            icon(Lucide::CircleAlert).text_color(t.danger)
        } else {
            icon(Lucide::FolderOpen).text_color(t.ink_2)
        };

        let row = h_flex()
            .items_start()
            .gap(GAP)
            .child(
                h_flex()
                    .flex_none()
                    .justify_center()
                    .w(MARK)
                    .h(rems(1.25))
                    .child(sign),
            )
            .child(words)
            .child(div().flex_none().mt(px(3.)).child(change));
        let error = folder.error.clone().map(|reason| {
            let words = SharedString::from(format!("ShareR cannot save there. {reason}"));

            div()
                .id("setup-folder-error")
                .test_support()
                .role(Role::Alert)
                .aria_label(words.clone())
                .mt(px(3.))
                .pl(MARK + GAP)
                .t_small()
                .text_color(t.danger)
                .child(words)
        });

        // A setup that was opened again can be canceled, and the settings are there as before.
        let can_only_choose = folder.error.is_some() && !self.draft.can_cancel();
        let settings = can_only_choose.then(|| in_settings(cx));

        v_flex()
            .relative()
            .items_stretch()
            .mt(px(10.))
            .px(LINE + INSET)
            .child(row)
            .children(error)
            .children(settings)
            .child(self.follow_opening(Opening::Folder))
    }

    /// The hosts by what they need, first those that need nothing.
    fn hosts(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = cx.tk();
        let shows_all = self.shows_all();
        let listed = self.listed();
        let focuses = self.answers.focuses(&listed);
        let chosen = listed
            .iter()
            .position(|kind| self.draft.host == Some(*kind));
        let reached = radio::reached(&focuses, chosen, window);
        let share = if shows_all { 1. } else { 0. };
        let share = motion::ease("setup-more-height", share, motion::REVEAL, window, cx);
        // They are there from the first frame on, because one of them may have the focus.
        let others = (shows_all || share > 0.).then(|| {
            let rows = (WITHOUT_ACCOUNT.len()..)
                .zip(WITH_CONNECTION)
                .map(|(place, kind)| self.host(kind, place, place == reached, window, cx))
                .collect::<Vec<_>>();
            let row = ROW.to_pixels(window.rem_size()) + LINE * 2.;
            let height = row * float(WITH_CONNECTION.len()) * share;

            v_flex()
                .relative()
                .items_stretch()
                .when(share < 1., |others| others.h(height).overflow_hidden())
                .children(rows)
                .child(self.follow_opening(Opening::Others))
        });
        let first = (0..)
            .zip(WITHOUT_ACCOUNT)
            .map(|(place, kind)| self.host(kind, place, place == reached, window, cx))
            .collect::<Vec<_>>();
        let list = v_flex()
            .id("setup-hosts")
            .role(Role::RadioGroup)
            .aria_label("Host for public links")
            .aria_orientation(Orientation::Vertical)
            .aria_size_of_set(listed.len())
            .on_key_down(cx.listener(Self::walk_hosts))
            .items_stretch()
            .mt(px(4.))
            .children(first)
            .children(others);
        let button = (!shows_all).then(|| {
            more("setup-more-hosts", "More hosts, and your own server")
                .on_click(cx.listener(|setup, _, window, cx| setup.open_others(window, cx)))
        });
        let (title, remark) = host_words(&self.draft);
        let heading = h_flex()
            .items_end()
            .justify_between()
            .child(section_heading("setup-hosts-title", title))
            .child(
                div()
                    .t_small()
                    .text_color(t.ink_2)
                    .pr(LINE + INSET)
                    .child("Link lifetime"),
            );

        v_flex()
            .items_stretch()
            .pt(px(16.))
            .child(heading)
            .child(div().t_small().text_color(t.ink_2).child(remark))
            .children(self.closed_host(cx))
            .child(list)
            .children(button.map(|button| div().flex().mt(px(2.)).child(button)))
    }

    /// Whether the hosts that want a key or an address are listed. A choice is never hidden.
    fn shows_all(&self) -> bool {
        self.answers.shows_all
            || self
                .draft
                .host
                .is_some_and(|host| WITH_CONNECTION.contains(&host))
    }

    /// The hosts that can be chosen at the moment, in their order.
    fn listed(&self) -> Vec<UploaderKind> {
        let others = self.shows_all().then_some(WITH_CONNECTION);

        WITHOUT_ACCOUNT
            .into_iter()
            .chain(others.into_iter().flatten())
            .collect()
    }

    /// The arrow keys only pass by, and so the focus stays among the hosts.
    fn walk_hosts(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let listed = self.listed();
        let Some(next) = radio::walk(event, &self.answers.focuses(&listed), window) else {
            return;
        };

        self.answers.host(listed[next]).focus(window, cx);
        choose_host(listed[next], cx);
        cx.stop_propagation();
    }

    /// Show the hosts that want a key or an address.
    fn open_others(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.answers.shows_all = true;
        self.answers.lead_to(Opening::Others);

        // The button is gone. With the keyboard one goes on at the first new host.
        // After a click nothing is focused that would answer to Enter by itself.
        let [first, ..] = WITH_CONNECTION;
        let next = if window.last_input_was_keyboard() {
            self.answers.host(first)
        } else {
            &self.focus
        };

        next.focus(window, cx);
        cx.notify();
    }

    /// Scroll along with `part` while it opens, or its end could stay below the edge.
    ///
    /// Around it more may be opening at the same time. It is over when nothing grows any more.
    fn follow_opening(&self, part: Opening) -> impl IntoElement + use<> {
        let pursuit = Rc::clone(&self.answers.pursuit);
        let [scroll, _] = &self.scrolls;
        let scroll = scroll.clone();

        canvas(
            move |bounds, window, _| {
                let Some(last) = pursuit.get().filter(|pursuit| pursuit.part == part) else {
                    return;
                };

                let view = scroll.bounds();
                let below = bounds.bottom() + CLEAR - view.bottom();
                let room = bounds.top() - CLEAR - view.top();
                // The beginning counts more than the end, and also when it lies above the edge.
                let shift = below.max(px(0.)).min(room);
                let offset = scroll.offset();
                let end = scroll.max_offset().y;

                scroll.set_offset(point(offset.x, (offset.y - shift).clamp(-end, px(0.))));

                let extent = (bounds.size.height, end);
                let still = if extent == last.extent {
                    last.still + 1
                } else {
                    0
                };
                let next = Pursuit {
                    part,
                    extent,
                    still,
                };

                pursuit.set((still < STILL).then_some(next));
                window.on_next_frame(|window, _| window.refresh());
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// Say why the host of an old configuration has to be replaced.
    fn closed_host(&self, cx: &Context<Self>) -> Option<Div> {
        let host = self.draft.host.filter(|host| !host.is_available())?;
        let words = facts(host).remark?;

        Some(caution(format!("{}: {words}", host.name()), cx).mt(px(10.)))
    }

    fn host(
        &self,
        kind: UploaderKind,
        place: usize,
        is_reached: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.tk();
        let is_chosen = self.draft.host == Some(kind);
        let host = facts(kind);
        let focus = self.answers.host(kind);
        let share = chosen(host.name, is_chosen, window, cx);
        let connection = HostDraft::Setup.connection(self.desktop.read(cx));
        let time = connection.link_time(kind).words;
        let time = if time == NOT_STATED {
            "No known expiration".into()
        } else {
            time
        };
        let label = format!("{}, {}, link lifetime: {time}", host.name, host.note);
        let details = revealed(is_chosen, share).map(|share| {
            // Below the name, not below the mark.
            let details = div()
                .pl(INSET + MARK + GAP)
                .pr(INSET)
                .pt(px(2.))
                .pb(px(10.))
                .child(self.host_details(kind, &connection, window, cx))
                .into_any_element();

            MotionReveal::new((ElementId::from(host.name), "details"), share, details)
        });
        let setup = cx.weak_entity();
        let choice = Choice {
            id: host.name.into(),
            label: label.into(),
            is_chosen,
            place,
        };
        let choose = move |_: &mut Window, cx: &mut App| {
            // The setup is there as long as its hosts are.
            let _ = setup.update(cx, |setup, _| setup.wish = Some(Wish::FillIn));

            choose_host(kind, cx);
        };
        let face = answer(choice, focus, is_reached, choose)
            .h(ROW.to_pixels(window.rem_size()) + ROOM_ABOVE * share)
            .px(INSET)
            .pt(px(3.) + ROOM_ABOVE * share)
            .child(mark(share, cx))
            .child(name_and_time(host.name, host.note, time, cx));

        surface(
            (ElementId::from(host.name), "plate"),
            focus,
            is_chosen,
            window,
            cx,
        )
        .when(is_chosen, |plate| plate.bg(t.plate).shadow(t.key_shadow()))
        .child(face)
        .children(details)
        .when(is_chosen, |plate| {
            plate.child(self.follow_opening(Opening::Host(kind)))
        })
    }

    /// The limits of a host, and everything that it has to be told.
    fn host_details(
        &self,
        kind: UploaderKind,
        connection: &Connection<'_>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let host = facts(kind);
        // What the own server accepts is known to its owner.
        let limits = (kind != UploaderKind::Custom).then(|| {
            text(host.limits())
                .mb(px(-4.))
                .t_small()
                .text_color(cx.tk().ink_2)
        });
        let fields = match kind {
            UploaderKind::Litterbox => {
                let times = choices::litterbox_time(
                    "setup-litterbox-time",
                    connection.litterbox,
                    HostDraft::Setup,
                )
                .narrow(layout::is_compact(window));

                vec![Field::new(Setting::LitterboxTime.label(), times).into_any_element()]
            }

            UploaderKind::Custom => self.own_server(connection, window, cx),

            _ => {
                let page =
                    guide::key_page(kind).map(|page| in_line(page).mt(px(-8.)).into_any_element());

                HostField::key_of(kind)
                    .map(|field| self.field(field, cx))
                    .into_iter()
                    .chain(page)
                    .collect()
            }
        };

        v_flex()
            .items_stretch()
            .gap(px(12.))
            .children(limits)
            .children(fields)
    }

    fn field(&self, field: HostField, cx: &Context<Self>) -> AnyElement {
        self.fields.read(cx).field(field, cx).into_any_element()
    }

    fn own_server(
        &self,
        connection: &Connection<'_>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let unencrypted = connection
            .open_to_others()
            .map(|warning| caution(warning, cx).into_any_element());
        let lifetime = Field::new(
            Setting::Lifetime.label(),
            choices::server_lifetime(
                "setup-lifetime",
                connection.lifetime_seconds,
                HostDraft::Setup,
            )
            .narrow(layout::is_compact(window)),
        )
        .help("Your server may ignore this.");
        let is_header_open = connection.has_header() || self.answers.shows_header;
        let header = if is_header_open {
            v_flex()
                .items_stretch()
                .gap(px(12.))
                .child(text(HostField::HEADER).mb(px(-4.)).t_row())
                .child(self.field(HostField::HeaderName, cx))
                .child(self.field(HostField::HeaderValue, cx))
                .child(self.follow_opening(Opening::Header))
        } else {
            let button = quiet_line(
                "setup-header",
                Lucide::ChevronDown,
                "Send a header, such as an API key",
            )
            .on_click(cx.listener(|setup, _, window, cx| {
                setup.answers.shows_header = true;
                setup.answers.lead_to(Opening::Header);
                // The button is gone. The usual name of a header is there, and the key is not.
                setup.fields.update(cx, |fields, cx| {
                    fields.show(HostField::HeaderValue, window, cx);
                });
                cx.notify();
            }));

            in_line(button)
        };

        let address = self.fields.read(cx).address(is_header_open, cx);
        let page = in_line(guide::server_page()).mt(px(-8.));

        std::iter::once(address.into_any_element())
            .chain([page.into_any_element()])
            .chain(unencrypted)
            .chain([lifetime.into_any_element()])
            .chain([header.into_any_element()])
            .collect()
    }
}

/// The way on without a folder dialog, which not every desktop has.
fn in_settings(cx: &App) -> Div {
    const LABEL: &str = "Type a folder in Settings";
    const PRICE: &str = "This ends the setup, and nothing is uploaded unless you ask.";

    let button = quiet_line("setup-type-folder", Lucide::Settings, LABEL)
        .accessibility_label(format!("{LABEL}. {PRICE}"))
        .on_click(|_, window, cx| {
            if shell::act(cx, Desktop::type_setup_folder) {
                show_setting(Setting::Folder, window, cx);
            }
        });

    v_flex()
        .items_stretch()
        .pl(MARK + GAP)
        .child(in_line(button))
        .child(div().t_small().text_color(cx.tk().ink_2).child(PRICE))
}

/// How much of a part to show, or nothing while it is closed.
///
/// A part that opens is there from its first frame on, because the focus can already be in it.
/// The reveal of the kit leaves its content out as long as none of it is shown.
fn revealed(is_open: bool, share: f32) -> Option<f32> {
    let share = if is_open {
        share.max(f32::EPSILON)
    } else {
        share
    };

    (share > 0.).then_some(share)
}

/// What happens to new captures from now on.
///
/// To upload them is the consent. A host that is chosen later changes nothing about it.
fn decide(uploads: bool, suggested: UploaderKind, cx: &mut App) {
    shell::act(cx, |desktop| {
        let wizard = &desktop.state.wizard;
        let is_answered = wizard.draft.behavior.auto_upload_captures == uploads;
        let provider = uploads.then_some(suggested);

        // It is no new answer, so the host that was chosen for the button "Upload" stays.
        // One that still lacks something is given up, because this is the way on without it.
        // Where nothing would change, what was just said about the host stays as well.
        if is_answered && (wizard.provider == provider || desktop.setup_result().is_some()) {
            return;
        }

        desktop.edit_wizard(|wizard| {
            wizard.provider = provider;
            wizard.draft.behavior.auto_upload_captures = uploads;
        });
    });
}

fn choose_host(kind: UploaderKind, cx: &mut App) {
    shell::act(cx, |desktop| {
        desktop.edit_wizard(|wizard| wizard.provider = Some(kind));
    });
}

/// A quiet line whose icon stands on the edge of the fields.
fn in_line(button: Button) -> Div {
    div().flex().child(button.ml(-layout::OUTSET))
}

/// One of the two large answers, on a surface that shows whether it is chosen.
fn card<F>(
    card: Card,
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<SetupView>,
    choose: F,
) -> impl IntoElement + use<F>
where
    F: Fn(&mut Window, &mut App) + 'static,
{
    let t = cx.tk();
    let id = card.id;
    let is_chosen = card.is_chosen;
    let share = chosen(id, is_chosen, window, cx);
    let face = card.answer(focus, window, cx, choose);

    surface((ElementId::from(id), "plate"), focus, is_chosen, window, cx)
        .border_color(motion::mix(t.control, t.ink, share))
        .when(share > 0., |plate| plate.bg(t.plate.opacity(share)))
        .child(face)
}

/// What the hosts are for, and what to keep in mind while choosing one.
const fn host_words(draft: &Draft) -> (&'static str, &'static str) {
    if draft.uploads {
        ("Host for public links", "Do not upload anything private.")
    } else {
        (
            "Host for the Upload button",
            "Used only when you press Upload.",
        )
    }
}

/// Name and time on one line, and below what it takes to use the host.
fn name_and_time(
    name: &'static str,
    note: &'static str,
    time: SharedString,
    cx: &Context<SetupView>,
) -> Div {
    let t = cx.tk();
    let name = div()
        .flex()
        .justify_between()
        .gap(px(12.))
        .child(div().flex_none().t_row().child(name))
        .child(
            div()
                .t_small()
                .line_height(rems(1.25))
                .text_color(t.ink)
                .truncate()
                .child(time),
        );

    v_flex()
        .flex_1()
        .min_w_0()
        .items_stretch()
        .child(name)
        .child(div().t_small().text_color(t.ink_2).truncate().child(note))
}
