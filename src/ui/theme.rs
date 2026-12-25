//! The one place for color, type, spacing, and corner radii.
//!
//! [`Tokens`] holds the product's own semantic colors.
//! [`apply`] projects them onto the gpui-kit theme, so controls of the kit match own elements.
//! Raw color values exist only in this file.

use gpui_kit::{
    App, BoxShadow, Entity, FontFeatures, FontWeight, Global, Hsla, Pixels, Styled, Window,
    WindowAppearance, black,
    component::{ActiveTheme as _, Theme, ThemeColor, ThemeMode},
    hsla, point, px, rems, rgb,
};
use sharer::config::Appearance;

use super::{Legibility, motion};
use crate::app::{desktop::Desktop, native};

/// Text family, embedded as static cuts (400, 500, 600).
pub(crate) const SANS: &str = "Archivo";
/// Narrow cut that only sets large numerals.
pub(crate) const FIGURES: &str = "Archivo Figures";

/// All type sizes are relative to this one. It grows with the text of the system.
const REM: Pixels = px(16.);

/// Semantic colors of the current appearance, from `cx.tk()`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tokens {
    pub dark: bool,

    /// The window itself: title bar, readout, rulers, pages.
    pub chassis: Hsla,
    /// Raised surfaces: keys, buttons, dialogs.
    pub plate: Hsla,
    pub plate_hover: Hsla,
    pub plate_pressed: Hsla,
    /// Surfaces above the page: menus and slips.
    pub popover: Hsla,
    /// Fields that take input: level with the page in light, sunk in dark.
    pub well: Hsla,
    /// Hovered row, hovered control without a surface.
    pub wash: Hsla,
    /// Selected row.
    pub wash_strong: Hsla,
    /// Hovered control that may stand on any surface, and current entry of a menu.
    pub veil: Hsla,

    /// The recessed area a capture lies on. White and pale captures stand out from it.
    pub bench: Hsla,
    /// Surface of something drawn on the bench, such as an outlined display.
    pub bench_raised: Hsla,
    pub bench_line: Hsla,
    pub bench_ink: Hsla,
    /// Explanations on the bench.
    pub bench_ink_2: Hsla,

    /// Text.
    pub ink: Hsla,
    /// Explanations and facts beside the text.
    pub ink_2: Hsla,
    /// The ring around what has the keyboard focus.
    ///
    /// It is half of the ink, as in the kit, and all of it in a high contrast.
    pub focus: Hsla,
    /// Lines that divide.
    pub hairline: Hsla,
    /// Boundary of a control that has to be found.
    pub control: Hsla,

    /// The default action of a view. Neutral on purpose.
    pub primary: Hsla,
    pub primary_hover: Hsla,
    pub primary_pressed: Hsla,
    pub on_primary: Hsla,
    /// Second line on `primary`.
    pub on_primary_2: Hsla,

    /// Text that means: on this computer, or recording.
    ///
    /// Orange and cyan state a place, for what is there and for what goes there.
    /// A capture turns cyan when the host has answered with a link, and not before.
    /// A setting, and the frame of a region that is still being chosen, name the place ahead.
    /// They are cyan if new captures are uploaded to a host that is set up.
    /// Neither color is ever a decoration.
    pub local: Hsla,
    pub local_fill: Hsla,
    /// Text that means: public, there is a link. The rule for both is at `local`.
    pub public: Hsla,
    pub public_fill: Hsla,
    pub public_wash: Hsla,
    /// Text on either fill.
    pub on_fill: Hsla,

    /// Text, icons, and extents of a failure, and of actions that cannot be undone.
    pub danger: Hsla,
    pub danger_fill: Hsla,
    pub on_danger: Hsla,

    pub tick: Hsla,
    pub tick_outside: Hsla,
    /// Extent and flag of something that is measured but not captured.
    pub neutral_fill: Hsla,
    pub on_neutral: Hsla,

    switch_off: Hsla,
    /// Track of a segmented control: recessed against the chassis.
    pub track: Hsla,
    /// Whether the current entry of a menu changes places with its words.
    ///
    /// A high contrast leaves no room for a surface between black and white that both can be read on.
    inverts_entries: bool,
    /// Outline of a plate. It has to be strong enough alone where nothing throws a shadow.
    plate_edge: Hsla,
    /// Light that falls on an upper edge in the dark appearance.
    plate_light: Hsla,
    /// The same on the default action, which stands out in both appearances.
    primary_light: Hsla,
    shadow: Hsla,
}

impl Tokens {
    /// The colors of either appearance, for a picture of it.
    ///
    /// Everything else takes the current ones from `cx.tk()`.
    pub(crate) fn of(is_dark: bool) -> Self {
        if is_dark { Self::dark() } else { Self::light() }
    }

    /// A casing in warm white around a dark bench, on which pale captures stand out.
    fn light() -> Self {
        Self {
            dark: false,
            chassis: hex(0x00F4_F4F1),
            plate: hex(0x00FF_FFFF),
            plate_hover: hex(0x00F9_F9F6),
            plate_pressed: hex(0x00EC_ECE8),
            popover: hex(0x00F9_F9F6),
            well: hex(0x00FF_FFFF),
            wash: hex(0x00E9_E9E5),
            wash_strong: hex(0x00DE_DFDA),
            veil: hex(0x00E9_E9E5),
            bench: hex(0x0023_282B),
            bench_raised: hex(0x002D_3336),
            bench_line: hex(0x005A_6368),
            bench_ink: hex(0x00F1_F3F3),
            bench_ink_2: hex(0x00B4_BCC0),
            ink: hex(0x0017_191B),
            ink_2: hex(0x0053_585B),
            focus: hex(0x0017_191B).opacity(0.5),
            hairline: hex(0x00D8_D9D4),
            control: hex(0x0080_8588),
            primary: hex(0x001F_2326),
            primary_hover: hex(0x0033_393D),
            primary_pressed: hex(0x000E_1011),
            on_primary: hex(0x00FA_FAF8),
            on_primary_2: hex(0x00C2_C8CB),
            local: hex(0x00A9_3A08),
            local_fill: hex(0x00EB_5A14),
            public: hex(0x0000_6375),
            public_fill: hex(0x000A_9BB0),
            public_wash: hex(0x00DC_EEF0),
            on_fill: hex(0x0017_191B),
            danger: hex(0x00B8_0F2E),
            danger_fill: hex(0x00D8_243F),
            on_danger: hex(0x00FF_FFFF),
            tick: hex(0x005C_6265),
            tick_outside: hex(0x00B3_B7B7),
            neutral_fill: hex(0x005C_6468),
            on_neutral: hex(0x00FF_FFFF),
            switch_off: hsla(0.56, 0.04, 0.54, 1.),
            track: hex(0x00DE_DFDA),
            inverts_entries: false,
            plate_edge: hsla(0.16, 0.05, 0.2, 0.2),
            plate_light: hsla(0., 0., 1., 0.),
            primary_light: hsla(0., 0., 1., 0.16),
            shadow: hsla(0.58, 0.2, 0.12, 0.14),
        }
    }

    /// Graphite. Plates are lit from above, and depth comes from lightness.
    fn dark() -> Self {
        Self {
            dark: true,
            chassis: hex(0x0027_2A2C),
            plate: hex(0x0037_3B3E),
            plate_hover: hex(0x0040_4548),
            plate_pressed: hex(0x002F_3335),
            popover: hex(0x0037_3B3E),
            well: hex(0x001C_1F21),
            wash: hex(0x0032_3638),
            wash_strong: hex(0x003E_4346),
            // Plates and menus are lighter than a hovered row of a page.
            veil: hsla(0., 0., 1., 0.07),
            bench: hex(0x0011_1314),
            bench_raised: hex(0x001B_1E20),
            bench_line: hex(0x004B_5358),
            bench_ink: hex(0x00EE_F0F0),
            bench_ink_2: hex(0x00B2_B9BD),
            ink: hex(0x00EE_F0F0),
            ink_2: hex(0x00B2_B9BD),
            focus: hex(0x00EE_F0F0).opacity(0.5),
            hairline: hex(0x003C_4144),
            control: hex(0x0086_8E93),
            primary: hex(0x00D3_D7D8),
            primary_hover: hex(0x00E6_E9E9),
            primary_pressed: hex(0x00B9_BEC0),
            on_primary: hex(0x0017_191B),
            on_primary_2: hex(0x0045_4B4E),
            local: hex(0x00FF_9A66),
            local_fill: hex(0x00FF_7633),
            public: hex(0x005B_DBEB),
            public_fill: hex(0x0029_C6DB),
            public_wash: hex(0x0021_434A),
            on_fill: hex(0x0017_191B),
            danger: hex(0x00FF_8F99),
            danger_fill: hex(0x00D6_3A4F),
            on_danger: hex(0x00FF_FFFF),
            tick: hex(0x009E_A5A9),
            tick_outside: hex(0x0053_5A5E),
            neutral_fill: hex(0x009E_A5A9),
            on_neutral: hex(0x0017_191B),
            switch_off: hsla(0.56, 0.06, 0.42, 1.),
            track: hex(0x001C_1F21),
            inverts_entries: false,
            plate_edge: hsla(0., 0., 0., 0.5),
            plate_light: hsla(0., 0., 1., 0.09),
            primary_light: hsla(0., 0., 1., 0.55),
            shadow: hsla(0., 0., 0., 0.45),
        }
    }

    /// Black on white, for a system that is asked for a high contrast.
    fn strong_light() -> Self {
        let (black, white) = (hex(0x0000_0000), hex(0x00FF_FFFF));

        Self {
            chassis: white,
            plate: white,
            plate_hover: hex(0x00F0_F0F0),
            plate_pressed: hex(0x00D9_D9D9),
            popover: hex(0x00F0_F0F0),
            well: white,
            wash: hex(0x00D9_D9D9),
            wash_strong: hex(0x00C2_C2C2),
            veil: hex(0x00D9_D9D9),
            bench: black,
            bench_raised: hex(0x0014_1618),
            bench_line: hex(0x00BF_C6C9),
            bench_ink: white,
            bench_ink_2: white,
            ink: black,
            ink_2: black,
            focus: black,
            hairline: hex(0x0059_5F62),
            control: black,
            primary: black,
            primary_hover: hex(0x0033_3333),
            primary_pressed: hex(0x004D_4D4D),
            on_primary: white,
            on_primary_2: white,
            local: hex(0x006E_2200),
            public: hex(0x0000_3F4B),
            public_wash: hex(0x00E0_F4F6),
            on_fill: black,
            danger: hex(0x007D_0A1E),
            danger_fill: hex(0x00B3_162F),
            tick: black,
            tick_outside: hex(0x0059_5F62),
            neutral_fill: hex(0x0033_3333),
            switch_off: hex(0x0059_5F62),
            track: hex(0x0095_9595),
            inverts_entries: true,
            plate_edge: black,
            primary_light: white.opacity(0.),
            shadow: black.opacity(0.),
            ..Self::light()
        }
    }

    /// White on black, for a system that is asked for a high contrast.
    fn strong_dark() -> Self {
        let (black, white) = (hex(0x0000_0000), hex(0x00FF_FFFF));

        Self {
            chassis: black,
            plate: black,
            plate_hover: hex(0x0026_2626),
            plate_pressed: hex(0x0040_4040),
            popover: hex(0x0026_2626),
            well: black,
            wash: hex(0x003B_3B3B),
            wash_strong: hex(0x0052_5252),
            veil: hex(0x003B_3B3B),
            bench: black,
            bench_raised: hex(0x0014_1618),
            bench_line: hex(0x00BF_C6C9),
            bench_ink: white,
            bench_ink_2: white,
            ink: white,
            ink_2: white,
            focus: white,
            hairline: hex(0x00A0_A6A9),
            control: white,
            primary: white,
            primary_hover: hex(0x00D9_D9D9),
            primary_pressed: hex(0x00BF_BFBF),
            on_primary: black,
            on_primary_2: black,
            local: hex(0x00FF_B894),
            local_fill: hex(0x00FF_8A4D),
            public: hex(0x008C_EBF7),
            public_fill: hex(0x004F_D9EA),
            public_wash: hex(0x0000_343D),
            on_fill: black,
            danger: hex(0x00FF_C0C6),
            danger_fill: hex(0x00B3_162F),
            tick: white,
            tick_outside: hex(0x00A0_A6A9),
            neutral_fill: hex(0x00D9_D9D9),
            on_neutral: black,
            switch_off: hex(0x00A0_A6A9),
            track: hex(0x0059_5959),
            inverts_entries: true,
            plate_edge: white,
            plate_light: white.opacity(0.),
            primary_light: white.opacity(0.),
            shadow: black.opacity(0.),
            ..Self::dark()
        }
    }

    /// The surface and the words of the current entry of a menu.
    pub(crate) fn entry(&self, is_dangerous: bool) -> (Hsla, Hsla) {
        let words = if is_dangerous { self.danger } else { self.ink };

        if self.inverts_entries {
            (words, self.chassis)
        } else if is_dangerous {
            // The surface takes from the words what they need to be read.
            let words = motion::mix(words, self.ink, 0.15);

            (self.danger.opacity(0.12), words)
        } else {
            (self.veil, words)
        }
    }

    /// Surface and title of a window on a drawn display. Words can stand on both.
    pub(crate) fn drawn_window(&self) -> [Hsla; 2] {
        [0.2, 0.45].map(|share| motion::mix(self.bench_raised, self.bench_line, share))
    }

    /// Resting edge of a plate that can be pressed.
    ///
    /// The visible edge is the edge of the box, so a plate lines up with text and hairlines.
    pub(crate) fn key_shadow(&self) -> Vec<BoxShadow> {
        let edge = inset(shadow(self.plate_edge, 0., 0., 1.));

        if self.dark {
            // The light falls on the first line inside the edge, which covers the other half of it.
            vec![inset(shadow(self.plate_light, 2., 0., 0.)), edge]
        } else {
            vec![shadow(self.shadow.opacity(0.8), 1., 2., 0.), edge]
        }
    }

    /// The same for the default action. Its color is the edge, so only the light is left.
    pub(crate) fn primary_shadow(&self) -> Vec<BoxShadow> {
        vec![inset(shadow(self.primary_light, 1., 0., 0.))]
    }

    /// Edge of the plate behind the chosen one of several segments.
    pub(crate) fn mark_shadow(&self) -> Vec<BoxShadow> {
        vec![shadow(self.shadow, 1., 2., 0.)]
    }

    /// Shadow of something that floats over the page.
    pub(crate) fn float_shadow(&self) -> Vec<BoxShadow> {
        let blur = if self.dark { 28. } else { 24. };

        vec![
            shadow(self.shadow, 8., blur, -4.),
            shadow(self.shadow.opacity(0.7), 1., 3., 0.),
        ]
    }

    /// Edge and shadow of a menu, which lies closer to the page than a message.
    pub(crate) fn menu_shadow(&self) -> Vec<BoxShadow> {
        let edge = if self.inverts_entries {
            self.plate_edge
        } else {
            self.ink.opacity(0.1)
        };

        vec![
            shadow(edge, 0., 0., 1.),
            shadow(black().opacity(0.1), 4., 3., -1.),
            shadow(black().opacity(0.1), 2., 2., -2.),
        ]
    }

    /// Shadow of a card on the desktop, whose window ends close to it.
    pub(crate) fn lift_shadow(&self) -> Vec<BoxShadow> {
        vec![
            shadow(self.shadow, 2., 12., 0.),
            shadow(self.shadow.opacity(0.7), 1., 3., 0.),
        ]
    }
}

impl Global for Tokens {}

/// Edge of the capture on the bench: one line and a tight drop.
///
/// The line is light, because the bench is dark and so are many captures.
pub(crate) fn sheet_shadow() -> Vec<BoxShadow> {
    vec![
        shadow(hsla(0., 0., 1., 0.16), 0., 0., 1.),
        shadow(hsla(0., 0., 0., 0.5), 3., 10., 0.),
    ]
}

/// A line along the inside of something whose surface cannot change, such as a picture.
///
/// Give it to an element above the picture. An outer shadow would fill that element.
pub(crate) fn ring(color: Hsla) -> Vec<BoxShadow> {
    vec![inset(shadow(color, 0., 0., 2.))]
}

/// The ring of the keyboard focus along the inside of an element.
///
/// It is as wide as the one of the kit.
pub(crate) fn focus_inside(t: &Tokens) -> Vec<BoxShadow> {
    vec![inset(shadow(t.focus, 0., 0., 3.))]
}

/// The same around an element, which has to be opaque.
pub(crate) fn focus_outside(t: &Tokens) -> Vec<BoxShadow> {
    vec![shadow(t.focus, 0., 0., 3.)]
}

/// `cx.tk()` and the size of the text, from every context.
pub(crate) trait Palette {
    fn tk(&self) -> Tokens;

    /// Enlarge a length that holds text as much as the text.
    fn grown(&self, length: Pixels) -> Pixels;
}

impl Palette for App {
    fn tk(&self) -> Tokens {
        *self.global::<Tokens>()
    }

    fn grown(&self, length: Pixels) -> Pixels {
        grown_to(length, self.theme().font_size)
    }
}

/// Whole pixels, so that nothing gets blurred between them.
fn grown_to(length: Pixels, text: Pixels) -> Pixels {
    let share: f32 = text / REM;

    (length * share).round()
}

/// Type roles. Sizes are relative to the root size, weights belong to the role.
pub(crate) trait TypeRoles: Styled + Sized {
    /// Title of a page or a dialog.
    fn t_page(self) -> Self {
        self.text_size(rems(1.25))
            .line_height(rems(1.625))
            .font_weight(FontWeight::SEMIBOLD)
    }

    /// Name of the one thing a column is about.
    fn t_title(self) -> Self {
        self.text_size(rems(1.0625))
            .line_height(rems(1.5))
            .font_weight(FontWeight::SEMIBOLD)
    }

    /// Heading of a group of settings. It has to be found while the page is scrolled past.
    fn t_group(self) -> Self {
        self.text_size(rems(1.))
            .line_height(rems(1.375))
            .font_weight(FontWeight::SEMIBOLD)
    }

    /// Heading among facts, and the name of what is described below it.
    fn t_section(self) -> Self {
        self.text_size(rems(0.875))
            .line_height(rems(1.25))
            .font_weight(FontWeight::SEMIBOLD)
    }

    /// Label of a setting, a list row, or a place.
    fn t_row(self) -> Self {
        self.text_size(rems(0.875))
            .line_height(rems(1.25))
            .font_weight(FontWeight::MEDIUM)
    }

    /// Running text. The window sets this for everything inside it.
    fn t_body(self) -> Self {
        self.text_size(rems(0.875))
            .line_height(rems(1.25))
            .font_weight(FontWeight::NORMAL)
    }

    /// Facts and explanations, usually in `ink_2`.
    fn t_small(self) -> Self {
        self.text_size(rems(0.8125))
            .line_height(rems(1.125))
            .font_weight(FontWeight::NORMAL)
    }

    /// Values that run while one looks at them, and nothing else.
    fn t_live(self) -> Self {
        self.font_family(FIGURES)
            .text_size(rems(2.125))
            .line_height(rems(2.375))
    }
}

impl<T> TypeRoles for T where T: Styled + Sized {}

/// Corner radii by level. The bench and every picture have square corners.
pub(crate) mod radius {
    use gpui_kit::{Pixels, px};

    /// Ruler flags, tags, swatches.
    pub(crate) const FLAG: Pixels = px(3.);
    /// Buttons, fields, rows, menus.
    pub(crate) const CONTROL: Pixels = px(8.);
    /// Keys of the key bank, messages, dialogs, and panels.
    pub(crate) const PLATE: Pixels = px(10.);
}

/// Colors that belong to the system, so that nobody has to learn them again.
pub(crate) mod system {
    use gpui_kit::Hsla;

    use super::hex;

    /// The red below the pointer on the button that closes a window of Windows 11.
    pub(crate) fn close() -> Hsla {
        hex(0x00C4_2B1C)
    }

    pub(crate) fn close_pressed() -> Hsla {
        hex(0x00B4_271A)
    }
}

/// Shared edges. Everything that has to line up across pages is named here.
pub(crate) mod layout {
    use gpui_kit::{Pixels, Rems, Window, px, rems};

    use super::grown_to;

    /// Height of the title bar.
    const BAR: Pixels = px(44.);
    /// Outer margin of every page, and inner margin of every column.
    pub(crate) const EDGE: Pixels = px(16.);
    /// How far a control without a resting surface reaches beyond its column.
    ///
    /// Its icon or its words then stand on the edge, and only the hovered surface is outside.
    pub(crate) const OUTSET: Pixels = px(8.);
    /// Width of the column on the right of Capture and History.
    const READOUT: Pixels = px(276.);
    /// The column is not wider than this, however wide the window is.
    const READOUT_WIDEST: Pixels = px(360.);
    /// The share of a wide window that the column gets.
    const READOUT_SHARE: f32 = 0.22;
    const READOUT_NARROW: Pixels = px(240.);
    pub(crate) const RULER_TOP: Pixels = px(30.);
    /// Wide enough for a flag with four digits and its margin.
    pub(crate) const RULER_LEFT: Pixels = px(44.);
    /// Height of the area below the bench that holds the keys.
    const DECK: Pixels = px(76.);
    /// The same in a small window.
    const DECK_LOW: Pixels = px(66.);
    /// Distance between a message and the lower edge of the window, or a bar there.
    pub(crate) const MESSAGE: Pixels = px(24.);
    /// The time column of the history. A day with its month fits as well.
    pub(crate) const RAIL: Pixels = px(76.);
    /// A column of settings is never wider than this.
    pub(crate) const FORM: Rems = rems(38.75);
    /// Below this window width the compact arrangement applies.
    const NARROW: Pixels = px(860.);
    /// Below this window height the compact arrangement applies as well.
    const LOW: Pixels = px(560.);

    /// Enlarge a length that holds text as much as the text.
    pub(crate) fn grown(length: Pixels, window: &Window) -> Pixels {
        grown_to(length, window.rem_size())
    }

    /// Height of the title bar.
    pub(crate) fn bar_height(window: &Window) -> Pixels {
        grown(BAR, window)
    }

    /// Height of the keys, and of what stands there in the setup.
    pub(crate) fn deck_height(window: &Window) -> Pixels {
        let height = if is_compact(window) { DECK_LOW } else { DECK };

        grown(height, window)
    }

    /// Width of the readout in this window, the same on every page.
    ///
    /// It grows with a wide window, and the pictures in it as well.
    pub(crate) fn readout_width(window: &Window) -> Pixels {
        if is_compact(window) {
            return grown(READOUT_NARROW, window);
        }

        let share = window.viewport_size().width * READOUT_SHARE;

        share
            .floor()
            .min(grown(READOUT_WIDEST, window))
            .max(grown(READOUT, window))
    }

    /// Whether there is no room for things side by side.
    pub(crate) fn is_narrow(window: &Window) -> bool {
        window.viewport_size().width < grown(NARROW, window)
    }

    /// Whether the window is too small for the generous arrangement.
    pub(crate) fn is_compact(window: &Window) -> bool {
        is_narrow(window) || window.viewport_size().height < grown(LOW, window)
    }
}

/// Figures of equal width, so that running numbers do not shake.
pub(crate) fn tabular() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

/// The appearance that the system was asked for last.
struct Asked(Appearance);

impl Global for Asked {}

/// Use the appearance that the settings ask for. The draft shows at once what it would be.
pub(crate) fn follow(desktop: &Entity<Desktop>, window: &Window, cx: &mut App) {
    let appearance = desktop.read(cx).state.settings.draft.appearance;

    if !cx
        .try_global::<Asked>()
        .is_some_and(|asked| asked.0 == appearance)
    {
        cx.set_global(Asked(appearance));
        // Only macOS has this, for everything that it draws around and above the windows.
        cx.set_window_appearance(match appearance {
            Appearance::System => None,
            Appearance::Light => Some(WindowAppearance::Light),
            Appearance::Dark => Some(WindowAppearance::Dark),
        });
    }

    let mode = mode(appearance, window.appearance(), cx);

    if cx.theme().mode != mode {
        apply(mode, cx);
        native::match_frame(window, mode.is_dark());
    }
}

fn mode(appearance: Appearance, system: WindowAppearance, cx: &App) -> ThemeMode {
    match appearance {
        Appearance::System => Legibility::now(cx)
            .contrast_mode
            .unwrap_or_else(|| system.into()),

        Appearance::Light => ThemeMode::Light,

        Appearance::Dark => ThemeMode::Dark,
    }
}

/// Show everything again, because the system wants another text size or contrast.
pub(super) fn repaint(cx: &mut App) {
    let appearance = cx
        .try_global::<Asked>()
        .map_or(Appearance::System, |asked| asked.0);

    apply(mode(appearance, cx.window_appearance(), cx), cx);
    cx.refresh_windows();
}

/// The same for a new window, and after the system has changed its own appearance.
///
/// gpui gives the frame the appearance of the system then.
pub(crate) fn begin(desktop: &Entity<Desktop>, window: &Window, cx: &mut App) {
    follow(desktop, window, cx);
    native::match_frame(window, cx.tk().dark);
}

/// Switch both layers: the product tokens and the gpui-kit theme.
pub(crate) fn apply(mode: ThemeMode, cx: &mut App) {
    let wishes = Legibility::now(cx);
    let tokens = match (wishes.is_high_contrast, mode.is_dark()) {
        (false, is_dark) => Tokens::of(is_dark),
        (true, false) => Tokens::strong_light(),
        (true, true) => Tokens::strong_dark(),
    };

    cx.set_global(tokens);

    // This reloads the colors of the kit, so everything of our own has to follow it.
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        theme.font_family = SANS.into();
        theme.font_size = REM * wishes.text_scale();
        theme.radius = radius::CONTROL;
        // Segmented controls of the kit. Dialogs set their own.
        theme.radius_lg = radius::CONTROL;
        theme.shadow = true;
        theme.motion = motion::tokens();

        surfaces(&mut theme.colors, &tokens);
        buttons(&mut theme.colors, &tokens);
        controls(&mut theme.colors, &tokens);
    });
}

fn surfaces(colors: &mut ThemeColor, t: &Tokens) {
    // The kit fills controls and dialogs with `background`; the window itself is
    // painted with the chassis color by the main view.
    colors.background = t.plate;
    colors.foreground = t.ink;
    colors.muted = t.wash;
    colors.muted_foreground = t.ink_2;
    colors.accent = t.veil;
    colors.accent_foreground = t.ink;
    colors.border = t.hairline;
    colors.window_border = t.hairline;
    colors.title_bar = t.chassis;
    colors.title_bar_border = t.hairline;

    colors.popover = t.popover;
    colors.popover_foreground = t.ink;
    colors.overlay = if t.dark {
        hsla(0.58, 0.1, 0.03, 0.6)
    } else {
        hsla(0.58, 0.1, 0.12, 0.38)
    };

    colors.list = t.chassis;
    colors.list_hover = t.wash;
    colors.list_active = t.wash_strong;
    colors.list_active_border = t.wash_strong;
    colors.drop_target = t.public_wash;
}

fn buttons(colors: &mut ThemeColor, t: &Tokens) {
    colors.primary = t.primary;
    colors.primary_hover = t.primary_hover;
    colors.primary_active = t.primary_pressed;
    colors.primary_foreground = t.on_primary;
    colors.button_primary = t.primary;
    colors.button_primary_hover = t.primary_hover;
    colors.button_primary_active = t.primary_pressed;
    colors.button_primary_foreground = t.on_primary;

    colors.secondary = t.wash;
    colors.secondary_hover = t.wash_strong;
    colors.secondary_active = t.wash_strong;
    colors.secondary_foreground = t.ink;
    colors.button = t.plate;
    colors.button_hover = t.plate_hover;
    colors.button_active = t.plate_pressed;
    colors.button_foreground = t.ink;
    colors.button_secondary = t.plate;
    colors.button_secondary_hover = t.plate_hover;
    colors.button_secondary_active = t.plate_pressed;
    colors.button_secondary_foreground = t.ink;

    colors.danger = t.danger;
    colors.danger_hover = t.danger;
    colors.danger_active = t.danger;
    colors.danger_foreground = t.on_danger;
    colors.button_danger = t.danger_fill;
    colors.button_danger_hover = motion::mix(t.danger_fill, black(), 0.1);
    colors.button_danger_active = motion::mix(t.danger_fill, black(), 0.2);
    colors.button_danger_foreground = t.on_danger;

    colors.link = t.public;
    colors.link_hover = t.public;
    colors.link_active = t.public;
}

fn controls(colors: &mut ThemeColor, t: &Tokens) {
    colors.input = t.control;
    colors.ring = t.ink;
    colors.caret = t.ink;
    colors.selection = t.ink.opacity(0.22);

    colors.tab_bar_segmented = t.track;
    colors.tab_foreground = t.ink_2;
    colors.tab_active_foreground = t.ink;

    colors.switch = t.switch_off;
    colors.switch_thumb = if t.dark { t.well } else { t.plate_hover };
    colors.slider_bar = t.ink;
    colors.slider_thumb = t.plate;

    colors.scrollbar_thumb = t.ink_2.opacity(0.5);
    colors.scrollbar_thumb_hover = t.ink_2.opacity(0.8);
}

fn shadow(color: Hsla, drop: f32, blur: f32, spread: f32) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(drop)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}

/// The same inside of the element, so that it does not get larger by it.
const fn inset(shadow: BoxShadow) -> BoxShadow {
    let mut shadow = shadow;

    shadow.inset = true;
    shadow
}

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Contrast ratio as WCAG 2 defines it.
    fn contrast(one: Hsla, other: Hsla) -> f32 {
        let luminance = |color: Hsla| {
            let rgb = color.to_rgb();
            let linear = |channel: f32| {
                if channel <= 0.040_45 {
                    channel / 12.92
                } else {
                    ((channel + 0.055) / 1.055).powf(2.4)
                }
            };

            linear(rgb.b).mul_add(
                0.0722,
                linear(rgb.r).mul_add(0.2126, linear(rgb.g) * 0.7152),
            )
        };
        let (one, other) = (luminance(one), luminance(other));

        (one.max(other) + 0.05) / (one.min(other) + 0.05)
    }

    fn assert_contrast(least: f32, pairs: &[(&str, Hsla, Hsla)]) {
        for (name, color, surface) in pairs {
            let ratio = contrast(*color, *surface);

            assert!(ratio >= least, "{name}: {ratio:.2}, expected {least}");
        }
    }

    fn every() -> [Tokens; 4] {
        [
            Tokens::light(),
            Tokens::dark(),
            Tokens::strong_light(),
            Tokens::strong_dark(),
        ]
    }

    #[test]
    fn text_is_readable_on_every_surface_it_stands_on() {
        for t in every() {
            assert_contrast(
                4.5,
                &[
                    ("ink on wash", t.ink, t.wash_strong),
                    ("second ink on a selected row", t.ink_2, t.wash_strong),
                    ("second line on primary", t.on_primary_2, t.primary),
                    ("text on primary", t.on_primary, t.primary),
                    ("text on danger", t.on_danger, t.danger_fill),
                    ("local on chassis", t.local, t.chassis),
                    ("public on chassis", t.public, t.chassis),
                    ("public on its wash", t.public, t.public_wash),
                    ("danger on chassis", t.danger, t.chassis),
                    ("danger on plate", t.danger, t.plate),
                    ("local on a selected row", t.local, t.wash_strong),
                    ("public on a selected row", t.public, t.wash_strong),
                    ("danger on a selected row", t.danger, t.wash_strong),
                    ("text on a pressed plate", t.ink, t.plate_pressed),
                    ("flag of the local band", t.on_fill, t.local_fill),
                    ("flag of the public band", t.on_fill, t.public_fill),
                    ("flag of a neutral band", t.on_neutral, t.neutral_fill),
                ],
            );
        }
    }

    #[test]
    fn the_keyboard_focus_can_be_seen_everywhere() {
        let grounds = |t: Tokens| {
            [
                ("ring on the chassis", t.chassis),
                ("ring on a plate", t.plate),
                ("ring on a selected row", t.wash_strong),
            ]
        };

        for t in every() {
            // The kit gives half of its color to the ring.
            let of_the_kit = t.ink.opacity(0.5);

            for ring in [t.focus, of_the_kit] {
                let seen = grounds(t).map(|(name, ground)| (name, ground.blend(ring), ground));

                assert_contrast(3., &seen);
            }

            assert_contrast(3., &[("ring on a track", t.track.blend(t.focus), t.track)]);
        }
    }

    #[test]
    fn explanations_are_easy_to_read() {
        for t in every() {
            assert_contrast(
                5.5,
                &[
                    ("on the chassis", t.ink_2, t.chassis),
                    ("on a plate", t.ink_2, t.plate),
                    ("on a hovered row", t.ink_2, t.wash),
                    ("on the bench", t.bench_ink_2, t.bench),
                    ("on a display", t.bench_ink_2, t.bench_raised),
                    ("on a drawn window", t.bench_ink_2, t.drawn_window()[0]),
                ],
            );
            assert_contrast(4.5, &[("on its title", t.bench_ink_2, t.drawn_window()[1])]);
        }
    }

    /// WCAG calls 7 the enhanced contrast for text.
    #[test]
    fn a_high_contrast_is_one_everywhere() {
        for t in [Tokens::strong_light(), Tokens::strong_dark()] {
            assert_contrast(
                7.,
                &[
                    ("ink", t.ink, t.chassis),
                    ("ink on a selected row", t.ink, t.wash_strong),
                    ("ink on a pressed plate", t.ink, t.plate_pressed),
                    (
                        "words of the current entry of a menu",
                        t.entry(false).1,
                        t.entry(false).0,
                    ),
                    (
                        "words of a dangerous entry",
                        t.entry(true).1,
                        t.entry(true).0,
                    ),
                    ("edge of a menu", t.plate_edge, t.popover),
                    ("ink on the track of segments", t.ink, t.track),
                    ("explanations", t.ink_2, t.wash_strong),
                    ("explanations on the bench", t.bench_ink_2, t.bench_raised),
                    ("text on primary", t.on_primary, t.primary),
                    ("local", t.local, t.chassis),
                    ("public", t.public, t.chassis),
                    ("public on its wash", t.public, t.public_wash),
                    ("danger", t.danger, t.popover),
                    ("outline of a plate", t.plate_edge, t.chassis),
                    ("outline of a control", t.control, t.chassis),
                ],
            );
            assert_contrast(
                4.5,
                &[
                    // Its fill also has to stand out from black, so there is no more than this.
                    ("text on danger", t.on_danger, t.danger_fill),
                    ("lines", t.hairline, t.chassis),
                    ("lines on the bench", t.bench_line, t.bench),
                    ("switch that is off", t.switch_off, t.chassis),
                ],
            );
        }
    }

    /// The surface is enough below a pointer. The keyboard adds a ring to it.
    #[test]
    fn the_current_entry_of_a_menu_stands_out() {
        for t in every() {
            for (surface, words) in [t.entry(false), t.entry(true)] {
                let surface = t.popover.blend(surface);
                let mark = if t.inverts_entries {
                    surface
                } else {
                    surface.blend(t.focus)
                };

                assert_contrast(1.15, &[("surface", surface, t.popover)]);
                assert_contrast(3., &[("mark of the keyboard", mark, t.popover)]);
                assert_contrast(4.5, &[("words", words, surface)]);
            }
        }
    }

    #[test]
    fn graphics_that_carry_meaning_are_visible() {
        for t in every() {
            assert_contrast(
                3.,
                &[
                    ("local band", t.local_fill, t.chassis),
                    ("public band", t.public_fill, t.chassis),
                    ("outline of a control", t.control, t.chassis),
                    ("outline of a control on a plate", t.control, t.plate),
                    ("ticks", t.tick, t.chassis),
                    ("failed band", t.danger_fill, t.chassis),
                    ("local line on the bench", t.local_fill, t.bench),
                    ("public line on the bench", t.public_fill, t.bench),
                    ("failed line on the bench", t.danger_fill, t.bench),
                    ("neutral band", t.neutral_fill, t.chassis),
                ],
            );
        }
    }
}
