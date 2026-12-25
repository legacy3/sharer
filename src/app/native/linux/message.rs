//! A dialog of GTK, which draws without Vulkan and OpenGL.

use std::sync::mpsc;

use gtk::prelude::*;

use super::gtk_thread;
use crate::app::rescue::Message;

/// Show a message and wait until it was read.
pub(in crate::app) fn show_message(message: &Message) -> Option<bool> {
    let (answer, answered) = mpsc::channel();
    let message = message.clone();

    gtk_thread::run(move |is_ready| {
        if is_ready.is_ok() {
            open_dialog(&message, answer);
        }
    })
    .ok()?;

    // Without GTK nobody holds the other end any more.
    answered.recv().ok()
}

fn open_dialog(message: &Message, answer: mpsc::Sender<bool>) {
    let kind = if message.remedy.is_some() {
        gtk::MessageType::Warning
    } else {
        gtk::MessageType::Error
    };
    let dialog = gtk::MessageDialog::new(
        None::<&gtk::Window>,
        gtk::DialogFlags::empty(),
        kind,
        gtk::ButtonsType::None,
        &message.title,
    );
    let close = if message.remedy.is_some() {
        "Quit"
    } else {
        "Close"
    };

    dialog.set_title("ShareR");
    dialog.set_secondary_text(Some(&message.text));
    dialog.add_button(close, gtk::ResponseType::Close);

    if let Some(remedy) = message.remedy {
        dialog.add_button(remedy, gtk::ResponseType::Accept);
    }

    dialog.set_default_response(if message.remedy.is_some() {
        gtk::ResponseType::Accept
    } else {
        gtk::ResponseType::Close
    });
    dialog.connect_response(move |dialog, response| {
        let _ = answer.send(response == gtk::ResponseType::Accept);

        dialog.close();
    });
    dialog.present();
}
