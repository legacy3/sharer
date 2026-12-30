//! X11 and Wayland.
//!
//! What gpui has no function for goes through a second connection to the X server.
//! That connection is safe Rust from end to end.

mod frame;
pub(in crate::app) mod gtk_thread;
mod keyboard;
mod legibility;
mod message;
mod opening;
mod slips;

use std::{
    ffi::OsString,
    os::unix::{net::UnixStream, process::CommandExt as _},
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    time::Duration,
};

use anyhow::{Context as _, Result};
use clap::ValueEnum as _;
use gpui_kit::{
    App, Application, AsyncApp, Bounds, Decorations, GraphicalEnvironment, Pixels, PlatformDisplay,
    Point, QuitMode, Window, WindowBounds, WindowDecorations, WindowHandle, WindowKind,
    WindowOptions, WindowingModes, WindowingRequest,
    layer_shell::{
        Anchor, KeyboardInteractivity, Layer, LayerShellNotSupportedError, LayerShellOptions,
    },
    point, px, size,
};
use num_traits::ToPrimitive as _;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use sharer::capture::CapturedScreen;
use uuid::Uuid;
use x11rb::{
    connection::Connection as _,
    errors::ReplyError,
    properties::{WmSizeHints, WmSizeHintsSpecification},
    protocol::{
        ErrorKind,
        randr::ConnectionExt as _,
        xproto::{
            AtomEnum, CONFIGURE_REQUEST_EVENT, ClientMessageEvent, ConfigWindow,
            ConfigureRequestEvent, ConfigureWindowAux, ConnectionExt as _, EventMask, Gravity,
            InputFocus, MapState, PropMode, StackMode, UNMAP_NOTIFY_EVENT, UnmapNotifyEvent,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

use super::{OverlayPlacement, PhysicalBounds, match_displays};
use crate::{
    app::state::Abilities,
    cli::{RendererPreference, Task},
    ui::selection::RegionOverlay,
};

pub(super) use self::legibility::legibility;
pub(in crate::app) use self::{
    frame::RecordingFrame,
    keyboard::{KeyboardWatch, held_keys},
    legibility::watch_legibility,
    message::show_message,
    opening::open_with_default_program,
};

/// Mesa's software drivers can be selected before the first driver is loaded.
pub(super) const CAN_FORCE_SOFTWARE: bool = true;

/// Set in the environment once the software drivers have been selected.
const SOFTWARE_MARKER: &str = "SHARER_SOFTWARE_RENDERER";
/// Everything that selects the software drivers.
const SOFTWARE_ENVIRONMENT: [&str; 4] = [
    "VK_DRIVER_FILES",
    "VK_ICD_FILENAMES",
    "LIBGL_ALWAYS_SOFTWARE",
    SOFTWARE_MARKER,
];
const VULKAN_DRIVER_DIRECTORIES: [&str; 2] = ["/usr/share/vulkan/icd.d", "/etc/vulkan/icd.d"];
const APP_ID: &str = "sharer";

/// How many pixels to the right of its bounds gpui creates a borderless X11 window.
const X11_POPUP_SHIFT: i32 = 2;
/// How opaque compositors draw a window, as a share of `u32::MAX`.
const OPACITY: &str = "_NET_WM_WINDOW_OPACITY";
/// Only `KWin` knows it.
const WITHOUT_ANIMATION: &str = "_KDE_NET_WM_SKIP_CLOSE_ANIMATION";
const SETTLE_ATTEMPTS: u32 = 100;
const SETTLE_INTERVAL: Duration = Duration::from_millis(10);
/// How often to look at what the window manager made of a returned window.
const COMEBACK_CHECKS: u32 = 30;
const ATTENTION: &str = "_NET_WM_STATE_DEMANDS_ATTENTION";
/// Says who asks for something.
///
/// Window managers follow a program only where they see fit, but they always follow a pager.
const FROM_PAGER: u32 = 2;
/// Where a window belongs that is shown on every virtual desktop.
const EVERY_DESKTOP: u32 = u32::MAX;

/// Create the application for the display server that answers.
///
/// # Errors
///
/// Returns an error when there is no usable graphical session.
/// gpui itself would panic, or keep running without showing anything.
pub(in crate::app) fn application(renderer: RendererPreference) -> Result<Application> {
    if renderer == RendererPreference::Software && !draws_in_software() {
        // Only returns when the program could not be replaced.
        let error = software_rendering_command(std::env::args_os().skip(1))?.exec();

        return Err(error).context("failed to restart with the software renderer");
    }

    Ok(
        gpui_kit::platform::linux(WindowingModes::WAYLAND | WindowingModes::X11)
            .with_windowing(WindowingRequest::Windowed(usable_environment()?))
            .with_quit_mode(QuitMode::Explicit),
    )
}

/// What the system says about this process, line by line.
pub(in crate::app) fn process_status() -> String {
    std::fs::read_to_string("/proc/self/status").unwrap_or_default()
}

fn draws_in_software() -> bool {
    std::env::var_os(SOFTWARE_MARKER).is_some()
}

/// This program with an environment that only offers Mesa's software drivers.
///
/// gpui has no switch of its own, and the driver loaders read the environment only once.
/// The process therefore replaces itself before any driver is loaded.
fn software_rendering_command(arguments: impl IntoIterator<Item = OsString>) -> Result<Command> {
    let program = std::env::current_exe().context("failed to locate the running program")?;
    let mut command = Command::new(program);

    if let Some(name) = std::env::args_os().next() {
        command.arg0(name);
    }

    // Without a software Vulkan driver, hiding the others makes wgpu fall back to OpenGL.
    let driver = software_vulkan_driver(&VULKAN_DRIVER_DIRECTORIES)
        .unwrap_or_else(|| PathBuf::from("/nonexistent.json"));

    let [driver_files, driver_files_before, library, marker] = SOFTWARE_ENVIRONMENT;

    command
        .args(arguments)
        .env(driver_files, &driver)
        .env(driver_files_before, &driver)
        .env(library, "1")
        .env(marker, "1");

    Ok(command)
}

/// Find Mesa's software driver for the architecture of this program.
///
/// Systems with 32-bit libraries describe it once per architecture.
fn software_vulkan_driver(directories: &[impl AsRef<Path>]) -> Option<PathBuf> {
    directories
        .iter()
        .filter_map(|directory| std::fs::read_dir(directory).ok())
        .flatten()
        .filter_map(|entry| {
            let path = entry.ok()?.path();

            Some((software_driver_rank(&path)?, path))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, path)| path)
}

/// How well a driver description fits, lowest first; `None` for any other file.
fn software_driver_rank(path: &Path) -> Option<u8> {
    let name = path.file_name()?.to_str()?;
    let architecture = name.strip_prefix("lvp_icd")?.strip_suffix(".json")?;

    Some(match architecture.strip_prefix('.') {
        Some(std::env::consts::ARCH) => 0,
        // Some distributions only name the architecture of the 32-bit driver.
        None => 1,
        Some(_) => 2,
    })
}

/// Whether another start may open the window that this one cannot open.
pub(in crate::app) fn can_retry_in_software(renderer: RendererPreference) -> bool {
    renderer == RendererPreference::Auto && !draws_in_software()
}

/// Start again with the software driver.
///
/// Returns only when that is not possible.
/// It begins with the action that is `owed`.
pub(in crate::app) fn retry_in_software(owed: Option<Task>) {
    let arguments = arguments_of_retry(std::env::args_os().skip(1), owed);

    if let Ok(mut command) = software_rendering_command(arguments) {
        // The process keeps running this program if it cannot be replaced.
        let _ = command.exec();
    }
}

/// What to start with once more after no window could open.
///
/// The next attempt shows its window, because somebody has just asked for one.
/// Only an action that has not happened yet comes before that, also if another start wants it.
/// The clipboard has something else by now, and nobody wants that uploaded as well.
fn arguments_of_retry(
    arguments: impl IntoIterator<Item = OsString>,
    owed: Option<Task>,
) -> Vec<OsString> {
    let mut arguments = arguments.into_iter();
    let mut kept = owed
        .and_then(|task| task.to_possible_value())
        .map(|task| format!("--start={}", task.get_name()).into())
        .into_iter()
        .collect::<Vec<_>>();

    while let Some(argument) = arguments.next() {
        if argument == "--start" {
            // The action itself comes next.
            arguments.next();
        } else if argument != "--background"
            && !argument.as_encoded_bytes().starts_with(b"--start=")
        {
            kept.push(argument);
        }
    }

    kept
}

/// What the display server lets a program do.
pub(super) fn abilities(cx: &App) -> Abilities {
    // Inside a Wayland session, an X server only hears keys that are meant for its own windows.
    let is_wayland = cx.compositor_name() == "Wayland"
        || std::env::var_os("XDG_SESSION_TYPE")
            .is_some_and(|session| session.eq_ignore_ascii_case("wayland"));

    Abilities {
        hears_shortcuts: !is_wayland,
        records: sharer::capture::ensure_recording_supported().is_ok(),
        // No compositor tells a program about the windows of others. Those for X are too few.
        knows_windows: !is_wayland,
    }
}

/// Prefer Wayland, but fall back to X11 when the compositor does not answer.
fn usable_environment() -> Result<GraphicalEnvironment> {
    let mut environment = GraphicalEnvironment::detect();

    // An inherited socket is already a connection.
    if std::env::var_os("WAYLAND_SOCKET").is_none() && !wayland_answers(&environment) {
        environment.wayland_display = None;
    }

    if is_set(environment.wayland_display.as_ref()) {
        return Ok(environment);
    }

    anyhow::ensure!(
        is_set(environment.x11_display.as_ref()),
        "no graphical session found; neither WAYLAND_DISPLAY nor DISPLAY leads to a running display server"
    );
    x11rb::connect(None).context("the X server does not answer")?;

    Ok(environment)
}

fn is_set(value: Option<&OsString>) -> bool {
    value.is_some_and(|value| !value.is_empty())
}

fn wayland_answers(environment: &GraphicalEnvironment) -> bool {
    let Some(display) = environment
        .wayland_display
        .as_ref()
        .filter(|display| !display.is_empty())
    else {
        return false;
    };
    let path = if Path::new(display).is_absolute() {
        PathBuf::from(display)
    } else {
        match environment
            .xdg_runtime_dir
            .as_ref()
            .filter(|directory| !directory.is_empty())
        {
            Some(directory) => Path::new(directory).join(display),
            None => return false,
        }
    };

    UnixStream::connect(path).is_ok()
}

/// Access to the window system, cheap to clone.
#[derive(Clone, Debug)]
pub(in crate::app) struct Native {
    /// `None` on Wayland, where a client cannot place or hide its windows.
    x11: Option<Rc<X11>>,
}

#[derive(Debug)]
struct X11 {
    connection: RustConnection,
    root: u32,
    /// Physical pixels per logical pixel, the same for all displays and fixed at start.
    scale: f32,
    blends: bool,
}

impl X11 {
    fn connect(cx: &App) -> Result<Self> {
        let (connection, screen) = x11rb::connect(None)?;
        let root = connection
            .setup()
            .roots
            .get(screen)
            .context("the X server has no screen")?;
        let logical_width = cx
            .displays()
            .first()
            .map_or(0.0, |display| display.bounds().size.width.as_f32());
        let scale = if logical_width > 0.0 {
            f32::from(root.width_in_pixels) / logical_width
        } else {
            1.0
        };
        let root = root.root;
        // Without a compositing manager a transparent window margin would turn out black.
        let name = format!("_NET_WM_CM_S{screen}");
        let manager = connection
            .intern_atom(false, name.as_bytes())?
            .reply()?
            .atom;
        let blends = connection.get_selection_owner(manager)?.reply()?.owner != x11rb::NONE;

        Ok(Self {
            connection,
            root,
            scale,
            blends,
        })
    }

    fn physical_bounds(&self, bounds: Bounds<Pixels>) -> Option<PhysicalBounds> {
        let Place { corner, extent } = Place::whole(bounds, self.scale)?;
        let (width, height) = extent?;

        Some(PhysicalBounds {
            x: corner.0,
            y: corner.1,
            width,
            height,
        })
    }

    fn atom(&self, name: &str) -> Result<u32> {
        Ok(self
            .connection
            .intern_atom(false, name.as_bytes())?
            .reply()?
            .atom)
    }

    fn is_viewable(&self, window: u32) -> bool {
        self.connection
            .get_window_attributes(window)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|attributes| attributes.map_state == MapState::VIEWABLE)
    }

    /// Whether a window belongs to another virtual desktop than the one on the screen.
    ///
    /// Mutter keeps such windows mapped, so the server calls them viewable.
    fn is_elsewhere(&self, window: u32) -> bool {
        let desktop = self.desktop(window).filter(|own| *own != EVERY_DESKTOP);
        let current = self.number(self.root, "_NET_CURRENT_DESKTOP");

        desktop.is_some_and(|own| current.is_some_and(|current| own != current))
    }

    /// The virtual desktop of a window, if the window manager has any.
    fn desktop(&self, window: u32) -> Option<u32> {
        self.number(window, "_NET_WM_DESKTOP")
    }

    /// Bring a window of another virtual desktop to the one on the screen.
    fn bring_here(&self, window: u32) -> Result<()> {
        if !self.is_elsewhere(window) {
            return Ok(());
        }

        let property = "_NET_CURRENT_DESKTOP";
        let current = self.number(self.root, property).context(property)?;
        let desktop = self.atom("_NET_WM_DESKTOP")?;
        let message = ClientMessageEvent::new(32, window, desktop, [current, FROM_PAGER, 0, 0, 0]);

        self.tell_window_manager(message)
    }

    /// Put a window in front of all others and give it the keyboard. It may be minimized.
    fn bring_to_front(&self, window: u32) -> Result<()> {
        let request = self.atom("_NET_ACTIVE_WINDOW")?;

        self.tell_window_manager(ClientMessageEvent::new(
            32,
            window,
            request,
            [FROM_PAGER, x11rb::CURRENT_TIME, 0, 0, 0],
        ))
    }

    /// Read a property that holds one number.
    fn number(&self, window: u32, name: &str) -> Option<u32> {
        let value = self
            .connection
            .get_property(
                false,
                window,
                self.atom(name).ok()?,
                AtomEnum::CARDINAL,
                0,
                1,
            )
            .ok()?
            .reply()
            .ok()?;

        value.value32()?.next()
    }

    /// The window that gets what is typed, if the server knows one.
    fn focused_window(&self) -> Option<u32> {
        /// Whatever is under the pointer gets it then.
        const POINTER_ROOT: u32 = 1;

        let focus = self.connection.get_input_focus().ok()?.reply().ok()?.focus;

        (focus > POINTER_ROOT).then_some(focus)
    }

    fn position(&self, window: u32) -> Result<(i32, i32)> {
        let origin = self
            .connection
            .translate_coordinates(window, self.root, 0, 0)?
            .reply()?;

        Ok((origin.dst_x.into(), origin.dst_y.into()))
    }

    /// Where a window lies together with its frame.
    fn bounds(&self, window: u32, (x, y): (i32, i32)) -> Result<PhysicalBounds> {
        let geometry = self.connection.get_geometry(window)?.reply()?;
        let extents = self
            .connection
            .get_property(
                false,
                window,
                self.atom("_NET_FRAME_EXTENTS")?,
                AtomEnum::CARDINAL,
                0,
                4,
            )?
            .reply()?;
        let mut extents = extents.value32().into_iter().flatten();
        // Left, right, top, and bottom. Nobody has set them where there is no frame.
        let mut next = || extents.next().unwrap_or_default();
        let (left, right, top, bottom) = (next(), next(), next(), next());

        Ok(PhysicalBounds {
            x: x.saturating_sub_unsigned(left),
            y: y.saturating_sub_unsigned(top),
            width: u32::from(geometry.width)
                .saturating_add(left)
                .saturating_add(right),
            height: u32::from(geometry.height)
                .saturating_add(top)
                .saturating_add(bottom),
        })
    }

    /// Ask the window manager not to focus the window when it appears.
    fn set_shy(&self, window: u32, is_shy: bool) -> Result<()> {
        let atom = self.atom("_NET_WM_USER_TIME")?;

        if is_shy {
            // Zero stands for a window that nobody has asked for.
            self.connection.change_property32(
                PropMode::REPLACE,
                window,
                atom,
                AtomEnum::CARDINAL,
                &[0],
            )?;
        } else {
            self.connection.delete_property(window, atom)?;
        }

        self.connection.flush()?;

        Ok(())
    }

    /// Where a hidden window belongs now, by the order that it was taken from.
    ///
    /// Whatever the user has brought to the front since then stays in front of it.
    fn surroundings(&self, window: u32, order: &[u32]) -> Option<Surroundings> {
        let (behind, above) = order.split_at(order.iter().position(|other| *other == window)?);
        let now = self.stacking().ok()?;
        let place = |window: &u32| now.iter().position(|other| other == window);
        // Whoever works with the first window behind has not had to raise it above another one.
        let in_use = self
            .focused_window()
            .filter(|window| now.iter().rev().find(|other| behind.contains(other)) == Some(window));
        let mut in_front = above[1..].iter().filter_map(place).min();
        let mut lowest = in_front;
        let mut still_behind = Vec::new();

        for other in behind.iter().rev() {
            let Some(own) = place(other) else {
                continue;
            };

            if in_use == Some(*other) || lowest.is_some_and(|lowest| own > lowest) {
                in_front = Some(in_front.map_or(own, |place| place.min(own)));
            } else {
                lowest = Some(own);
                still_behind.insert(0, *other);
            }
        }

        Some(Surroundings {
            in_front: in_front.map(|place| now[place]),
            behind: still_behind,
        })
    }

    /// All windows that the window manager knows, from the lowest to the topmost.
    fn stacking(&self) -> Result<Vec<u32>> {
        let windows = self
            .connection
            .get_property(
                false,
                self.root,
                self.atom("_NET_CLIENT_LIST_STACKING")?,
                AtomEnum::WINDOW,
                0,
                u32::MAX,
            )?
            .reply()?;

        Ok(windows.value32().into_iter().flatten().collect())
    }

    /// Ask the window manager to put a window right below another one.
    fn stand_behind(&self, window: u32, in_front: u32) -> Result<()> {
        let request = self.atom("_NET_RESTACK_WINDOW")?;

        // Xfwm4 takes no notice of the message.
        if !self.lists(self.root, "_NET_SUPPORTED", request)? {
            return self.restack(window, in_front);
        }

        let message = ClientMessageEvent::new(
            32,
            window,
            request,
            [FROM_PAGER, in_front, StackMode::BELOW.into(), 0, 0],
        );

        self.tell_window_manager(message)
    }

    /// Do the same with nothing but the core protocol, which every window manager knows.
    ///
    /// It may still decline. Nothing happens if one of the two windows is gone by now.
    fn restack(&self, window: u32, in_front: u32) -> Result<()> {
        let place = ConfigureWindowAux::new()
            .sibling(in_front)
            .stack_mode(StackMode::BELOW);

        match self.connection.configure_window(window, &place)?.check() {
            // Each window lies in a frame of its own, and only the window manager can move that.
            // ICCCM 4.1.5 asks for this message then.
            Err(ReplyError::X11Error(error)) if error.error_kind == ErrorKind::Match => self
                .tell_window_manager(ConfigureRequestEvent {
                    response_type: CONFIGURE_REQUEST_EVENT,
                    stack_mode: StackMode::BELOW,
                    sequence: 0,
                    parent: self.root,
                    window,
                    sibling: in_front,
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                    border_width: 0,
                    value_mask: ConfigWindow::SIBLING | ConfigWindow::STACK_MODE,
                }),

            Ok(()) | Err(ReplyError::X11Error(_)) => Ok(()),

            Err(error) => Err(error.into()),
        }
    }

    /// Put a window between the others again, unless it is there. Forgets whatever it corrects.
    ///
    /// Mutter first puts a window in front that appears, no matter what was asked for before.
    /// Openbox knows no place below another window, only the very bottom.
    /// If everything goes there that belongs behind, one after another, the order is right again.
    fn stand_between(&self, window: u32, surroundings: &mut Surroundings) -> Result<()> {
        let windows = self.stacking()?;
        let place = windows.iter().position(|other| *other == window);
        let (below, above) = windows.split_at(place.context("The window has no place")?);

        if let Some(in_front) = surroundings.in_front.take_if(|other| below.contains(other)) {
            self.stand_behind(window, in_front)?;
        } else if surroundings
            .behind
            .iter()
            .any(|other| above.contains(other))
        {
            let mut in_front = window;
            let there = |other: &u32| windows.contains(other);

            for other in surroundings.behind.drain(..).rev().filter(there) {
                self.stand_behind(other, in_front)?;
                in_front = other;
            }
        }

        Ok(())
    }

    /// Let the taskbar no longer point at a window. Returns whether it did.
    ///
    /// Window managers mark every window that appears without being asked for.
    /// This one has only been away for a picture, and a slip tells what came of it.
    fn calm(&self, window: u32) -> Result<bool> {
        const REMOVE: u32 = 0;

        let attention = self.atom(ATTENTION)?;
        let is_marked = self.has_state(window, attention)?;

        if is_marked {
            self.change_state(window, REMOVE, [attention, x11rb::NONE])?;
        }

        Ok(is_marked)
    }

    /// Whether the window manager says this about a window.
    fn has_state(&self, window: u32, state: u32) -> Result<bool> {
        self.lists(window, "_NET_WM_STATE", state)
    }

    /// Whether a property of a window is a list with this name in it.
    fn lists(&self, window: u32, property: &str, name: u32) -> Result<bool> {
        let names = self
            .connection
            .get_property(
                false,
                window,
                self.atom(property)?,
                AtomEnum::ATOM,
                0,
                u32::MAX,
            )?
            .reply()?;

        Ok(names
            .value32()
            .is_some_and(|mut names| names.any(|other| other == name)))
    }

    /// Whether a window is minimized. Mutter keeps it mapped then, to show it in small.
    fn is_minimized(&self, window: u32) -> bool {
        self.atom("_NET_WM_STATE_HIDDEN")
            .and_then(|hidden| self.has_state(window, hidden))
            .unwrap_or_default()
    }

    /// Ask for no animation when a window goes away, because a capture would show it.
    fn skip_animation(&self, window: u32) -> Result<()> {
        self.connection.change_property32(
            PropMode::REPLACE,
            window,
            self.atom(WITHOUT_ANIMATION)?,
            AtomEnum::CARDINAL,
            &[1],
        )?;
        self.connection.flush()?;

        Ok(())
    }

    /// Unmap a window, and let the window manager forget it.
    fn withdraw(&self, window: u32) -> Result<()> {
        // Many compositors fade a window that goes away, and a capture would still show it.
        self.connection.change_property32(
            PropMode::REPLACE,
            window,
            self.atom(OPACITY)?,
            AtomEnum::CARDINAL,
            &[0],
        )?;
        self.skip_animation(window)?;
        self.connection.unmap_window(window)?;

        // A minimized window is unmapped already. The server reports no change for it, so
        // ICCCM 4.1.4 asks for this message, or the window would stay in the taskbar.
        self.connection.send_event(
            false,
            self.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            UnmapNotifyEvent {
                response_type: UNMAP_NOTIFY_EVENT,
                sequence: 0,
                event: self.root,
                window,
                from_configure: false,
            },
        )?;
        self.connection.flush()?;

        Ok(())
    }

    /// Undo what [`X11::withdraw`] did to the look of a window.
    fn make_visible(&self, window: u32) -> Result<()> {
        for property in [OPACITY, WITHOUT_ANIMATION] {
            self.connection
                .delete_property(window, self.atom(property)?)?;
        }

        Ok(())
    }

    /// Say on which virtual desktop a window belongs that is about to appear.
    fn stand_on(&self, window: u32, desktop: u32) -> Result<()> {
        self.connection.change_property32(
            PropMode::REPLACE,
            window,
            self.atom("_NET_WM_DESKTOP")?,
            AtomEnum::CARDINAL,
            &[desktop],
        )?;

        Ok(())
    }

    /// Say where the content of a window belongs. Window managers choose a place otherwise.
    fn stand_at(&self, window: u32, place: Place) -> Result<()> {
        let Place {
            corner: (x, y),
            extent,
        } = place;
        let mut hints = WmSizeHints::get_normal_hints(&self.connection, window)?
            .reply()?
            .unwrap_or_default();

        hints.position = Some((WmSizeHintsSpecification::UserSpecified, x, y));
        hints.win_gravity = Some(Gravity::STATIC);
        hints.set_normal_hints(&self.connection, window)?;
        self.connection.configure_window(
            window,
            &ConfigureWindowAux::new()
                .x(x)
                .y(y)
                .width(extent.map(|(width, _)| width))
                .height(extent.map(|(_, height)| height)),
        )?;
        self.connection.flush()?;

        Ok(())
    }

    /// Map a window where it was.
    fn show_at(&self, window: u32, place: Place, filling: Option<Filling>) -> Result<()> {
        self.stand_at(window, place)?;
        self.connection.map_window(window)?;

        if let Some(filling) = filling {
            self.fill(window, filling)?;
        }

        self.connection.flush()?;

        Ok(())
    }

    /// Enlarge a window that is on the screen. Window managers ignore this before.
    fn fill(&self, window: u32, filling: Filling) -> Result<()> {
        const ADD: u32 = 1;

        self.change_state(window, ADD, self.states(filling)?)
    }

    /// Add up to two states to a window on the screen, or remove them.
    fn change_state(&self, window: u32, action: u32, [first, second]: [u32; 2]) -> Result<()> {
        const FROM_APPLICATION: u32 = 1;

        let state = self.atom("_NET_WM_STATE")?;

        self.tell_window_manager(ClientMessageEvent::new(
            32,
            window,
            state,
            [action, first, second, FROM_APPLICATION, 0],
        ))
    }

    fn tell_window_manager(&self, message: impl Into<[u8; 32]>) -> Result<()> {
        self.connection.send_event(
            false,
            self.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            message,
        )?;
        self.connection.flush()?;

        Ok(())
    }

    /// What window managers call it. One message can carry two states.
    fn states(&self, filling: Filling) -> Result<[u32; 2]> {
        Ok(match filling {
            Filling::WorkArea => [
                self.atom("_NET_WM_STATE_MAXIMIZED_VERT")?,
                self.atom("_NET_WM_STATE_MAXIMIZED_HORZ")?,
            ],

            Filling::Display => [self.atom("_NET_WM_STATE_FULLSCREEN")?, x11rb::NONE],
        })
    }

    fn cover(&self, window: u32, bounds: PhysicalBounds) -> Result<()> {
        let geometry = self.connection.get_geometry(window)?.reply()?;
        let actual = PhysicalBounds {
            x: geometry.x.into(),
            y: geometry.y.into(),
            width: geometry.width.into(),
            height: geometry.height.into(),
        };

        if actual != bounds {
            self.connection.configure_window(
                window,
                &ConfigureWindowAux::new()
                    .x(bounds.x)
                    .y(bounds.y)
                    .width(bounds.width)
                    .height(bounds.height),
            )?;
            self.connection.flush()?;
        }

        Ok(())
    }

    fn focus(&self, window: u32) -> Result<()> {
        self.connection
            .set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME)?;
        self.connection.flush()?;

        Ok(())
    }

    /// The displays, as far as they lie on the desktop. The pictures of them end there as well.
    fn monitors(&self) -> Result<Vec<PhysicalBounds>> {
        let desktop = self.connection.get_geometry(self.root)?.reply()?;
        let desktop = PhysicalBounds {
            x: 0,
            y: 0,
            width: desktop.width.into(),
            height: desktop.height.into(),
        };

        Ok(self
            .connection
            .randr_get_monitors(self.root, true)?
            .reply()?
            .monitors
            .into_iter()
            .filter_map(|monitor| {
                let bounds = PhysicalBounds {
                    x: monitor.x.into(),
                    y: monitor.y.into(),
                    width: monitor.width.into(),
                    height: monitor.height.into(),
                };

                bounds.within(desktop)
            })
            .collect())
    }

    /// The part of the primary display that panels leave free.
    fn work_area(&self) -> Result<PhysicalBounds> {
        let monitors = self
            .connection
            .randr_get_monitors(self.root, true)?
            .reply()?
            .monitors;
        let monitor = monitors
            .iter()
            .find(|monitor| monitor.primary)
            .or_else(|| monitors.first())
            .map(|monitor| PhysicalBounds {
                x: monitor.x.into(),
                y: monitor.y.into(),
                width: monitor.width.into(),
                height: monitor.height.into(),
            })
            .context("the X server has no monitor")?;
        let free = self
            .connection
            .get_property(
                false,
                self.root,
                self.atom("_NET_WORKAREA")?,
                AtomEnum::CARDINAL,
                0,
                4,
            )?
            .reply()?
            .value32()
            .map(Iterator::collect::<Vec<_>>);

        // One rectangle for all monitors, the first one for the first desktop.
        let Some([x, y, width, height]) = free.as_deref() else {
            return Ok(monitor);
        };
        let free = PhysicalBounds {
            x: x.to_i32().unwrap_or_default(),
            y: y.to_i32().unwrap_or_default(),
            width: *width,
            height: *height,
        };

        Ok(monitor.within(free).unwrap_or(monitor))
    }

    fn pointer(&self) -> Option<(i32, i32)> {
        let pointer = self
            .connection
            .query_pointer(self.root)
            .ok()?
            .reply()
            .ok()?;

        Some((pointer.root_x.into(), pointer.root_y.into()))
    }
}

/// The other windows on the desktop, as seen from one of them.
#[derive(Debug, Default)]
struct Surroundings {
    /// The next one in front of it, unless it was the first.
    in_front: Option<u32>,
    /// Everything behind it, from the lowest to the topmost.
    behind: Vec<u32>,
}

/// What a window fills instead of having a size of its own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Filling {
    /// It is maximized.
    WorkArea,
    /// It is in full screen.
    Display,
}

/// Where the content of a window belongs, in physical pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Place {
    corner: (i32, i32),
    /// `None` for the size that the window has.
    extent: Option<(u32, u32)>,
}

impl Place {
    fn corner(corner: Point<Pixels>, scale: f32) -> Option<Self> {
        let physical = |value: Pixels| (f32::from(value) * scale).round().to_i32();

        Some(Self {
            corner: (physical(corner.x)?, physical(corner.y)?),
            extent: None,
        })
    }

    fn whole(bounds: Bounds<Pixels>, scale: f32) -> Option<Self> {
        let physical = |value: Pixels| (f32::from(value) * scale).round().to_u32();

        Some(Self {
            extent: Some((physical(bounds.size.width)?, physical(bounds.size.height)?)),
            ..Self::corner(bounds.origin, scale)?
        })
    }
}

/// The window that had the keyboard before the overlays opened.
#[derive(Clone, Copy, Debug)]
pub(super) struct PreviousFocus(u32);

impl Native {
    pub(in crate::app) fn new(cx: &App) -> Self {
        let x11 = (cx.compositor_name() == "X11")
            .then(|| X11::connect(cx).ok())
            .flatten()
            .map(Rc::new);

        Self { x11 }
    }

    /// Whether transparent window margins show what is behind them.
    pub(in crate::app) fn can_blend(&self) -> bool {
        self.x11.as_ref().is_none_or(|x11| x11.blends)
    }

    /// The native window, or `None` where a single window cannot be hidden.
    pub(in crate::app) fn window(&self, window: &Window) -> Option<NativeWindow> {
        let x11 = self.x11.as_ref()?;

        Some(NativeWindow {
            x11: Rc::clone(x11),
            id: x11_window_id(window)?,
            scale: window.scale_factor(),
            shadow: match window.window_decorations() {
                Decorations::Client { .. } => window.client_inset().unwrap_or_default(),
                Decorations::Server => px(0.),
            },
            filling: if window.is_fullscreen() {
                Some(Filling::Display)
            } else {
                window.is_maximized().then_some(Filling::WorkArea)
            },
        })
    }

    pub(super) fn focused_window(&self) -> Option<PreviousFocus> {
        self.x11.as_ref()?.focused_window().map(PreviousFocus)
    }

    pub(super) fn restore_focus(&self, previous: PreviousFocus) {
        if let Some(x11) = &self.x11
            && x11.is_viewable(previous.0)
        {
            let _ = x11.focus(previous.0);
        }
    }

    pub(super) fn plan_overlays(
        &self,
        screens: &[CapturedScreen],
        cx: &App,
    ) -> Result<Vec<OverlayPlacement>> {
        const CHANGED: &str = "the displays changed while the desktop was captured";

        let Some(x11) = &self.x11 else {
            let displays = cx.displays();

            return screens
                .iter()
                .enumerate()
                .map(|(screen, captured)| {
                    let display = display_of(captured, &displays).context(CHANGED)?;

                    Ok(OverlayPlacement {
                        screen,
                        options: layer_options(display.id()),
                        takes_focus: true,
                        physical: PhysicalBounds::default(),
                    })
                })
                .collect();
        };
        let origins = screens
            .iter()
            .map(CapturedScreen::selector_position)
            .collect::<Vec<_>>();
        let monitors = x11.monitors()?;
        let positions = monitors
            .iter()
            .map(|monitor| (monitor.x, monitor.y))
            .collect::<Vec<_>>();
        let matches = match_displays(&origins, &positions).context(CHANGED)?;
        let focused = x11
            .pointer()
            .and_then(|pointer| {
                matches
                    .iter()
                    .position(|monitor| monitors[*monitor].contains(pointer))
            })
            .unwrap_or_default();

        Ok(matches
            .into_iter()
            .enumerate()
            .map(|(screen, monitor)| OverlayPlacement {
                screen,
                options: popup_options(monitors[monitor], x11.scale),
                takes_focus: screen == focused,
                physical: monitors[monitor],
            })
            .collect())
    }

    /// One window in full screen, on the display that the compositor chooses.
    #[expect(
        clippy::unused_self,
        reason = "the other platforms need their state here"
    )]
    pub(super) fn fallback_overlay(
        &self,
        error: &anyhow::Error,
        _cx: &App,
    ) -> Option<OverlayPlacement> {
        error.downcast_ref::<LayerShellNotSupportedError>()?;

        Some(OverlayPlacement {
            screen: 0,
            options: WindowOptions {
                window_bounds: Some(WindowBounds::Fullscreen(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(1280.0), px(720.0)),
                ))),
                titlebar: None,
                app_id: Some(APP_ID.to_owned()),
                window_decorations: Some(WindowDecorations::Client),
                inactive_frame_interval: None,
                low_power_frame_interval: None,
                ..WindowOptions::default()
            },
            takes_focus: true,
            physical: PhysicalBounds::default(),
        })
    }

    /// Finish what the window options cannot express once the overlay is on the screen.
    pub(super) async fn settle_overlay(
        &self,
        overlay: WindowHandle<RegionOverlay>,
        physical: PhysicalBounds,
        takes_focus: bool,
        cx: &mut AsyncApp,
    ) {
        // Tools of the desktop and scripts find the overlay by this name.
        let _ = overlay.update(cx, |_, window, _| {
            window.set_window_title("Select a region");
        });

        let Some(x11) = &self.x11 else {
            return show_matching_display(overlay, cx).await;
        };
        let Ok(Some(window)) = overlay.update(cx, |_, window, _| x11_window_id(window)) else {
            return;
        };

        // The keyboard can only be given to a window that the server already shows.
        for _ in 0..SETTLE_ATTEMPTS {
            if x11.is_viewable(window) {
                let _ = x11.cover(window, physical);

                if takes_focus {
                    // Window managers ignore borderless windows, so nobody else does this.
                    let _ = x11.focus(window);
                }

                return;
            }

            cx.background_executor().timer(SETTLE_INTERVAL).await;
        }
    }
}

/// Find the display that a picture shows, by its connector.
///
/// The interface makes the identity of a display from the connector.
/// Its positions are no help: some compositors report the same one for every display.
fn display_of<'a>(
    screen: &CapturedScreen,
    displays: &'a [Rc<dyn PlatformDisplay>],
) -> Option<&'a Rc<dyn PlatformDisplay>> {
    let is_named = displays.iter().any(|display| display.uuid().is_ok());

    if let Some(name) = screen.connector().filter(|_| is_named) {
        let identity = Uuid::new_v5(&Uuid::NAMESPACE_DNS, name.as_bytes());

        return displays
            .iter()
            .find(|display| display.uuid().is_ok_and(|uuid| uuid == identity));
    }

    // Older compositors give no names. Both sides count the displays in the same order then.
    numbered(displays, screen.number()?)
}

/// The display with this number in the list of the compositor.
fn numbered(
    displays: &[Rc<dyn PlatformDisplay>],
    number: usize,
) -> Option<&Rc<dyn PlatformDisplay>> {
    let mut ordered = displays.iter().collect::<Vec<_>>();

    ordered.sort_by_key(|display| u64::from(display.id()));
    ordered.get(number).copied()
}

/// On Wayland only the compositor knows which display a full-screen window ended up on.
async fn show_matching_display(overlay: WindowHandle<RegionOverlay>, cx: &mut AsyncApp) {
    for _ in 0..SETTLE_ATTEMPTS {
        let shown = overlay.update(cx, |overlay, window, cx| {
            let display = window.display(cx)?;
            let screen = overlay
                .screens()
                .iter()
                .position(|screen| display_of(screen, std::slice::from_ref(&display)).is_some());

            if let Some(screen) = screen {
                overlay.show_screen(screen, window, cx);
            }

            Some(())
        });

        if !matches!(shown, Ok(None)) {
            return;
        }

        cx.background_executor().timer(SETTLE_INTERVAL).await;
    }
}

fn logical_bounds(physical: PhysicalBounds, scale: f32) -> Bounds<Pixels> {
    let logical = |value: f32| px(value / scale);
    let coordinate = |value: i32| logical(value.to_f32().unwrap_or_default());
    let length = |value: u32| logical(value.to_f32().unwrap_or_default());

    Bounds::new(
        point(coordinate(physical.x), coordinate(physical.y)),
        size(length(physical.width), length(physical.height)),
    )
}

fn popup_options(monitor: PhysicalBounds, scale: f32) -> WindowOptions {
    let shifted = PhysicalBounds {
        x: monitor.x - X11_POPUP_SHIFT,
        ..monitor
    };

    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(logical_bounds(shifted, scale))),
        kind: WindowKind::PopUp,
        ..overlay_options()
    }
}

fn layer_options(display: gpui_kit::DisplayId) -> WindowOptions {
    WindowOptions {
        // Zero means: as far as the anchors reach.
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(0.0), px(0.0)),
        ))),
        display_id: Some(display),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "sharer-region".to_owned(),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            // Cover panels instead of being pushed aside by them.
            exclusive_zone: Some(px(-1.0)),
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
            ..LayerShellOptions::default()
        }),
        ..overlay_options()
    }
}

fn overlay_options() -> WindowOptions {
    WindowOptions {
        titlebar: None,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        app_id: Some(APP_ID.to_owned()),
        inactive_frame_interval: None,
        low_power_frame_interval: None,
        ..WindowOptions::default()
    }
}

/// The main window of the X server.
#[derive(Clone, Debug)]
pub(in crate::app) struct NativeWindow {
    x11: Rc<X11>,
    id: u32,
    /// Physical pixels per logical pixel.
    scale: f32,
    /// How wide the shadow is that the window draws around itself while it fills nothing.
    shadow: Pixels,
    filling: Option<Filling>,
}

impl NativeWindow {
    pub(in crate::app) fn is_on_screen(&self) -> bool {
        let Self { x11, id, .. } = self;

        x11.is_viewable(*id) && !x11.is_minimized(*id) && !x11.is_elsewhere(*id)
    }

    /// Whether this window has the keyboard, if the server knows a window for it.
    ///
    /// A shortcut takes the keyboard for as long as its key is held down.
    /// gpui hears of that as if the focus had moved to the window under the pointer.
    /// The server still knows who really has it.
    pub(in crate::app) fn has_keyboard(&self) -> Option<bool> {
        Some(self.x11.focused_window()? == self.id)
    }

    /// Come to the virtual desktop that the user looks at.
    ///
    /// Window managers would only let the taskbar point at a window that wants to be shown.
    /// One that `is_asked` for also comes to the front.
    pub(in crate::app) fn come_here(&self, is_asked: bool) {
        let _ = self.x11.bring_here(self.id);

        if is_asked {
            let _ = self.x11.bring_to_front(self.id);
        }
    }

    /// Where the content begins. After some changes gpui takes the frame for the desktop.
    pub(in crate::app) fn corner(&self, scale: f32) -> Option<Point<Pixels>> {
        let (x, y) = self.x11.position(self.id).ok()?;
        let logical = |value: i32| Some(px(value.to_f32()? / scale));

        Some(point(logical(x)?, logical(y)?))
    }

    /// Bring a new window to its place. The window manager has put it somewhere else.
    pub(in crate::app) fn settle(&self, place: WindowBounds, scale: f32) {
        if let Some(place) = Place::corner(place.get_bounds().origin, scale) {
            let _ = self.x11.stand_at(self.id, place);
        }

        if matches!(place, WindowBounds::Maximized(_)) {
            let _ = self.x11.fill(self.id, Filling::WorkArea);
        }
    }

    /// Finish the window of a slip. X11 cannot keep it out of a recording.
    pub(in crate::app) fn float(&self, _is_recording: bool) {
        let _ = self.x11.skip_animation(self.id);
    }

    /// X11 has no way to keep a window out of a recording.
    #[expect(clippy::unused_self, reason = "other platforms can do it")]
    pub(in crate::app) const fn shield(&self, _is_shielded: bool) {}

    /// Take the window off the screen until [`HiddenWindow::show`].
    ///
    /// Window managers forget a window that is off the screen.
    /// A maximized one has to appear at its `smaller_place` first, where it is restored to.
    /// It has no shadow then, and they add one to the size when it gets it back.
    pub(in crate::app) fn hide(self, smaller_place: Option<Bounds<Pixels>>) -> HiddenWindow {
        let position = self.x11.position(self.id).ok();
        let place = smaller_place
            .filter(|_| self.filling.is_some())
            .and_then(|bounds| Place::whole(bounds.inset(self.shadow), self.scale))
            .or_else(|| {
                position.map(|corner| Place {
                    corner,
                    extent: None,
                })
            });
        // Its frame and its place among others are only there while it is on the screen.
        let order = self.x11.stacking().unwrap_or_default();
        let desktop = self.x11.desktop(self.id);
        let bounds = position.and_then(|position| self.x11.bounds(self.id, position).ok());
        let _ = self.x11.withdraw(self.id);

        HiddenWindow {
            window: self,
            position,
            bounds,
            place,
            order,
            desktop,
        }
    }
}

/// A window that is off the screen but keeps everything it holds.
#[derive(Debug)]
pub(in crate::app) struct HiddenWindow {
    window: NativeWindow,
    position: Option<(i32, i32)>,
    /// With the frame that the window manager draws around it.
    bounds: Option<PhysicalBounds>,
    /// Where it appears again.
    place: Option<Place>,
    /// All windows from the lowest to the topmost, as far as the window manager tells.
    order: Vec<u32>,
    /// The virtual desktop it was on.
    desktop: Option<u32>,
}

impl HiddenWindow {
    /// Where the content of the window begins on the desktop, in physical pixels.
    pub(in crate::app) const fn position(&self) -> Option<(i32, i32)> {
        self.position
    }

    /// The whole window on the desktop, in physical pixels.
    pub(super) const fn bounds(&self) -> Option<PhysicalBounds> {
        self.bounds
    }

    pub(in crate::app) fn show(self) {
        let _ = self.window.x11.set_shy(self.window.id, false);

        self.appear();
    }

    /// Show the window in its old place, without taking the keyboard from another one.
    pub(in crate::app) fn show_aside(self, cx: &AsyncApp) {
        let mut comeback = self.come_back();

        cx.spawn(async move |cx| {
            for _ in 0..COMEBACK_CHECKS {
                cx.background_executor().timer(SETTLE_INTERVAL).await;

                if comeback.correct() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Ask for the old place, and tell what has to be checked afterwards.
    fn come_back(self) -> Comeback {
        let NativeWindow { x11, id, .. } = &self.window;
        let (x11, id) = (Rc::clone(x11), *id);
        let surroundings = x11.surroundings(id, &self.order).unwrap_or_default();
        let _ = x11.set_shy(id, true);

        // The user may have gone to another desktop during a recording.
        if let Some(desktop) = self.desktop {
            let _ = x11.stand_on(id, desktop);
        }

        self.appear();

        if let Some(in_front) = surroundings.in_front {
            let _ = x11.stand_behind(id, in_front);
        }

        Comeback {
            is_calm: false,
            surroundings,
            window: id,
            x11,
        }
    }

    fn appear(self) {
        let NativeWindow {
            x11, id, filling, ..
        } = self.window;
        let _ = x11.make_visible(id);
        let shown = self.place.map(|place| x11.show_at(id, place, filling));

        if !matches!(shown, Some(Ok(()))) && x11.connection.map_window(id).is_ok() {
            let _ = x11.connection.flush();
        }
    }
}

/// A window that came back unasked, until the window manager is done with it.
///
/// No window manager tells when that is.
/// Whatever it does wrong is corrected only once, because the user may want the same later.
struct Comeback {
    x11: Rc<X11>,
    window: u32,
    /// Where it belongs among the others, as far as that has not been corrected.
    surroundings: Surroundings,
    is_calm: bool,
}

impl Comeback {
    /// Correct what is wrong by now. Returns whether nothing more can be corrected.
    fn correct(&mut self) -> bool {
        let Self {
            x11,
            window,
            surroundings,
            is_calm,
        } = self;

        if !x11.is_viewable(*window) {
            return false;
        }

        // Whoever uses the window by now wants it in front.
        if x11.focused_window() == Some(*window) {
            return true;
        }

        *is_calm = *is_calm || x11.calm(*window).unwrap_or(true);

        x11.stand_between(*window, surroundings).is_err()
            || *is_calm && surroundings.behind.is_empty()
    }
}

fn x11_window_id(window: &Window) -> Option<u32> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
