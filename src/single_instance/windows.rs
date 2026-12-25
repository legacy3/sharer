//! Requests through named events, one for each kind, and another one for the answer.
//!
//! Only the user who runs `ShareR` may open them, which is what Windows does by default.
//! Their name is not known in advance, so that nobody can take it before.

use std::{
    fmt::Display,
    fs,
    io::Write as _,
    os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle},
    path::{Path, PathBuf},
    pin::pin,
    sync::Arc,
    task::{self, Wake, Waker},
    thread::{self, JoinHandle},
};

use anyhow::{Context as _, Result};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
        System::Threading::{
            CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, ReleaseMutex,
            SYNCHRONIZATION_SYNCHRONIZE, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
        },
    },
    core::{HSTRING, PCWSTR},
};

use super::{Request, Requests};

/// Holds the name of the running instance.
const NAME_FILE: &str = "instance.name";
/// Ends the name of the event for the answer. The others end with the code of a request.
const ANSWER: &str = "answer";
/// Ends the name of the mutex that lets one start after the other ask.
const TURN: &str = "turn";
/// Milliseconds that a start waits for its turn, and for the answer.
const PATIENCE: u32 = 350;

/// Hears requests until it is dropped, or until nobody reads them any more.
#[derive(Debug)]
pub(super) struct Listener {
    path: PathBuf,
    stop: OwnedHandle,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    /// Only the owner of the lock may call this.
    pub(super) fn start(profile: &Path, mut requests: Requests) -> Result<Self> {
        let name = random_name()?;
        let stop = event(None)?;
        let mut events = Request::ALL
            .into_iter()
            .map(|request| event(Some(&object_name(&name, request.code()))))
            .collect::<Result<Vec<_>>>()?;
        let answer = event(Some(&object_name(&name, ANSWER)))?;

        events.push(stop.try_clone()?);

        let when_closed = Waker::from(Arc::new(Stop(stop.try_clone()?)));
        let thread = thread::Builder::new()
            .name("sharer-instance".to_owned())
            .spawn(move || listen(&events, &answer, &when_closed, &mut requests))
            .context("failed to start the single-instance listener")?;
        let listener = Self {
            path: profile.join(NAME_FILE),
            stop,
            thread: Some(thread),
        };
        // It gets the permissions of the profile. A half-written name is never seen.
        let (mut file, unnamed) = tempfile::NamedTempFile::new_in(profile)?.into_parts();

        file.write_all(name.as_bytes())?;
        drop(file);
        // `persist` fails if the profile has a path of more than 260 characters.
        fs::rename(&unnamed, &listener.path)?;

        Ok(listener)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);

        if let Some(thread) = self.thread.take()
            && signal(&self.stop).is_ok()
        {
            let _ = thread.join();
        }
    }
}

/// Ends the listener as soon as the queue is closed.
///
/// The events go with it. The next start finds none, and need not wait for an answer.
struct Stop(OwnedHandle);

impl Wake for Stop {
    fn wake(self: Arc<Self>) {
        let _ = signal(&self.0);
    }
}

/// Held by the only start that asks right now. So the answer is meant for that one.
struct Turn(OwnedHandle);

impl Turn {
    #[expect(
        unsafe_code,
        reason = "Windows creates mutexes only through a function of its own"
    )]
    fn wait(instance: &str) -> Result<Self> {
        let name = object_name(instance, TURN);
        // SAFETY: The name lives during the call. The handle is new, and nobody else closes it.
        let mutex = unsafe {
            let mutex = CreateMutexW(None, false, &name)?;

            OwnedHandle::from_raw_handle(mutex.0)
        };

        anyhow::ensure!(is_signaled(&mutex, PATIENCE), "another start still asks");

        Ok(Self(mutex))
    }
}

impl Drop for Turn {
    #[expect(
        unsafe_code,
        reason = "Windows releases mutexes only through a function of its own"
    )]
    fn drop(&mut self) {
        // SAFETY: The mutex is open during the call.
        let _ = unsafe { ReleaseMutex(borrowed(&self.0)) };
    }
}

/// Ask the instance that owns the profile. An answer means that it will do it.
pub(super) fn ask(profile: &Path, request: Request) -> Result<()> {
    let instance = fs::read_to_string(profile.join(NAME_FILE))?;
    let _turn = Turn::wait(&instance)?;
    let event = known_event(&instance, request.code())?;
    let answer = known_event(&instance, ANSWER)?;

    // An earlier start may have ended before its answer came.
    is_signaled(&answer, 0);
    signal(&event)?;

    // The events exist for as long as anybody has them open, so signaling alone says nothing.
    // Without an answer the request is taken back, and nobody carries it out later.
    // If it is gone, somebody has just heard it, and the answer is on its way.
    let is_confirmed =
        is_signaled(&answer, PATIENCE) || !is_signaled(&event, 0) && is_signaled(&answer, PATIENCE);

    anyhow::ensure!(is_confirmed, "the running instance does not answer");

    Ok(())
}

#[expect(
    unsafe_code,
    reason = "Windows waits for events only through a function of its own"
)]
fn listen(
    events: &[OwnedHandle],
    answer: &OwnedHandle,
    when_closed: &Waker,
    requests: &mut Requests,
) {
    let handles = events.iter().map(borrowed).collect::<Vec<_>>();
    let queue = requests.queue.clone();
    let mut closed = pin!(queue.closed());

    // One look is enough. From now on, closing the queue signals the last event.
    if closed
        .as_mut()
        .poll(&mut task::Context::from_waker(when_closed))
        .is_ready()
    {
        return;
    }

    loop {
        // SAFETY: The events stay open for as long as this function runs.
        let signaled = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        let request = signaled
            .0
            .checked_sub(WAIT_OBJECT_0.0)
            .and_then(|index| Request::from_code(u8::try_from(index).ok()?));
        // The last one asks for the end.
        let Some(request) = request else {
            break;
        };

        // The answer is a promise. Without one, the other start asks again or takes over.
        if !requests.pass_on(request) || signal(answer).is_err() {
            break;
        }
    }
}

/// A new event that is reset by whoever hears it.
#[expect(
    unsafe_code,
    reason = "Windows creates events only through a function of its own"
)]
fn event(name: Option<&HSTRING>) -> Result<OwnedHandle> {
    let name = name.map_or(PCWSTR::null(), |name| PCWSTR(name.as_ptr()));

    // SAFETY: The name lives during the call. The handle is new, and nobody else closes it.
    unsafe {
        let event = CreateEventW(None, false, false, name)?;

        Ok(OwnedHandle::from_raw_handle(event.0))
    }
}

/// An event of the running instance.
#[expect(
    unsafe_code,
    reason = "Windows opens named events only through a function of its own"
)]
fn known_event(instance: &str, part: impl Display) -> Result<OwnedHandle> {
    let name = object_name(instance, part);
    let access = EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE;

    // SAFETY: The name lives during the call. The handle is new, and nobody else closes it.
    unsafe {
        let event = OpenEventW(access, false, &name)?;

        Ok(OwnedHandle::from_raw_handle(event.0))
    }
}

/// Whether that happens within so many milliseconds. It resets an event, and takes a mutex.
#[expect(
    unsafe_code,
    reason = "Windows waits for an object only through a function of its own"
)]
fn is_signaled(object: &OwnedHandle, milliseconds: u32) -> bool {
    // SAFETY: The borrowed object is open during the call.
    let result = unsafe { WaitForSingleObject(borrowed(object), milliseconds) };

    // A start that ends while it asks abandons its turn, and the next one gets that.
    [WAIT_OBJECT_0, WAIT_ABANDONED].contains(&result)
}

#[expect(
    unsafe_code,
    reason = "Windows signals events only through a function of its own"
)]
fn signal(event: &OwnedHandle) -> Result<()> {
    // SAFETY: The borrowed event is open during the call.
    unsafe { SetEvent(borrowed(event)) }.map_err(Into::into)
}

fn borrowed(object: &OwnedHandle) -> HANDLE {
    HANDLE(object.as_raw_handle())
}

fn random_name() -> Result<String> {
    let mut bytes = [0_u8; 16];

    getrandom::fill(&mut bytes)
        .map_err(|error| anyhow::anyhow!("no random name for the running instance: {error}"))?;

    Ok(format!("{:032x}", u128::from_le_bytes(bytes)))
}

fn object_name(instance: &str, part: impl Display) -> HSTRING {
    // Every session of a user has objects of its own, as it has a desktop of its own.
    format!(r"Local\ShareR-{instance}-{part}").into()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn listener() -> (
        tempfile::TempDir,
        Listener,
        async_channel::Receiver<Request>,
    ) {
        let profile = tempfile::tempdir().unwrap();
        let (queue, requests) = async_channel::unbounded();
        let listener = Listener::start(profile.path(), Requests::new(queue)).unwrap();

        (profile, listener, requests)
    }

    /// It ends on its own. No other request has to find out first.
    fn wait_for_end(listener: &Listener) {
        let deadline = Instant::now() + Duration::from_secs(10);

        while !listener.thread.as_ref().unwrap().is_finished() {
            assert!(Instant::now() < deadline, "the listener still waits");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn nothing_is_confirmed_once_the_app_has_stopped_reading() {
        let (profile, listener, requests) = listener();

        ask(profile.path(), Request::Show).unwrap();
        requests.close();
        wait_for_end(&listener);

        for request in Request::ALL {
            assert!(ask(profile.path(), request).is_err(), "{request:?}");
        }
    }

    /// Another start has already found the events when the app quits, and so they still exist.
    #[test]
    fn nothing_is_confirmed_by_events_that_nobody_hears() {
        let (profile, listener, requests) = listener();
        let instance = fs::read_to_string(&listener.path).unwrap();
        let events = Request::ALL.map(|request| known_event(&instance, request.code()).unwrap());
        let answer = known_event(&instance, ANSWER).unwrap();

        requests.close();
        wait_for_end(&listener);

        for (request, event) in Request::ALL.into_iter().zip(events) {
            // This one was meant for an earlier request.
            signal(&answer).unwrap();
            assert!(ask(profile.path(), request).is_err(), "{request:?}");
            assert!(!is_signaled(&event, 0), "{request:?} is still waiting");
        }
    }

    #[test]
    fn a_start_that_ended_while_it_asked_keeps_nobody_else_from_asking() {
        let (profile, listener, requests) = listener();
        let instance = fs::read_to_string(&listener.path).unwrap();
        let abandoned = thread::spawn(move || Turn::wait(&instance).unwrap()).join();

        ask(profile.path(), Request::Show).unwrap();
        assert_eq!(requests.try_recv(), Ok(Request::Show));
        drop(abandoned);
    }
}
