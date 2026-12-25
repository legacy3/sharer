//! The signals with which a session of Linux ends its programs.
//!
//! Without an answer to them, a running recording would be lost at every sign-out.

use std::{thread, time::Duration};

use anyhow::{Context as _, Result};
use futures_util::{FutureExt as _, future};
use gpui_kit::App;
use rustix::process::{Signal, getpid, kill_process};
use tokio::signal::unix::{SignalKind, signal};

use super::native;

/// How long the event loop has for its end. Whoever hangs is ended after that.
const PATIENCE: Duration = Duration::from_secs(10);

/// Quit when a signal asks for it. What is being recorded is saved then.
pub(super) fn quit_on_request(cx: &App) -> Result<()> {
    let (tell, told) = async_channel::bounded::<()>(1);

    thread::Builder::new()
        .name("sharer-signals".to_owned())
        .spawn(move || {
            if wait().is_ok() {
                let _ = tell.try_send(());

                thread::sleep(PATIENCE);
                let _ = kill_process(getpid(), Signal::KILL);
            }
        })
        .context("failed to listen to the end of the session")?;
    cx.spawn(async move |cx| {
        if told.recv().await.is_ok() {
            cx.update(|cx| cx.quit());
        }
    })
    .detach();

    Ok(())
}

/// Block until the session or somebody at a terminal wants the end.
fn wait() -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()?;

    runtime.block_on(async {
        let mut signals = heeded(&native::process_status())
            .map(signal)
            .collect::<std::io::Result<Vec<_>>>()?;

        future::select_all(signals.iter_mut().map(|signal| signal.recv().boxed())).await;

        Ok(())
    })
}

/// The signals that end `ShareR`, by what the system says about this process.
///
/// `nohup` and a script that starts something in the background have some of them ignored.
/// Listening to those would undo that. The end of a session comes as SIGTERM in any case.
fn heeded(status: &str) -> impl Iterator<Item = SignalKind> {
    let ignored = status
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .and_then(|signals| u64::from_str_radix(signals.trim(), 16).ok())
        .unwrap_or_default();

    [SignalKind::interrupt(), SignalKind::hangup()]
        .into_iter()
        .filter(move |kind| ignored >> (kind.as_raw_value() - 1) & 1 == 0)
        .chain([SignalKind::terminate()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signal_that_is_ignored_on_purpose_stays_ignored() {
        let (term, int, hup) = (
            SignalKind::terminate(),
            SignalKind::interrupt(),
            SignalKind::hangup(),
        );

        for (status, expected) in [
            ("", vec![int, hup, term]),
            ("SigIgn:\t0000000000001000", vec![int, hup, term]),
            // Started with `nohup`, and in the background of a script.
            (
                "Name:\tShareR\nSigIgn:\t0000000000001001\nSigCgt:\t0",
                vec![int, term],
            ),
            ("SigIgn:\t0000000000001006", vec![hup, term]),
            ("SigIgn:\tffffffffffffffff", vec![term]),
        ] {
            assert_eq!(heeded(status).collect::<Vec<_>>(), expected, "{status}");
        }
    }
}
