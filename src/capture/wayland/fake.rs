//! A compositor that does what a test tells it, because no real one fails when it is asked to.
//!
//! It knows just as much of the protocol as `Compositor` needs, and its pictures are black.

use std::{
    collections::HashMap,
    io::{Read as _, Result, Write as _},
    os::unix::net::UnixStream,
    thread,
    time::Duration,
};

use wayland_client::{
    Connection,
    protocol::{
        wl_callback, wl_display,
        wl_output::{self, Transform},
        wl_registry,
        wl_shm::Format,
    },
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1 as wlr_frame, zwlr_screencopy_manager_v1 as wlr_manager,
};

/// The object that every connection begins with.
const DISPLAY: u32 = 1;

/// A display, right of the one before.
#[derive(Clone, Copy, Debug)]
pub(super) struct Screen {
    /// Old compositors do not tell it.
    pub name: Option<&'static str>,
    pub size: (u32, u32),
}

/// What it does when it is asked for a picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Answer {
    Picture,
    /// It turns this display first, which need not be the one of the picture.
    PictureAfterTurn(usize, Transform),
    /// It offers no memory, which is how wlroots refuses a display that is switched off.
    Refusal,
    /// It offers memory and then refuses.
    LateRefusal,
    /// It offers memory with colors that nobody knows.
    OddColors,
    /// It says nothing about the picture, but goes on about other things.
    Silence,
    /// The same, after it has offered memory.
    SilenceAfterOffer,
}

/// What the other side has made.
#[derive(Clone, Copy, Debug)]
enum Object {
    Registry,
    Output(usize),
    Camera,
    /// A picture of this output, and what becomes of it.
    Frame(u32, Answer),
}

struct Fake {
    socket: UnixStream,
    screens: Vec<Screen>,
    /// The next one is the last.
    answers: Vec<Answer>,
    objects: HashMap<u32, Object>,
}

/// Start a compositor that answers like this. After that it gives every picture.
pub(super) fn start(screens: &[Screen], answers: &[Answer]) -> Connection {
    let (ours, socket) = UnixStream::pair().unwrap();
    let fake = Fake {
        socket,
        screens: screens.to_vec(),
        answers: answers.iter().rev().copied().collect(),
        objects: HashMap::new(),
    };

    // It ends with an error as soon as the other side is gone.
    thread::spawn(move || fake.run());

    Connection::from_socket(ours).unwrap()
}

impl Fake {
    fn run(mut self) -> Result<()> {
        loop {
            let [object, head] = self.read::<2>()?;
            let mut body = Vec::new();

            // The upper half is the length in bytes, together with these two words.
            for _ in 2..head >> 18 {
                body.extend(self.read::<1>()?);
            }

            self.obey(object, u16::try_from(head & 0xffff).unwrap(), &body)?;
        }
    }

    fn read<const COUNT: usize>(&mut self) -> Result<[u32; COUNT]> {
        let mut words = [0; COUNT];

        for word in &mut words {
            let mut bytes = [0; 4];

            self.socket.read_exact(&mut bytes)?;
            *word = u32::from_ne_bytes(bytes);
        }

        Ok(words)
    }

    /// Do what is asked of an object, or nothing if a test does not depend on it.
    fn obey(&mut self, object: u32, request: u16, body: &[u32]) -> Result<()> {
        match (self.objects.get(&object).copied(), request, body) {
            (None, wl_display::REQ_SYNC_OPCODE, &[callback]) if object == DISPLAY => {
                self.tell(callback, wl_callback::EVT_DONE_OPCODE, &[0])
            }

            (None, wl_display::REQ_GET_REGISTRY_OPCODE, &[registry]) if object == DISPLAY => {
                self.list_globals(registry)
            }

            (Some(Object::Registry), wl_registry::REQ_BIND_OPCODE, &[name, .., new]) => {
                self.bind(name, new)
            }

            (Some(Object::Camera), wlr_manager::REQ_CAPTURE_OUTPUT_OPCODE, &[frame, _, output]) => {
                self.offer(frame, output)
            }

            (Some(Object::Frame(output, answer)), wlr_frame::REQ_COPY_OPCODE, _) => match answer {
                Answer::SilenceAfterOffer => self.digress(output),
                Answer::LateRefusal => self.tell(object, wlr_frame::EVT_FAILED_OPCODE, &[]),
                _ => self.tell(object, wlr_frame::EVT_READY_OPCODE, &[0; 3]),
            },

            _ => Ok(()),
        }
    }

    fn list_globals(&mut self, registry: u32) -> Result<()> {
        let screens = self.screens.iter().map(|_| ("wl_output", 4));
        let globals = screens
            .chain([("wl_shm", 1), ("zwlr_screencopy_manager_v1", 3)])
            .zip(0..)
            .collect::<Vec<_>>();

        self.objects.insert(registry, Object::Registry);

        for ((interface, version), name) in globals {
            let global = [vec![name], text(interface), vec![version]].concat();

            self.tell(registry, wl_registry::EVT_GLOBAL_OPCODE, &global)?;
        }

        Ok(())
    }

    /// The displays come first in the list, then the memory and the camera.
    fn bind(&mut self, name: u32, new: u32) -> Result<()> {
        let index = usize::try_from(name).unwrap();
        let Some(screen) = self.screens.get(index).copied() else {
            if index > self.screens.len() {
                self.objects.insert(new, Object::Camera);
            }

            return Ok(());
        };
        let (width, height) = screen.size;

        self.objects.insert(new, Object::Output(index));
        self.place(new, index, Transform::Normal)?;
        // This is the mode that it uses, with 60 Hz.
        self.tell(new, wl_output::EVT_MODE_OPCODE, &[1, width, height, 60_000])?;

        match screen.name {
            Some(name) => self.tell(new, wl_output::EVT_NAME_OPCODE, &text(name)),
            None => Ok(()),
        }
    }

    fn place(&mut self, output: u32, index: usize, transform: Transform) -> Result<()> {
        let left = self.screens[..index].iter().map(|before| before.size.0);
        let place = [left.sum(), 0, 0, 0, 0];

        self.tell(
            output,
            wl_output::EVT_GEOMETRY_OPCODE,
            &[&place[..], &text(""), &text(""), &[transform.into()]].concat(),
        )
    }

    fn offer(&mut self, frame: u32, output: u32) -> Result<()> {
        let answer = self.answers.pop().unwrap_or(Answer::Picture);
        let Some(Object::Output(index)) = self.objects.get(&output).copied() else {
            return Ok(());
        };
        let (width, height) = self.screens[index].size;
        let format = if answer == Answer::OddColors {
            Format::Rgb332
        } else {
            Format::Xrgb8888
        };

        match answer {
            Answer::Refusal => return self.tell(frame, wlr_frame::EVT_FAILED_OPCODE, &[]),
            Answer::Silence => return self.digress(output),
            Answer::PictureAfterTurn(turned, transform) => self.turn(turned, transform)?,
            _ => {}
        }

        self.objects.insert(frame, Object::Frame(output, answer));
        self.tell(
            frame,
            wlr_frame::EVT_BUFFER_OPCODE,
            &[format.into(), width, height, width * 4],
        )?;
        self.tell(frame, wlr_frame::EVT_BUFFER_DONE_OPCODE, &[])
    }

    fn turn(&mut self, index: usize, transform: Transform) -> Result<()> {
        let is_it = |object: &Object| matches!(object, Object::Output(other) if *other == index);
        let mut objects = self.objects.iter();
        let (&output, _) = objects.find(|(_, object)| is_it(object)).unwrap();

        self.place(output, index, transform)
    }

    /// List modes that the display does not use, without an end.
    fn digress(&mut self, output: u32) -> Result<()> {
        loop {
            self.tell(output, wl_output::EVT_MODE_OPCODE, &[0; 4])?;
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn tell(&mut self, object: u32, event: u16, body: &[u32]) -> Result<()> {
        let length = u32::try_from(8 + body.len() * 4).unwrap();
        let head = [object, length << 16 | u32::from(event)];
        let message = head.iter().chain(body).flat_map(|word| word.to_ne_bytes());

        self.socket.write_all(&message.collect::<Vec<_>>())
    }
}

/// A text as the protocol has it: its length, and then whole words that end with a zero.
fn text(text: &str) -> Vec<u32> {
    let length = u32::try_from(text.len() + 1).unwrap();
    let mut bytes = text.as_bytes().to_vec();

    bytes.resize(text.len() / 4 * 4 + 4, 0);

    let words = bytes.as_chunks().0.iter().copied().map(u32::from_ne_bytes);

    [length].into_iter().chain(words).collect()
}
