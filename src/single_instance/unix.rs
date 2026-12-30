//! Requests through a socket in the profile.

use std::{
    fs::{self, Permissions},
    io::{self, Read as _, Write as _},
    os::unix::{
        fs::{PermissionsExt as _, symlink},
        net::{SocketAddr, UnixListener, UnixStream},
    },
    path::{self, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use anyhow::Result;

use super::{Request, Requests, Unconfirmed};

const SOCKET_FILE: &str = "instance.sock";
/// How long either side waits for the other one.
const PATIENCE: Duration = Duration::from_millis(350);
/// Pause after a connection that could not be accepted, for example without a free descriptor.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// Hears requests until it is dropped.
#[derive(Debug)]
pub(super) struct Listener {
    path: PathBuf,
    stopping: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    /// Only the owner of the lock may call this.
    pub(super) fn start(profile: &Path, mut requests: Requests) -> io::Result<Self> {
        let path = profile.join(SOCKET_FILE);

        // Nobody listens there any more: the lock was free.
        match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }

        // FAT and exFAT have no sockets. The README says what that means for a profile there.
        let socket = by_short_path(&path, |path| UnixListener::bind(path))?;

        // The profile keeps others out already, unless somebody has opened it to them.
        fs::set_permissions(&path, Permissions::from_mode(0o600))?;
        let stopping = Arc::new(AtomicBool::new(false));
        let is_over = Arc::clone(&stopping);
        let thread = thread::Builder::new()
            .name("sharer-instance".to_owned())
            .spawn(move || listen(&socket, &mut requests, &is_over))?;

        Ok(Self {
            path,
            stopping,
            thread: Some(thread),
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);

        // The thread sleeps until somebody connects. If that fails, it ends with the process.
        if let Some(thread) = self.thread.take()
            && connect(&self.path).is_ok()
        {
            let _ = thread.join();
        }

        let _ = fs::remove_file(&self.path);
    }
}

/// Ask the instance that owns the profile. An answer means that it will do it.
///
/// Fails with [`Unconfirmed`] if the request is on its way. Nothing can take it back then.
pub(super) fn ask(profile: &Path, request: Request) -> Result<()> {
    let mut stream = connect(&profile.join(SOCKET_FILE))?;
    let question = [request.code()];
    let mut answer = [0];

    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    stream.write_all(&question)?;
    stream
        .read_exact(&mut answer)
        .map_err(|error| match error.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => Unconfirmed.into(),
            _ => anyhow::Error::from(error),
        })?;
    anyhow::ensure!(
        answer == question,
        "the running instance gave another answer"
    );

    Ok(())
}

fn connect(socket: &Path) -> io::Result<UnixStream> {
    by_short_path(socket, |path| UnixStream::connect(path))
}

/// Reach a socket by a path that fits into its address.
///
/// That has room for about a hundred bytes.
/// If the profile lies deeper, a link leads there from a folder that nobody else can open.
/// The socket itself stays in the profile: every start finds it there, and no other user does.
fn by_short_path<T>(socket: &Path, reach: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
    let (Err(_), Some(profile), Some(file)) = (
        SocketAddr::from_pathname(socket),
        socket.parent(),
        socket.file_name(),
    ) else {
        return reach(socket);
    };
    let folder = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()?;
    let link = folder.path().join("profile");

    symlink(path::absolute(profile)?, &link)?;
    reach(&link.join(file))
}

fn listen(socket: &UnixListener, requests: &mut Requests, is_over: &AtomicBool) {
    while !is_over.load(Ordering::Acquire) {
        let connection = socket.accept();

        if is_over.load(Ordering::Acquire) {
            break;
        }

        match connection {
            Ok((mut stream, _)) => {
                let _ = serve(&mut stream, requests);
            }

            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}

            // The connection is lost, not the listener: the next launch may work again.
            Err(_) => thread::sleep(ACCEPT_PAUSE),
        }
    }
}

fn serve(stream: &mut UnixStream, requests: &mut Requests) -> io::Result<()> {
    let mut question = [0];

    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    stream.read_exact(&mut question)?;

    // The answer is a promise. Without one, the other start asks again or takes over.
    if Request::from_code(question[0]).is_some_and(|request| requests.pass_on(request)) {
        stream.write_all(&question)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::iter;

    use super::*;
    use crate::cli::Task;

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

    #[test]
    fn every_request_arrives_as_it_was_sent() {
        let (profile, _listener, requests) = listener();

        for request in Request::ALL {
            ask(profile.path(), request).unwrap();
            assert_eq!(requests.try_recv(), Ok(request));
        }
    }

    /// Nobody reads the requests while the app is busy.
    #[test]
    fn a_confirmed_request_arrives_behind_any_number_of_others() {
        let (profile, _listener, requests) = listener();
        let recording = Request::Start(Task::Recording);
        let others = Request::ALL.repeat(3);

        for request in &others {
            ask(profile.path(), *request).unwrap();
        }

        ask(profile.path(), recording).unwrap();
        assert_eq!(requests.len(), others.len() + 1);
        assert_eq!(
            iter::from_fn(|| requests.try_recv().ok()).last(),
            Some(recording)
        );
    }

    #[test]
    fn nothing_is_confirmed_once_the_app_has_stopped_reading() {
        let (profile, _listener, requests) = listener();

        ask(profile.path(), Request::Show).unwrap();
        requests.close();

        for request in [Request::Show, Request::Start(Task::Recording)] {
            assert!(ask(profile.path(), request).is_err(), "{request:?}");
        }
    }

    #[test]
    fn connections_that_say_nothing_stop_neither_requests_nor_the_end() {
        let (profile, listener, requests) = listener();
        let connect = || UnixStream::connect(&listener.path).unwrap();

        drop(connect());
        ask(profile.path(), Request::Show).unwrap();
        assert_eq!(requests.try_recv(), Ok(Request::Show));

        // The listener waits for the first one, and the others are still in line.
        let silent = [(); 3].map(|()| connect());

        drop(listener);
        assert!(requests.is_closed(), "the listener has ended");
        drop(silent);
        assert!(ask(profile.path(), Request::Show).is_err());
    }

    #[test]
    fn unknown_requests_get_no_answer() {
        let (_profile, listener, requests) = listener();
        let mut stream = UnixStream::connect(&listener.path).unwrap();
        let mut answer = Vec::new();

        stream.write_all(&[u8::MAX]).unwrap();
        stream.read_to_end(&mut answer).unwrap();

        assert_eq!(answer, b"");
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn only_the_owner_can_reach_the_socket() {
        let (_profile, listener, _requests) = listener();
        let mode = fs::metadata(&listener.path).unwrap().permissions().mode();

        assert_eq!(mode & 0o777, 0o600);
    }
}
