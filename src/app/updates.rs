//! Looking for a newer version of `ShareR`, and the way to it.
//!
//! This is the only thing that `ShareR` does on the network without a capture or a click.
//! It can be turned off, and nobody is asked before the setup is over.

use anyhow::Result;

use super::{
    desktop::{Desktop, DesktopEvent},
    launch::Opening,
    state::UpdateState,
};
use crate::update::{self, UpdateCheck};

/// Asks for the latest release, through a proxy if the first value says so.
///
/// Tests never ask anybody.
pub(super) type ReleaseCheck = fn(bool, async_channel::Sender<DesktopEvent>) -> Result<()>;

/// Ask GitHub. The answer arrives as [`DesktopEvent::Update`].
pub(super) fn ask_github(
    require_proxy: bool,
    events: async_channel::Sender<DesktopEvent>,
) -> Result<()> {
    update::spawn_check(require_proxy, move |answer| {
        let _ = events.try_send(DesktopEvent::Update(answer));
    })
}

impl Desktop {
    /// Look for a newer version once at the start, if that is wanted.
    ///
    /// Before the setup nobody could refuse it, or demand a proxy.
    /// Settings that got lost begin with the setup as well.
    pub(super) fn check_for_updates_at_start(&mut self) {
        if self.config.behavior.onboarding_complete && self.config.privacy.check_for_updates {
            self.look_for_updates();
        }
    }

    /// Somebody wants to know it now.
    pub(crate) fn check_for_updates(&mut self) {
        if self.state.update != UpdateState::Checking {
            self.state.update_requests += 1;
            self.look_for_updates();
        }
    }

    pub(super) fn receive_update(&mut self, update: UpdateCheck) {
        self.state.update = match update {
            UpdateCheck::Available(info) => UpdateState::Available {
                version: info.version,
                url: info.url,
            },

            UpdateCheck::Current => UpdateState::Current,

            UpdateCheck::NoProxy => UpdateState::NoProxy,

            UpdateCheck::Failed(error) => {
                let _ = crate::write_error(
                    &mut std::io::stderr().lock(),
                    &anyhow::anyhow!("Update check unavailable: {error}"),
                );

                UpdateState::Failed
            }
        };
    }

    pub(crate) fn open_update(&mut self) {
        if let UpdateState::Available { url, .. } = &self.state.update {
            self.open_page(&url.clone(), Opening::ReleasePage);
        }
    }

    fn look_for_updates(&mut self) {
        let require_proxy = self.require_proxy || self.config.privacy.require_tor;

        self.state.update = UpdateState::Checking;

        if let Err(error) = (self.release_check)(require_proxy, self.events.clone()) {
            self.receive_update(UpdateCheck::Failed(format!("{error:#}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Error, ErrorKind};

    use super::*;
    use crate::{app::tests::support::Fixture, update::UpdateInfo};

    const RELEASE: &str = "https://code.example/ShareR/releases/tag/v9.0.0";

    /// An answer that tells whether a proxy was demanded.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "the real one moves it to a thread"
    )]
    fn stand_in(
        require_proxy: bool,
        events: async_channel::Sender<DesktopEvent>,
    ) -> anyhow::Result<()> {
        let answer = if require_proxy {
            UpdateCheck::NoProxy
        } else {
            UpdateCheck::Current
        };

        events.try_send(DesktopEvent::Update(answer))?;
        Ok(())
    }

    /// What a start with this configuration asks for.
    fn after_a_start(change: impl FnOnce(&mut sharer::config::AppConfig)) -> UpdateState {
        let mut fixture = Fixture::with_config(change);

        fixture.desktop.release_check = stand_in;
        fixture.desktop.check_for_updates_at_start();

        if let Ok(DesktopEvent::Update(answer)) = fixture.events.try_recv() {
            fixture.desktop.receive_update(answer);
        }

        fixture.desktop.state.update.clone()
    }

    #[test]
    fn a_start_asks_only_if_that_is_wanted_and_the_setup_is_over() {
        assert_eq!(after_a_start(|_| {}), UpdateState::Current);
        assert_eq!(
            after_a_start(|config| config.privacy.check_for_updates = false),
            UpdateState::Unknown
        );
        assert_eq!(
            after_a_start(|config| config.behavior.onboarding_complete = false),
            UpdateState::Unknown,
            "a proxy may be demanded there"
        );
        assert_eq!(
            after_a_start(|config| config.privacy.require_tor = true),
            UpdateState::NoProxy
        );
    }

    #[test]
    fn it_can_be_asked_for_although_a_start_does_not() {
        let mut fixture = Fixture::with_config(|config| config.privacy.check_for_updates = false);
        let desktop = &mut fixture.desktop;

        desktop.release_check = stand_in;
        desktop.check_for_updates();
        assert_eq!(desktop.state.update, UpdateState::Checking);
        desktop.check_for_updates();
        assert_eq!(fixture.events.len(), 1, "one question at a time is enough");
    }

    #[test]
    fn a_release_page_that_does_not_open_can_be_visited_by_hand() {
        let mut fixture = Fixture::new();
        let desktop = &mut fixture.desktop;

        desktop.receive_update(UpdateCheck::Available(UpdateInfo {
            version: "9.0.0".to_owned(),
            url: RELEASE.to_owned(),
        }));
        desktop.opener = |_| Err(Error::from(ErrorKind::NotFound));
        desktop.open_update();
        fixture.wait_for_opening();
        let desktop = &mut fixture.desktop;
        let notice = desktop.state.notice.take().unwrap();

        assert!(notice.failed);
        assert!(notice.text.contains(RELEASE), "{}", notice.text);

        desktop.state.notice = Some(notice);
        desktop.opener = |url| {
            assert_eq!(url, RELEASE);

            Ok(())
        };
        desktop.open_update();
        fixture.wait_for_opening();
        assert_eq!(
            fixture.desktop.state.notice, None,
            "the page is open, so the failure is over"
        );
    }
}
