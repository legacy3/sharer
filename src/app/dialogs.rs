//! Native open dialogs that never block the interface.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(target_os = "linux"))]
mod system;

use std::{path::PathBuf, pin::pin, time::Duration};

use anyhow::Result;
use futures_util::future::{Either, select};
use gpui_kit::{AnyWindowHandle, AsyncApp};

#[cfg(target_os = "linux")]
use self::linux::ask;
#[cfg(not(target_os = "linux"))]
use self::system::ask;

/// Nobody waits any longer for a drive only because the dialog should start there.
const PATIENCE: Duration = Duration::from_millis(500);

/// What a dialog asks for.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Wanted {
    /// One file to upload.
    File,
    /// The folder for captures, starting from this one if it is there.
    Folder(Option<PathBuf>),
}

impl Wanted {
    const fn title(&self) -> &'static str {
        match self {
            Self::File => "Choose a file to upload",
            Self::Folder(_) => "Choose a capture folder",
        }
    }

    const fn start(&self) -> Option<&PathBuf> {
        match self {
            Self::File => None,
            Self::Folder(start) => start.as_ref(),
        }
    }
}

/// Let the user choose one file to upload, or nothing.
///
/// # Errors
///
/// Returns an error when the system has no dialog to show.
pub(super) async fn pick_upload_file(
    parent: Option<AnyWindowHandle>,
    cx: &mut AsyncApp,
) -> Result<Option<PathBuf>> {
    ask(Wanted::File, parent, cx).await
}

/// Let the user choose the capture folder, or nothing.
///
/// # Errors
///
/// Returns an error when the system has no dialog to show.
pub(super) async fn pick_capture_folder(
    current: PathBuf,
    parent: Option<AnyWindowHandle>,
    cx: &mut AsyncApp,
) -> Result<Option<PathBuf>> {
    let executor = cx.background_executor();
    let look = executor.spawn(async move { current.is_dir().then_some(current) });
    let start = match select(look, pin!(executor.timer(PATIENCE))).await {
        Either::Left((start, _)) => start,
        Either::Right(_) => None,
    };

    ask(Wanted::Folder(start), parent, cx).await
}

/// Wait for the choice in a dialog of this window while that is open.
///
/// What the dialog says after that comes too late, because another one can be open by then.
#[cfg(any(target_os = "macos", all(test, feature = "driver")))]
async fn while_open<T>(
    window: AnyWindowHandle,
    choice: impl Future<Output = Option<T>>,
    cx: &AsyncApp,
) -> Option<T> {
    let (open, closed) = async_channel::bounded::<()>(1);
    // It may have closed before there was a dialog, and nothing tells that any more.
    let _watch = cx.update(|cx| {
        cx.windows().contains(&window).then(|| {
            cx.on_window_closed(move |_, id| {
                if id == window.window_id() {
                    open.close();
                }
            })
        })
    })?;

    // If both have happened by now, the window is gone, and that counts.
    match select(pin!(closed.recv()), pin!(choice)).await {
        Either::Left(_) => None,
        Either::Right((choice, _)) => choice,
    }
}

#[cfg(all(test, feature = "driver"))]
mod tests {
    use futures_util::FutureExt as _;
    use gpui_kit::{Empty, Task, TestAppContext};

    use super::*;

    /// A dialog of the window, and how to choose something in it.
    fn dialog(
        window: AnyWindowHandle,
        cx: &TestAppContext,
    ) -> (
        async_channel::Sender<&'static str>,
        Task<Option<&'static str>>,
    ) {
        let (choose, choice) = async_channel::bounded(1);
        let dialog = cx.spawn(async move |cx| {
            while_open(window, async { choice.recv().await.ok() }, &cx).await
        });

        (choose, dialog)
    }

    fn close(window: AnyWindowHandle, cx: &mut TestAppContext) {
        window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
    }

    #[gpui_kit::test]
    fn the_choice_in_a_dialog_of_a_window_counts_only_while_that_is_open(cx: &mut TestAppContext) {
        let [window, other] = [(); 2].map(|()| cx.add_window(|_, _| Empty).into());
        let [(choose, in_time), (choose_late, late)] = [(); 2].map(|()| dialog(window, cx));

        cx.run_until_parked();
        close(other, cx);
        cx.run_until_parked();
        choose.try_send("chosen").unwrap();
        cx.run_until_parked();
        assert_eq!(in_time.now_or_never(), Some(Some("chosen")));
        assert!(!late.is_ready(), "its window is still there");

        close(window, cx);
        cx.run_until_parked();
        assert_eq!(late.now_or_never(), Some(None));
        assert!(choose_late.try_send("chosen").is_err(), "nobody waits");
    }

    /// Before the dialog opens, a slow drive can take a moment.
    #[gpui_kit::test]
    fn a_window_that_closes_before_its_dialog_opens_gets_no_choice(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| Empty).into();

        close(window, cx);
        let (choose, choice) = dialog(window, cx);

        choose.try_send("chosen").unwrap();
        cx.run_until_parked();
        assert_eq!(choice.now_or_never(), Some(None));
    }

    #[gpui_kit::test]
    fn a_window_that_closes_together_with_a_choice_gets_none(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| Empty).into();
        let (choose, choice) = dialog(window, cx);

        cx.run_until_parked();
        choose.try_send("chosen").unwrap();
        close(window, cx);
        cx.run_until_parked();
        assert_eq!(choice.now_or_never(), Some(None));
    }
}
