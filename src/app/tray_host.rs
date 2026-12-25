//! Keeps the system tray icon alive next to the interface's event loop.

#[cfg(target_os = "linux")]
mod linux;

use anyhow::Result;

use super::desktop::DesktopEvent;
#[cfg(not(target_os = "linux"))]
use super::desktop::TrayIcon;
use crate::{
    icon::{Look, tray_icon},
    tray::{Icons, Tray, TrayEvent},
};

#[rustfmt::skip]
#[cfg(target_os = "linux")]
pub(super) use self::linux::TrayHost;

type Events = async_channel::Sender<DesktopEvent>;

/// The tray icon, for as long as the interface runs.
///
/// Lives on the main thread, whose event loop also serves the interface.
#[derive(Debug)]
#[cfg(not(target_os = "linux"))]
pub(super) struct TrayHost {
    tray: Option<Tray>,
}

#[cfg(not(target_os = "linux"))]
impl TrayHost {
    /// Create the icon and report the result as [`DesktopEvent::Tray`].
    pub(super) fn start(events: &Events, can_record: bool) -> Self {
        let (tray, icon) = match create(events, can_record) {
            Ok(tray) => (Some(tray), TrayIcon::Ready),
            Err(error) => (None, TrayIcon::Failed(format!("{error:#}"))),
        };
        let _ = events.try_send(DesktopEvent::Tray(icon));

        Self { tray }
    }

    /// Say whether a recording runs.
    pub(super) fn show_recording(&self, is_recording: bool) {
        if let Some(tray) = &self.tray {
            tray.show_recording(is_recording);
        }
    }
}

fn create(events: &Events, can_record: bool) -> Result<Tray> {
    let events = events.clone();
    let icons = Icons {
        idle: tray_icon(Look::Idle)?,
        recording: tray_icon(Look::Recording)?,
    };

    Tray::create(icons, can_record, move |event| {
        let _ = events.try_send(match event {
            TrayEvent::Menu(action) => DesktopEvent::TrayMenu(action),
            TrayEvent::Icon(click) => DesktopEvent::TrayClick(click),
        });
    })
}
