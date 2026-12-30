//! The tray of Linux desktops, which may be missing, come later, or go away.
//!
//! `AppIndicator` creates its icon in any case, and never says whether anything shows it.

use std::{sync::mpsc, time::Duration};

use anyhow::Result;
use futures_util::future::{Either, select};
use gtk::{
    gdk::{self, prelude::DisplayExtManual as _},
    gio,
    glib::{self, prelude::ToVariant as _},
};
use x11rb::{protocol::xproto::ConnectionExt as _, rust_connection::RustConnection};

use super::{Events, create};
use crate::{
    app::{
        desktop::{DesktopEvent, TrayIcon},
        native::gtk_thread,
    },
    tray::Tray,
};

/// Shows the icons of programs, or knows who does.
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
/// How often the tray is looked for after the start. Panels may need a while after a login.
const EARLY: Duration = Duration::from_millis(500);
/// How often it is looked for afterwards.
const LATER: Duration = Duration::from_secs(10);
/// How many checks have to miss the tray before it counts as missing.
const EARLY_MISSES: u32 = 20;
/// A panel that starts again is away only for a moment.
const LATER_MISSES: u32 = 2;
/// How long a question on the session bus may take.
const PATIENCE_MILLIS: i32 = 1_000;
/// How long the end of the program waits until the icon is gone.
const FAREWELL: Duration = Duration::from_millis(250);

/// The tray icon, for as long as the interface runs.
///
/// `AppIndicator` needs a GTK main loop, so the icon lives on a thread of its own.
#[derive(Debug)]
pub(in crate::app) struct TrayHost {
    /// Tells whether a recording runs. Closed to take the icon away.
    recording: async_channel::Sender<bool>,
    /// Closed as soon as the icon is gone.
    farewell: mpsc::Receiver<()>,
}

impl TrayHost {
    /// Create the icon and report as [`DesktopEvent::Tray`] what becomes of it.
    pub(in crate::app) fn start(events: &Events, can_record: bool) -> Self {
        let (recording, news) = async_channel::unbounded();
        let (gone, farewell) = mpsc::channel::<()>();
        let thread_events = events.clone();
        let started = gtk_thread::run(move |is_ready| {
            match is_ready.and_then(|()| create_icon(&thread_events, can_record)) {
                Ok(tray) => {
                    glib::MainContext::default().spawn_local(async move {
                        watch(&thread_events, &tray, &news).await;
                        drop(tray);
                        drop(gone);
                    });
                }

                Err(error) => report_failure(&thread_events, &error),
            }
        });

        if let Err(error) = started {
            report_failure(events, &error);
        }

        Self {
            recording,
            farewell,
        }
    }

    /// Say whether a recording runs.
    pub(in crate::app) fn show_recording(&self, is_recording: bool) {
        // Without an icon nobody listens.
        let _ = self.recording.try_send(is_recording);
    }
}

impl Drop for TrayHost {
    fn drop(&mut self) {
        self.recording.close();
        // The icon has a picture in a temporary folder, which goes with it.
        let _ = self.farewell.recv_timeout(FAREWELL);
    }
}

fn report_failure(events: &Events, error: &anyhow::Error) {
    let _ = events.try_send(DesktopEvent::Tray(TrayIcon::Failed(format!("{error:#}"))));
}

fn create_icon(events: &Events, can_record: bool) -> Result<Tray> {
    anyhow::ensure!(
        appindicator_available(),
        "AppIndicator runtime library is not installed"
    );

    create(events, can_record)
}

#[expect(
    unsafe_code,
    reason = "probing a known shared library is the only way to avoid an upstream loader panic"
)]
fn appindicator_available() -> bool {
    ["libayatana-appindicator3.so.1", "libappindicator3.so.1"]
        .iter()
        .any(|name| {
            // SAFETY: Names are fixed and the library handle does not escape.
            unsafe { libloading::Library::new(name).is_ok() }
        })
}

/// Look for something that shows the icon, and keep its menu up to date.
///
/// Ends as soon as `recording` is closed.
async fn watch(events: &Events, tray: &Tray, recording: &async_channel::Receiver<bool>) {
    let x11 = LegacyTray::connect();
    let mut sightings = Sightings::default();

    loop {
        let is_shown =
            has_notifier_host().await || x11.as_ref().is_some_and(LegacyTray::is_present);

        if let Some(news) = sightings.note(is_shown) {
            let _ = events.try_send(DesktopEvent::Tray(news));
        }

        let mut pause = std::pin::pin!(glib::timeout_future(sightings.pause()));

        loop {
            match select(pause.as_mut(), std::pin::pin!(recording.recv())).await {
                Either::Left(_) => break,
                Either::Right((Ok(is_recording), _)) => tray.show_recording(is_recording),
                Either::Right((Err(_), _)) => return,
            }
        }
    }
}

/// Turns repeated checks into news.
#[derive(Debug, Default)]
struct Sightings {
    /// What was told last.
    is_shown: Option<bool>,
    misses: u32,
}

impl Sightings {
    fn note(&mut self, is_shown: bool) -> Option<TrayIcon> {
        if is_shown {
            self.misses = 0;
        } else {
            self.misses = self.misses.saturating_add(1);

            let enough = if self.is_shown.is_none() {
                EARLY_MISSES
            } else {
                LATER_MISSES
            };

            if self.misses < enough {
                return None;
            }
        }

        let is_known = self.is_shown.replace(is_shown) == Some(is_shown);

        (!is_known).then_some(if is_shown {
            TrayIcon::Ready
        } else {
            TrayIcon::Unseen
        })
    }

    const fn pause(&self) -> Duration {
        if self.is_shown.is_none() {
            EARLY
        } else {
            LATER
        }
    }
}

/// Ask the session bus whether something shows the icons of programs.
///
/// This is what KDE, the extensions of GNOME, and the bars of Wayland compositors offer.
async fn has_notifier_host() -> bool {
    let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
        return false;
    };
    let ask = async |name: &str, path: &str, interface: &str, method: &str, question| {
        bus.call_future(
            Some(name),
            path,
            interface,
            method,
            Some(&question),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            PATIENCE_MILLIS,
        )
        .await
        .ok()?
        .try_child_value(0)
    };
    let has_watcher = ask(
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        (WATCHER,).to_variant(),
    )
    .await
    .and_then(|answer| answer.get::<bool>())
    .unwrap_or_default();

    // One that exists but does not answer this question still counts.
    has_watcher
        && ask(
            WATCHER,
            "/StatusNotifierWatcher",
            "org.freedesktop.DBus.Properties",
            "Get",
            (WATCHER, "IsStatusNotifierHostRegistered").to_variant(),
        )
        .await
        .and_then(|answer| answer.as_variant()?.get::<bool>())
        .unwrap_or(true)
}

/// The older kind of tray on X11, to which `AppIndicator` turns without the other one.
#[derive(Debug)]
struct LegacyTray {
    connection: RustConnection,
    selection: u32,
}

impl LegacyTray {
    fn connect() -> Option<Self> {
        if !gdk::Display::default()?.backend().is_x11() {
            return None;
        }

        let (connection, screen) = x11rb::connect(None).ok()?;
        let name = format!("_NET_SYSTEM_TRAY_S{screen}");
        let selection = connection
            .intern_atom(false, name.as_bytes())
            .ok()?
            .reply()
            .ok()?
            .atom;

        Some(Self {
            connection,
            selection,
        })
    }

    fn is_present(&self) -> bool {
        self.connection
            .get_selection_owner(self.selection)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| reply.owner != x11rb::NONE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is told after a number of equal checks in a row.
    fn news(sightings: &mut Sightings, is_shown: bool, times: u32) -> Vec<TrayIcon> {
        (0..times)
            .filter_map(|_| sightings.note(is_shown))
            .collect()
    }

    #[test]
    fn a_tray_that_is_there_is_told_once_and_at_once() {
        let mut sightings = Sightings::default();

        assert_eq!(news(&mut sightings, true, 1), [TrayIcon::Ready]);
        assert_eq!(news(&mut sightings, true, 50), []);
        assert_eq!(sightings.pause(), LATER);
    }

    #[test]
    fn a_missing_tray_gets_time_to_appear() {
        let mut sightings = Sightings::default();

        assert_eq!(news(&mut sightings, false, EARLY_MISSES - 1), []);
        assert_eq!(sightings.pause(), EARLY);
        assert_eq!(news(&mut sightings, false, 1), [TrayIcon::Unseen]);
        assert_eq!(news(&mut sightings, false, 50), []);
        // Somebody has switched one on.
        assert_eq!(news(&mut sightings, true, 1), [TrayIcon::Ready]);
    }

    #[test]
    fn a_panel_that_starts_again_is_no_news() {
        let mut sightings = Sightings::default();

        sightings.note(true);
        assert_eq!(news(&mut sightings, false, 1), []);
        assert_eq!(news(&mut sightings, true, 1), []);
        assert_eq!(
            news(&mut sightings, false, LATER_MISSES),
            [TrayIcon::Unseen]
        );
    }
}
