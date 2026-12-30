//! Small system tray menu for background uploads.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TrayAction {
    Show,
    Region,
    Recording,
    Screenshot,
    Clipboard,
    ChooseFile,
    OpenCaptureFolder,
    Quit,
}

/// A click on the icon itself, before it is known to be single or double.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TrayClick {
    Released,
    DoubleClicked,
}

/// What the user did with the icon or with its menu.
#[derive(Clone, Copy, Debug)]
pub(super) enum TrayEvent {
    Menu(TrayAction),
    Icon(TrayClick),
}

const FALLBACK_DOUBLE_CLICK_INTERVAL: Duration = Duration::from_millis(500);
#[cfg(windows)]
const MAX_SYSTEM_DOUBLE_CLICK_INTERVAL_MILLIS: u32 = 5_000;

#[cfg(windows)]
fn system_double_click_interval() -> Duration {
    let interval_millis = windows_double_click_interval_millis();

    if (1..=MAX_SYSTEM_DOUBLE_CLICK_INTERVAL_MILLIS).contains(&interval_millis) {
        return Duration::from_millis(u64::from(interval_millis));
    }

    // Invalid platform values use the conventional default.
    FALLBACK_DOUBLE_CLICK_INTERVAL
}

#[cfg(not(windows))]
const fn system_double_click_interval() -> Duration {
    // Platforms without an available native value use the conventional default.
    FALLBACK_DOUBLE_CLICK_INTERVAL
}

#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "Windows exposes the double-click interval through a parameterless Win32 API"
)]
fn windows_double_click_interval_millis() -> u32 {
    // SAFETY: GetDoubleClickTime takes no pointers and only reads the user's system setting.
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() }
}

#[derive(Clone, Copy, Debug)]
struct PendingClick {
    action: Option<TrayAction>,
    expires_at: Instant,
}

/// Tells a single click from a double click, which always opens the window.
#[derive(Debug)]
pub(super) struct ClickState {
    double_click_interval: Duration,
    pending: Option<PendingClick>,
    suppress_double_click_until: Option<Instant>,
    suppress_release_until: Option<Instant>,
}

impl ClickState {
    const fn new(double_click_interval: Duration) -> Self {
        Self {
            double_click_interval,
            pending: None,
            suppress_double_click_until: None,
            suppress_release_until: None,
        }
    }

    /// Register a click. A single one only counts once no second click followed.
    pub(super) fn clicked(
        &mut self,
        click: TrayClick,
        now: Instant,
        configured_action: Option<TrayAction>,
    ) -> Option<TrayAction> {
        match click {
            TrayClick::Released => self.released(now, configured_action),
            TrayClick::DoubleClicked => self.double_clicked(now),
        }
    }

    /// The action of a single click whose waiting time is over.
    pub(super) fn take_expired(&mut self, now: Instant) -> Option<TrayAction> {
        if self.pending.is_none_or(|pending| pending.expires_at > now) {
            return None;
        }

        self.pending.take().and_then(|pending| pending.action)
    }

    pub(super) const fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    fn released(
        &mut self,
        now: Instant,
        configured_action: Option<TrayAction>,
    ) -> Option<TrayAction> {
        if self
            .suppress_release_until
            .take_if(|deadline| now <= *deadline)
            .is_some()
        {
            return None;
        }

        self.suppress_release_until = None;

        if self
            .pending
            .is_some_and(|pending| now <= pending.expires_at)
        {
            self.pending = None;
            self.suppress_double_click_until = Some(now + self.double_click_interval);

            return Some(TrayAction::Show);
        }

        self.pending = Some(PendingClick {
            action: configured_action,
            expires_at: now + self.double_click_interval,
        });

        None
    }

    fn double_clicked(&mut self, now: Instant) -> Option<TrayAction> {
        if self
            .suppress_double_click_until
            .take_if(|deadline| now <= *deadline)
            .is_some()
        {
            return None;
        }

        self.suppress_double_click_until = None;
        self.pending = None;
        self.suppress_release_until = Some(now + self.double_click_interval);

        Some(TrayAction::Show)
    }
}

impl Default for ClickState {
    fn default() -> Self {
        Self::new(system_double_click_interval())
    }
}

const TOOLTIP: &str = "ShareR";
const RECORD: &str = "Record region";

/// The icon with and without a running recording.
#[derive(Clone, Debug)]
pub(super) struct Icons {
    pub idle: Icon,
    pub recording: Icon,
}

/// The icon and its menu. Dropping it removes both.
pub(super) struct Tray {
    icon: TrayIcon,
    icons: Icons,
    /// Starts a recording and ends it. Missing where nothing can be recorded.
    recording: Option<MenuItem>,
}

impl Tray {
    /// Create the icon on the current thread, which has to run a native event loop.
    ///
    /// `report` is called from that event loop.
    /// Without `can_record` the menu offers no recording.
    pub(super) fn create(
        icons: Icons,
        can_record: bool,
        report: impl Fn(TrayEvent) + Clone + Send + Sync + 'static,
    ) -> Result<Self> {
        const ENTRIES: [Option<(&str, TrayAction)>; 11] = [
            Some(("Show ShareR", TrayAction::Show)),
            None,
            Some(("Capture region", TrayAction::Region)),
            Some((RECORD, TrayAction::Recording)),
            Some(("Capture full screen", TrayAction::Screenshot)),
            Some(("Upload clipboard", TrayAction::Clipboard)),
            Some(("Upload file…", TrayAction::ChooseFile)),
            None,
            Some(("Open capture folder", TrayAction::OpenCaptureFolder)),
            None,
            Some(("Quit", TrayAction::Quit)),
        ];

        let native_menu = Menu::new();
        let mut recording = None;
        let mut actions = Vec::with_capacity(ENTRIES.len());
        let entries = ENTRIES.into_iter().filter(|entry| {
            can_record || entry.is_none_or(|(_, action)| action != TrayAction::Recording)
        });

        for entry in entries {
            let appended = match entry {
                Some((label, action)) => {
                    let item = MenuItem::new(label, true, None);

                    actions.push((item.id().clone(), action));

                    if action == TrayAction::Recording {
                        recording = Some(item.clone());
                    }

                    native_menu.append(&item)
                }

                None => native_menu.append(&PredefinedMenuItem::separator()),
            };

            appended.context("failed to build the tray menu")?;
        }

        let report_menu = report.clone();

        // The handlers have to exist before the first event: afterwards the crate keeps
        // collecting events in a queue that nobody reads.
        let _ = MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if let Some((_, action)) = actions.iter().find(|(id, _)| *id == event.id) {
                report_menu(TrayEvent::Menu(*action));
            }
        })));

        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } => report(TrayEvent::Icon(TrayClick::Released)),
            TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => report(TrayEvent::Icon(TrayClick::DoubleClicked)),
            _ => {}
        }));

        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(native_menu))
            .with_menu_on_left_click(false)
            .with_tooltip(TOOLTIP);
        #[cfg(target_os = "macos")]
        let icon = icon.with_icon_templated(icons.idle.clone());
        #[cfg(not(target_os = "macos"))]
        let icon = icon.with_icon(icons.idle.clone());
        let icon = icon
            .build()
            .context("failed to create the system tray icon")?;

        Ok(Self {
            icon,
            icons,
            recording,
        })
    }

    /// Say whether a recording runs, because the window may be away meanwhile.
    ///
    /// Call it on the thread that has created the icon.
    pub(super) fn show_recording(&self, is_recording: bool) {
        let (label, tooltip, icon) = if is_recording {
            (
                "Stop recording",
                "ShareR is recording",
                &self.icons.recording,
            )
        } else {
            (RECORD, TOOLTIP, &self.icons.idle)
        };

        if let Some(item) = &self.recording {
            item.set_text(label);
        }

        let icon = Some(icon.clone());
        // The menu says it as well. Not every tray can show another icon, or has a tooltip.
        #[cfg(target_os = "macos")]
        let _ = self.icon.set_icon_templated(icon);
        #[cfg(not(target_os = "macos"))]
        let _ = self.icon.set_icon(icon);
        let _ = self.icon.set_tooltip(Some(tooltip));
    }
}

impl std::fmt::Debug for Tray {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Tray").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_click_waits_exactly_the_supplied_short_interval() {
        let now = Instant::now();
        let interval = Duration::from_millis(25);
        let just_before_expiry = interval.checked_sub(Duration::from_millis(1)).unwrap();
        let mut state = ClickState::new(interval);

        assert_eq!(state.released(now, Some(TrayAction::Region)), None);
        assert_eq!(state.take_expired(now + just_before_expiry), None);
        assert!(state.has_pending());
        assert_eq!(state.take_expired(now + interval), Some(TrayAction::Region));
    }

    #[test]
    fn second_release_within_supplied_long_interval_opens_app() {
        let now = Instant::now();
        let interval = Duration::from_secs(2);
        let mut state = ClickState::new(interval);

        assert_eq!(state.released(now, Some(TrayAction::Region)), None);
        assert_eq!(
            state.released(now + Duration::from_millis(1_500), Some(TrayAction::Region)),
            Some(TrayAction::Show)
        );
        assert_eq!(state.take_expired(now + interval), None);
    }

    #[test]
    fn native_double_click_suppresses_release_for_supplied_default_interval() {
        let now = Instant::now();
        let mut state = ClickState::new(FALLBACK_DOUBLE_CLICK_INTERVAL);

        assert_eq!(state.released(now, Some(TrayAction::Region)), None);
        assert_eq!(
            state.double_clicked(now + Duration::from_millis(100)),
            Some(TrayAction::Show)
        );
        assert_eq!(
            state.released(now + Duration::from_millis(110), Some(TrayAction::Region)),
            None
        );
        assert!(!state.has_pending());
    }

    #[test]
    fn no_action_still_allows_double_click_to_open_app() {
        let now = Instant::now();
        let mut state = ClickState::new(FALLBACK_DOUBLE_CLICK_INTERVAL);

        assert_eq!(state.released(now, None), None);
        assert_eq!(
            state.released(now + Duration::from_millis(100), None),
            Some(TrayAction::Show)
        );
    }

    #[test]
    fn no_action_single_click_expires_without_an_action() {
        let now = Instant::now();
        let mut state = ClickState::new(FALLBACK_DOUBLE_CLICK_INTERVAL);

        assert_eq!(state.released(now, None), None);
        assert_eq!(
            state.take_expired(now + FALLBACK_DOUBLE_CLICK_INTERVAL),
            None
        );
        assert!(!state.has_pending());
    }
}
