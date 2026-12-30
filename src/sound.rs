//! Short-lived completion sound with no idle audio resources.

use std::time::Duration;

use anyhow::{Context as _, Result};
use rodio::{DeviceSinkBuilder, Player, Source as _, source::SineWave};

/// Both tones take 155 ms. An output that needs longer than this has stopped playing.
const PATIENCE: Duration = Duration::from_secs(5);
const STEP: Duration = Duration::from_millis(25);

pub(super) fn play_completion_async() {
    let _ = std::thread::Builder::new()
        .name("sharer-completion-sound".to_owned())
        .spawn(|| {
            let _ = play_completion();
        });
}

fn play_completion() -> Result<()> {
    let output = DeviceSinkBuilder::open_default_sink().context("no audio output is available")?;
    let player = Player::connect_new(output.mixer());

    queue_tones(&player);
    wait_until_played(&player, PATIENCE);

    Ok(())
}

fn queue_tones(player: &Player) {
    player.append(
        SineWave::new(660.0)
            .take_duration(Duration::from_millis(65))
            .amplify(0.10),
    );
    player.append(
        SineWave::new(880.0)
            .take_duration(Duration::from_millis(90))
            .amplify(0.10),
    );
}

/// Keep the output open for the tones, but not forever if nothing takes them.
fn wait_until_played(player: &Player, mut patience: Duration) {
    while !player.empty() && !patience.is_zero() {
        std::thread::sleep(STEP);
        patience = patience.saturating_sub(STEP);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_that_nothing_plays_does_not_keep_its_thread() {
        // Nobody asks the other end for samples, as an output that has stopped does not either.
        let (player, _stalled) = Player::new();

        queue_tones(&player);
        wait_until_played(&player, STEP * 4);
        assert_eq!(player.len(), 2);
    }

    #[test]
    fn a_sound_is_played_to_its_end() {
        let (player, mut output) = Player::new();

        queue_tones(&player);
        let device = std::thread::spawn(move || while output.next().is_some() {});

        wait_until_played(&player, Duration::MAX);
        assert!(player.empty());
        drop(player);
        device.join().unwrap();
    }
}
