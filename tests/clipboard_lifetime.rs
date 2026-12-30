//! Cross-process Linux clipboard regression; run only inside an isolated X11 fixture.

#![cfg(target_os = "linux")]

use std::{
    path::Path,
    process::Command,
    sync::{LazyLock, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use arboard::Clipboard;
use sharer::clipboard::{
    ClipboardSession, ImageSource, copy_file, copy_image, copy_link, copy_text, read_payload,
};
use x11rb::{
    CURRENT_TIME, NONE,
    connection::{Connection as _, RequestConnection as _},
    protocol::{
        Event,
        xproto::{
            Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode,
            SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, Window, WindowClass,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

const READER_MODE: &str = "SHARER_CLIPBOARD_TEST_READER";
const READER_VALUE: &str = "SHARER_CLIPBOARD_TEST_VALUE";

/// The tests run beside each other, and the display has only one clipboard.
static CLIPBOARD: Mutex<()> = Mutex::new(());

/// Xvfb starts anew when its last client leaves, and a test that connects just then fails.
/// This client stays until the last test has ended.
static DISPLAY: LazyLock<App> = LazyLock::new(App::start);

fn only_test() -> MutexGuard<'static, ()> {
    LazyLock::force(&DISPLAY);

    CLIPBOARD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Another app, as far as the X server can tell.
struct App {
    connection: RustConnection,
    window: Window,
}

impl App {
    fn start() -> Self {
        let (connection, screen) = x11rb::connect(None).unwrap();
        let window = connection.generate_id().unwrap();
        let root = connection.setup().roots[screen].root;

        connection
            .create_window(
                0,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                0,
                &CreateWindowAux::new(),
            )
            .unwrap()
            .check()
            .unwrap();

        Self { connection, window }
    }

    fn atom(&self, name: &str) -> Atom {
        let request = self.connection.intern_atom(false, name.as_bytes());

        request.unwrap().reply().unwrap().atom
    }

    /// Take the clipboard with `content` in one `form`, and refuse all others.
    /// Without a form it answers nothing at all, like a program that hangs.
    fn offer(self, form: Option<&str>, content: &[u8]) {
        let form = form.map(|name| self.atom(name));
        let content = content.to_vec();

        self.connection
            .set_selection_owner(self.window, self.atom("CLIPBOARD"), CURRENT_TIME)
            .unwrap()
            .check()
            .unwrap();
        thread::spawn(move || {
            loop {
                match self.connection.wait_for_event().unwrap() {
                    Event::SelectionRequest(request) if form.is_some() => {
                        let property = if form == Some(request.target) {
                            self.connection
                                .change_property8(
                                    PropMode::REPLACE,
                                    request.requestor,
                                    request.property,
                                    request.target,
                                    &content,
                                )
                                .unwrap();

                            request.property
                        } else {
                            NONE
                        };
                        let answer = SelectionNotifyEvent {
                            response_type: SELECTION_NOTIFY_EVENT,
                            sequence: request.sequence,
                            time: request.time,
                            requestor: request.requestor,
                            selection: request.selection,
                            target: request.target,
                            property,
                        };

                        self.connection
                            .send_event(false, request.requestor, EventMask::NO_EVENT, answer)
                            .unwrap();
                        self.connection.flush().unwrap();
                    }

                    Event::SelectionClear(_) => return,

                    _ => {}
                }
            }
        });
    }

    /// Paste the clipboard in one form, if its owner has that one.
    fn paste(&self, form: &str) -> Option<Vec<u8>> {
        let form = self.atom(form);
        let place = self.atom("SHARER_TEST_PASTE");

        self.connection
            .convert_selection(
                self.window,
                self.atom("CLIPBOARD"),
                form,
                place,
                CURRENT_TIME,
            )
            .unwrap();
        self.connection.flush().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);

        while Instant::now() < deadline {
            match self.connection.poll_for_event().unwrap() {
                Some(Event::SelectionNotify(answer)) if answer.property == NONE => return None,

                Some(Event::SelectionNotify(answer)) => {
                    assert_eq!(answer.target, form);
                    let content = self
                        .connection
                        .get_property(true, self.window, place, AtomEnum::ANY, 0, u32::MAX / 4)
                        .unwrap()
                        .reply()
                        .unwrap();

                    assert!(content.type_ == form || content.type_ == self.atom("ATOM"));

                    return Some(content.value);
                }

                Some(_) => {}

                None => thread::sleep(Duration::from_millis(1)),
            }
        }

        panic!("the owner of the clipboard gives no answer");
    }
}

fn assert_external_clipboard(kind: &str, expected: &str) {
    let result = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "copied_values_survive_return_and_overwrite",
            "--ignored",
            "--nocapture",
        ])
        .env(READER_MODE, kind)
        .env(READER_VALUE, expected)
        .output()
        .unwrap();

    assert!(
        result.status.success(),
        "independent clipboard reader failed: {}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}

fn read_in_child(kind: &str) {
    let expected = std::env::var(READER_VALUE).unwrap();
    let mut clipboard = Clipboard::new().unwrap();

    match kind {
        "text" => assert_eq!(clipboard.get_text().unwrap(), expected),

        "file" => assert_eq!(
            clipboard.get().file_list().unwrap(),
            [Path::new(&expected).canonicalize().unwrap()]
        ),

        _ => panic!("unexpected clipboard reader mode"),
    }
}

#[test]
#[ignore = "requires an isolated X11 display with no clipboard manager"]
fn copied_values_survive_return_and_overwrite() {
    if let Ok(kind) = std::env::var(READER_MODE) {
        read_in_child(&kind);

        return;
    }

    let _turn = only_test();
    let session = ClipboardSession::new();
    let other_session = ClipboardSession::new();
    let first = "https://files.example.invalid/first";

    copy_link(first).unwrap();
    assert_external_clipboard("text", first);
    assert_eq!(read_payload().unwrap().filename, "clipboard.txt");
    // Dropping one of two owners must not erase another session's selection.
    drop(session);
    assert_external_clipboard("text", first);

    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("clipboard fixture #1.txt");

    std::fs::write(&file, b"dummy clipboard fixture").unwrap();
    copy_file(&file, || true).unwrap();
    assert_external_clipboard("file", file.to_str().unwrap());
    assert_eq!(read_payload().unwrap().filename, "clipboard fixture #1.txt");

    let second = "https://files.example.invalid/second";

    // Automatic uploads copy from a worker; its thread must not own the lifetime.
    std::thread::spawn(move || copy_link(second))
        .join()
        .unwrap()
        .unwrap();
    assert_external_clipboard("text", second);
    assert!(copy_file(&directory.path().join("missing.txt"), || true).is_err());
    assert_external_clipboard("text", second);
    drop(other_session);
}

#[test]
#[ignore = "requires an isolated X11 display with no clipboard manager"]
fn a_file_copied_in_a_file_manager_is_found() {
    let _turn = only_test();
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().to_str().unwrap();
    let read = |list: String| {
        App::start().offer(Some("text/uri-list"), list.as_bytes());
        read_payload().map(|payload| payload.filename)
    };

    // The second name ends with a line break of its own, which belongs to the file.
    for name in ["my notes.txt", "odd\r"] {
        std::fs::write(directory.path().join(name), "notes").unwrap();
    }

    // GTK and Qt end each line like this, a script often just with a line feed, and PCManFM
    // ends the whole list with a NUL.
    for end in ["\r\n", "\n", "", "\0", "\r\n\0"] {
        for (address, name) in [("my%20notes.txt", "my notes.txt"), ("odd%0D", "odd\r")] {
            assert_eq!(
                read(format!("file://{folder}/{address}{end}")).unwrap(),
                name
            );
        }

        let several = read(format!(
            "file://{folder}/my%20notes.txt\r\nfile://{folder}/odd%0D{end}"
        ));

        assert_eq!(
            several.unwrap_err().to_string(),
            "Several files cannot be uploaded at once. Copy a single file instead."
        );
    }
}

#[test]
#[ignore = "requires an isolated X11 display with no clipboard manager"]
fn copied_text_can_be_pasted_under_every_name_it_is_offered_with() {
    let _turn = only_test();
    let _session = ClipboardSession::new();
    let app = App::start();
    let text = "Größe: 640 × 460";

    copy_text(text).unwrap();
    let targets = app.paste("TARGETS").unwrap();
    let (offered, _) = targets.as_chunks();

    // A browser under Wayland asks only for one of the last two.
    for name in [
        "UTF8_STRING",
        "text/plain;charset=utf-8",
        "text/plain;charset=UTF-8",
    ] {
        assert!(offered.contains(&app.atom(name).to_ne_bytes()), "{name}");
        assert_eq!(app.paste(name).as_deref(), Some(text.as_bytes()), "{name}");
    }

    for name in ["text/html", "image/png", "text/uri-list"] {
        assert_eq!(app.paste(name), None, "{name}");
    }
}

#[test]
#[ignore = "requires an isolated X11 display with no clipboard manager"]
fn what_is_too_large_for_the_display_leaves_the_clipboard_as_it_is() {
    let _turn = only_test();
    let _session = ClipboardSession::new();
    let app = App::start();
    // A request has 24 bytes of its own before the content, and 4 more if it is a large one.
    let largest = app.connection.maximum_request_bytes() - 28;

    App::start().offer(Some("UTF8_STRING"), b"from another app");
    assert!(copy_text(&"x".repeat(largest + 1)).is_err());
    assert_eq!(app.paste("UTF8_STRING").unwrap(), b"from another app");
    copy_text(&"x".repeat(largest)).unwrap();
    assert_eq!(app.paste("UTF8_STRING").unwrap().len(), largest);

    // Noise, which a PNG cannot make any smaller.
    let mut noise = 1_u32;
    let image = image::RgbaImage::from_fn(2100, 2100, |_, _| {
        noise ^= noise << 13;
        noise ^= noise >> 17;
        noise ^= noise << 5;
        image::Rgba(noise.to_ne_bytes())
    });
    let mut file = std::io::Cursor::new(Vec::new());

    image.write_to(&mut file, image::ImageFormat::Png).unwrap();
    assert!(file.get_ref().len() > largest);
    copy_text("the link").unwrap();
    assert_eq!(
        copy_image(ImageSource::Content(file.into_inner()), || true)
            .recv()
            .unwrap()
            .unwrap_err()
            .to_string(),
        "it is too large for the clipboard. Use Copy file instead"
    );
    assert_eq!(app.paste("UTF8_STRING").unwrap(), b"the link");
}

#[test]
#[ignore = "requires an isolated X11 display with no clipboard manager"]
fn an_app_that_does_not_answer_is_waited_for_once() {
    let _turn = only_test();

    App::start().offer(None, b"");
    let start = Instant::now();
    let error = read_payload().unwrap_err();

    assert_eq!(
        error.to_string(),
        "The clipboard could not be read: the app you copied from does not answer. Copy it again"
    );
    assert!(start.elapsed() < Duration::from_secs(7));

    // This one refuses everything but the form that is asked for as one of the last.
    App::start().offer(Some("TEXT"), b"notes");
    assert_eq!(read_payload().unwrap().filename, "clipboard.txt");
}
