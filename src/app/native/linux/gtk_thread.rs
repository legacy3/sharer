//! The one thread that may use GTK.
//!
//! It serves the icon in the tray, and messages for which there is no window.

use std::sync::OnceLock;

use anyhow::{Context as _, Result};

/// Work for the thread. It hears whether GTK could start.
type Task = Box<dyn FnOnce(Result<()>) + Send>;

/// Run something on the thread that owns GTK.
///
/// The thread starts with the first call, and stays until the program ends.
/// GTK can never move to another one.
///
/// # Errors
///
/// Returns an error when the system does not give the thread.
pub(in crate::app) fn run(task: impl FnOnce(Result<()>) + Send + 'static) -> Result<()> {
    static TASKS: OnceLock<async_channel::Sender<Task>> = OnceLock::new();

    TASKS
        .get_or_init(start)
        .try_send(Box::new(task))
        .ok()
        .context("failed to start the thread for GTK")
}

fn start() -> async_channel::Sender<Task> {
    let (sender, tasks) = async_channel::unbounded();

    // Without the thread nobody holds the other end, so every task is refused.
    let _ = std::thread::Builder::new()
        .name("sharer-gtk".to_owned())
        .spawn(move || serve(tasks));

    sender
}

fn serve(tasks: async_channel::Receiver<Task>) {
    if let Err(error) = gtk::init() {
        while let Ok(task) = tasks.recv_blocking() {
            task(Err(
                anyhow::Error::new(error.clone()).context("GTK did not start")
            ));
        }

        return;
    }

    gtk::glib::MainContext::default().spawn_local(async move {
        loop {
            let Ok(task) = tasks.recv().await else {
                break;
            };

            task(Ok(()));
        }
    });
    gtk::main();
}
