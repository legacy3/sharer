//! What the chosen host has to be told, and what is known about it.
//!
//! It has one place below the table. The details of two hosts trade places there.
//! A host without any setting has no heading there, only a line that belongs to the table.

use gpui_kit::{
    App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window,
    component::{h_flex, v_flex},
    div, px,
};
use sharer::upload::UploaderKind;

use super::{
    SettingsPage,
    capture::more,
    form::{BETWEEN_GROUPS, Form, edit, hint},
    host_table::HOSTS,
    presets::{common, presets},
    scroller::Target,
    unfold::{Opening, Steady, Unfold, lasting, unfold},
};
use crate::ui::{
    changes::Setting,
    hosts::{
        Facts, HostDraft, HostField,
        choices::{self, LIFETIMES},
        facts,
        guide::{self, ServerExample},
    },
    motion::motion_id,
    theme::layout,
    widgets::{
        field::Field,
        note::caution,
        setting::{SettingRow, setting_group},
    },
    words,
};

/// Where an own time begins that was "Never" before.
const FIRST_OWN_LIFETIME: u32 = 12 * 3_600;

impl SettingsPage {
    pub(super) fn chosen_host(
        &self,
        form: &Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Unfold> {
        let chosen = form.draft().uploader_kind;

        HOSTS
            .into_iter()
            .filter_map(|kind| {
                let name = facts(kind).name;
                let opening = Opening::new(motion_id("details", name), kind == chosen, window, cx);

                if !opening.is_there() {
                    return None;
                }

                // Two hosts have parts of the same name, and for a moment both are there.
                let details = self.details(kind, form, window, cx).id(name);

                Some(Unfold::new(
                    motion_id("host-details", name),
                    opening.share,
                    details,
                ))
            })
            .collect()
    }

    /// Under the name of the host, if it has to be told anything.
    fn details(
        &self,
        kind: UploaderKind,
        form: &Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Facts { name, remark, .. } = facts(kind);
        let content = match kind {
            UploaderKind::Litterbox => {
                let setting = Setting::LitterboxTime;
                let chosen = form.draft().litterbox_retention;
                let times = choices::litterbox_time(setting.id(), chosen, HostDraft::Settings);

                Some(form.row(setting, times).first().into_any_element())
            }

            UploaderKind::Custom => Some(self.own_server(form, window, cx).into_any_element()),

            _ => HostField::key_of(kind).map(|field| {
                let page =
                    guide::key_page(kind).map(|page| div().flex().child(page.ml(-layout::OUTSET)));

                self.connection_field(field, form, cx)
                    .pt(px(6.))
                    .children(page)
                    .into_any_element()
            }),
        };

        let Some(content) = content else {
            // No heading names the host here, and the list above has several.
            let remark = remark.map(|remark| hint(format!("{name}: {}", begun(remark)), cx));

            return div().pt(px(10.)).children(remark);
        };
        let remark = remark.map(|remark| hint(remark, cx));
        // A row has space around it already, and a field ends with its help.
        let gap = if HostField::key_of(kind).is_some() {
            px(10.)
        } else {
            px(2.)
        };

        let content = v_flex()
            .items_stretch()
            .gap(gap)
            .child(content)
            .children(remark);

        div()
            .pt(BETWEEN_GROUPS)
            .child(setting_group("chosen-host-title", name).child(content))
    }

    fn connection_field(&self, field: HostField, form: &Form, cx: &App) -> Div {
        place(field, self.hosts.read(cx).field(field, cx), form)
    }

    fn own_server(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let connection = form.connection();
        let warning = connection.open_to_others();
        let is_unencrypted = warning.is_some();
        let warning =
            lasting::<SharedString>("unencrypted-words", warning.map(Into::into), window, cx);
        let unencrypted = unfold("unencrypted", is_unencrypted, window, cx, |_, cx| {
            caution(warning, cx).pb(px(12.))
        });
        let is_header_open = form.all.is_open || self.shown.header;
        let address = self.hosts.read(cx).address(is_header_open, cx);
        let address = place(HostField::Address, address, form).pt(px(6.));
        let header = unfold("header", is_header_open, window, cx, |_, cx| {
            self.header(form, cx)
        });

        v_flex()
            .items_stretch()
            .child(address)
            .child(self.server_example(form, cx).pt(px(4.)).pb(px(12.)))
            .children(unencrypted)
            .child(about_header(form, is_header_open, cx))
            .children(header)
            .child(self.lifetime(form, window, cx))
    }

    fn server_example(&self, form: &Form, cx: &Context<Self>) -> Div {
        let page = cx.weak_entity();
        let example = ServerExample::new(self.shown.example, &self.answers, move |cx| {
            // The page is there as long as its lines are.
            let _ = page.update(cx, |page, cx| {
                page.shown.example = !page.shown.example;

                if page.shown.example {
                    page.unfolded(Target::ServerExample, cx);
                }

                cx.notify();
            });
        });

        form.scroller.place(Target::ServerExample, example)
    }

    /// Two equal halves, however long the lines of help are.
    fn header(&self, form: &Form, cx: &App) -> Div {
        let half = |field| self.connection_field(field, form, cx).flex_1().min_w_0();

        h_flex()
            .items_start()
            .gap(px(12.))
            .pt(px(2.))
            .pb(px(12.))
            .child(half(HostField::HeaderName))
            .child(half(HostField::HeaderValue))
    }

    fn lifetime(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let setting = Setting::Lifetime;
        let seconds = form.draft().lifetime_seconds;
        let common = common(LIFETIMES, seconds, self.inputs.has_own_lifetime);
        let words = if seconds == 0 {
            "Your server decides how long files are kept."
        } else {
            "Your server may ignore this."
        };
        let page = cx.weak_entity();
        let segments = presets(setting, LIFETIMES, common, move |time, window, cx| {
            // The page is there as long as its segments are.
            let _ = page.update(cx, |page, cx| page.choose_lifetime(time, window, cx));
        });
        let row = form.row(setting, segments).help(words);
        let exact = unfold("exact-lifetime", common.is_none(), window, cx, |_, cx| {
            let time = self
                .inputs
                .lifetime
                .controls("Delete after, up to one week", cx);

            SettingRow::new("Custom time", time)
                .help("Up to one week.")
                .first()
        });

        let area = v_flex()
            .items_stretch()
            .child(Steady::new("lifetime-row", words, row))
            .children(exact);

        form.scroller.place(setting, area)
    }

    fn choose_lifetime(&mut self, time: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.inputs.has_own_lifetime = time.is_none();
        cx.notify();

        let mut draft = self.now.settings.draft.clone();
        let seconds = time.unwrap_or(match draft.lifetime_seconds {
            0 => FIRST_OWN_LIFETIME,
            own => own,
        });

        if seconds != draft.lifetime_seconds {
            draft.lifetime_seconds = seconds;
            // Nobody has typed it, so it comes in its largest whole unit.
            self.inputs.lifetime.fill(&draft, true, window, cx);
            edit(cx, |draft| draft.lifetime_seconds = seconds);
        }

        if time.is_some() {
            return;
        }

        let number = self.inputs.lifetime.number.clone();

        self.unfolded(Setting::Lifetime, cx);
        super::type_after_click(&number, window, cx);
    }
}

fn place(field: HostField, element: Field, form: &Form) -> Div {
    let setting = Setting::Connection(field);

    form.scroller
        .place(setting, element.changed(form.is_changed(setting)))
}

/// A sentence that goes on after a colon.
fn begun(sentence: &str) -> String {
    let mut letters = sentence.chars();

    letters.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(letters).collect()
    })
}

/// Which key the server gets. Its two fields unfold below.
///
/// The value of the header is a secret and is never part of this.
fn about_header(form: &Form, is_open: bool, cx: &Context<SettingsPage>) -> Steady {
    let connection = form.connection();
    let name = words::safe(connection.header_name());
    let words = if !connection.has_header() {
        "No key is sent.".into()
    } else if name.is_empty() {
        "The header for it has no name yet.".into()
    } else if connection.has(HostField::HeaderValue) {
        format!("{name} is sent with every upload.")
    } else {
        format!("{name} has no value yet.")
    };
    let setting = Setting::Connection(HostField::HeaderValue);
    let is_changed =
        form.is_changed(setting) || form.is_changed(Setting::Connection(HostField::HeaderName));
    let row = if is_open {
        // Every field below has a mark of its own.
        SettingRow::above_fields(HostField::HEADER)
    } else {
        SettingRow::new(
            HostField::HEADER,
            more("change-header", "key or token", setting, cx),
        )
        .changed(is_changed)
    };

    Steady::new("header-row", words.clone(), row.help(words))
}
