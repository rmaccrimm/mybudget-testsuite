//! SPEC 1.4: end of file on stdin before the server is listening means it exits with status
//! 0 without printing 1.3's line, however its threads are scheduled. These tests give it
//! stdin with nothing left to read, which 1.4 says is at end of file from the start (pipes,
//! named pipes and sockets whose other end closed or shut down writing with nothing in
//! them, an empty file), and keep the machine's CPUs busy while it starts, as when the
//! judge runs tests side by side, so a server that only usually notices the end of file in
//! time is caught.
//!
//! With text still waiting when the other end closed, end of file comes when the server's
//! reads reach it, so it may print 1.3's line first; it must still exit with status 0.
//!
//! Only one of these tests loads the CPUs at a time, even when each runs in a process of its
//! own and several run at once, as the judge runs them (`LoadLock`), so the load stays
//! bounded and other tests' tight waits aren't starved.

use std::fs::{File, TryLockError};
use std::io::Write;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::fd::OwnedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mybudget_testsuite::{Launch, spawn_lock};

/// For stdin that is at end of file before the server has started: startup's time, plus a
/// second.
const STARTUP_AND_EXIT_WITHIN: Duration = Duration::from_secs(10);

/// How many times to start each server, so one that only sometimes prints `listening on`
/// first is caught.
const RUNS: usize = 40;

/// Runs for a named pipe, which some servers check less directly than an anonymous one.
const FIFO_RUNS: usize = 150;

/// Held by each test in this process while it loads the CPUs.
static LOAD_LOCK: Mutex<()> = Mutex::new(());

/// How long a test waits for another's load to end before loading the CPUs anyway. Each
/// test here takes a few seconds, so this covers many tests ahead of it in the queue, and
/// stays well inside the judge's time for one test.
const LOAD_LOCK_WAIT: Duration = Duration::from_secs(30);

/// Held by a test while it loads the CPUs, so only one of these tests does at a time, in this
/// process or any other. Across processes it is an `flock` on this test binary, which every
/// test running from it can read and none writes to. The file is opened close-on-exec, so the
/// servers started meanwhile don't hold it.
struct LoadLock {
    _file: Option<File>,
    _in_process: MutexGuard<'static, ()>,
}

impl LoadLock {
    fn take() -> LoadLock {
        let in_process = LOAD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // If the binary can't be opened or locked, the in-process lock is still held.
        let file = std::env::current_exe().and_then(File::open).ok();
        if let Some(file) = &file {
            let deadline = Instant::now() + LOAD_LOCK_WAIT;
            loop {
                match file.try_lock() {
                    Ok(()) => break,
                    Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    // Better a heavier load for a while than a test timed out by waiting.
                    Err(_) => break,
                }
            }
        }
        LoadLock {
            _file: file,
            _in_process: in_process,
        }
    }
}

/// Keeps every CPU busy, twice over, until dropped.
struct Busy {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl Busy {
    fn start() -> Busy {
        let stop = Arc::new(AtomicBool::new(false));
        let n = std::thread::available_parallelism().map_or(4, |n| n.get()) * 2;
        let threads = (0..n)
            .map(|_| {
                let stop = Arc::clone(&stop);
                std::thread::spawn(move || {
                    let mut x: u64 = 1;
                    while !stop.load(Ordering::Relaxed) {
                        for _ in 0..10_000 {
                            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
                        }
                        std::hint::black_box(x);
                    }
                })
            })
            .collect();
        Busy { stop, threads }
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

/// Starts a server `RUNS` times, with the CPUs busy, with stdin from `stdin()`, whose end
/// of file has come before the server starts, and asserts that each run exits with status 0
/// without ever printing 1.3's line. `stdin` returns the server's stdin and anything that
/// must stay alive until the run ends (such as a socket's peer, which shut down writing but
/// is still open).
fn assert_never_listens<K>(stdin: impl Fn() -> (Stdio, K), what: &str) {
    assert_never_listens_in(RUNS, stdin, what);
}

/// `assert_never_listens` with `runs` runs.
fn assert_never_listens_in<K>(runs: usize, stdin: impl Fn() -> (Stdio, K), what: &str) {
    let _load = LoadLock::take();
    let _busy = Busy::start();
    for run in 1..=runs {
        let (stdio, keep) = stdin();
        let finished = Launch::new()
            .exit_on_stdin_eof("1")
            .stdin(stdio)
            .run_unless_listening(STARTUP_AND_EXIT_WITHIN);
        drop(keep);
        assert!(
            !finished.printed_listening(),
            "{what} (run {run}, CPUs busy): stdin was at end of file before the server \
             started, yet it printed {:?}",
            finished.stdout
        );
        assert_eq!(
            finished.status.code(),
            Some(0),
            "{what} (run {run}, CPUs busy): exited with {}",
            finished.status
        );
    }
}

/// Starts a server `runs` times, with the CPUs busy, with stdin from `stdin()`, whose other
/// end closed with text still waiting before the server started, and asserts that each run
/// exits with status 0 within startup's time plus a second. It may print 1.3's line first:
/// end of file comes only when its reads reach it.
fn assert_exits_with_0_in<K>(runs: usize, stdin: impl Fn() -> (Stdio, K), what: &str) {
    let _load = LoadLock::take();
    let _busy = Busy::start();
    for run in 1..=runs {
        let (stdio, keep) = stdin();
        let finished = Launch::new()
            .exit_on_stdin_eof("1")
            .stdin(stdio)
            .run(STARTUP_AND_EXIT_WITHIN);
        drop(keep);
        assert_eq!(
            finished.status.code(),
            Some(0),
            "{what} (run {run}, CPUs busy): exited with {}; stdout {:?}",
            finished.status,
            finished.stdout
        );
    }
}

fn stdio(fd: impl Into<OwnedFd>) -> Stdio {
    Stdio::from(fd.into())
}

/// A pipe whose write end has written `text` and closed, as its read end.
fn closed_pipe(text: &[u8], non_blocking: bool) -> (Stdio, ()) {
    let _lock = spawn_lock();
    let (reader, mut writer) = std::io::pipe().expect("failed to make a pipe");
    writer.write_all(text).expect("failed to write to the pipe");
    drop(writer);
    // Wrapped only to set its blocking mode; it is still a pipe.
    let reader = UnixStream::from(OwnedFd::from(reader));
    reader
        .set_nonblocking(non_blocking)
        .expect("failed to set the pipe's blocking mode");
    (stdio(reader), ())
}

fn socket_pair() -> (UnixStream, UnixStream) {
    let _lock = spawn_lock();
    UnixStream::pair().expect("failed to make a socket pair")
}

fn tcp_pair() -> (TcpStream, TcpStream) {
    let _lock = spawn_lock();
    let listener = TcpListener::bind("127.0.0.1:0").expect("failed to listen on localhost");
    let peer =
        TcpStream::connect(listener.local_addr().unwrap()).expect("failed to connect on localhost");
    let (stdin, _) = listener.accept().expect("failed to accept on localhost");
    (stdin, peer)
}

/// A directory of the test's own, removed when dropped.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "mybudget-eof-first-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("failed to make a directory");
        Dir(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `O_NONBLOCK`, so a named pipe can be opened for reading before it has a writer.
#[cfg(target_os = "macos")]
const O_NONBLOCK: i32 = 0x0004;
#[cfg(not(target_os = "macos"))]
const O_NONBLOCK: i32 = 0o4000;

/// A named pipe (FIFO) whose one writer has written `text` and closed, as its read end, in
/// blocking mode unless `non_blocking`. The directory holding it lives as long as the run.
fn closed_fifo(text: &[u8], non_blocking: bool) -> (Stdio, Dir) {
    let dir = Dir::new();
    let path = dir.0.join("stdin.fifo");
    let status = Command::new("mkfifo")
        .arg(&path)
        .status()
        .expect("failed to run mkfifo");
    assert!(status.success(), "mkfifo failed: {status}");
    let _lock = spawn_lock();
    let reader = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(&path)
        .expect("failed to open the named pipe for reading");
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("failed to open the named pipe for writing");
    writer
        .write_all(text)
        .expect("failed to write to the named pipe");
    drop(writer);
    let reader = UnixStream::from(OwnedFd::from(reader));
    reader
        .set_nonblocking(non_blocking)
        .expect("failed to set the named pipe's blocking mode");
    (stdio(reader), dir)
}

#[test]
fn spec_1_4_never_prints_listening_when_stdin_is_dev_null_with_the_cpus_busy() {
    assert_never_listens(|| (Stdio::null(), ()), "stdin /dev/null");
}

#[test]
fn spec_1_4_never_prints_listening_when_a_stdin_pipe_closed_before_it_started_with_the_cpus_busy() {
    assert_never_listens(
        || closed_pipe(b"", false),
        "stdin a pipe whose write end closed before the server started",
    );
}

#[test]
fn spec_1_4_exits_with_status_0_when_a_stdin_pipe_closed_with_text_in_it() {
    assert_exits_with_0_in(
        RUNS,
        || closed_pipe(b"hello\n", false),
        "stdin a pipe written to and closed before the server started",
    );
}

#[test]
fn spec_1_4_never_prints_listening_when_a_stdin_pipe_was_emptied_before_it_closed() {
    // Text went in and was read back out before the write end closed: nothing is left to
    // read, so stdin is at end of file from the start.
    assert_never_listens(
        || {
            let _lock = spawn_lock();
            let (mut reader, mut writer) = std::io::pipe().expect("failed to make a pipe");
            writer.write_all(b"hello\n").expect("failed to write to the pipe");
            let mut back = [0u8; 6];
            std::io::Read::read_exact(&mut reader, &mut back).expect("failed to read it back");
            drop(writer);
            (stdio(reader), ())
        },
        "stdin a pipe whose text was read back out before its write end closed",
    );
}

#[test]
fn spec_1_4_never_prints_listening_when_a_stdin_socket_was_emptied_before_it_closed() {
    assert_never_listens(
        || {
            let (mut ours, mut theirs) = socket_pair();
            theirs.write_all(b"hello\n").expect("failed to write");
            let mut back = [0u8; 6];
            std::io::Read::read_exact(&mut ours, &mut back).expect("failed to read it back");
            drop(theirs);
            (stdio(ours), ())
        },
        "stdin a socket whose text was read back out before its peer closed",
    );
}

#[test]
fn spec_1_4_never_prints_listening_when_a_non_blocking_stdin_pipe_closed_before_it_started() {
    assert_never_listens(
        || closed_pipe(b"", true),
        "stdin a non-blocking pipe whose write end closed before the server started",
    );
}

#[test]
fn spec_1_4_never_prints_listening_when_a_stdin_fifo_closed_before_it_started() {
    assert_never_listens_in(
        FIFO_RUNS,
        || closed_fifo(b"", false),
        "stdin a named pipe whose writer closed before the server started",
    );
}

#[test]
fn spec_1_4_exits_with_status_0_when_a_stdin_fifo_closed_with_text_in_it() {
    assert_exits_with_0_in(
        RUNS,
        || closed_fifo(b"hello\n", false),
        "stdin a named pipe written to and closed before the server started",
    );
}

#[test]
fn spec_1_4_never_prints_listening_when_a_non_blocking_stdin_fifo_closed_before_it_started() {
    assert_never_listens_in(
        FIFO_RUNS,
        || closed_fifo(b"", true),
        "stdin a non-blocking named pipe whose writer closed before the server started",
    );
}

#[test]
fn spec_1_4_never_prints_listening_when_a_stdin_socket_closed_before_it_started() {
    assert_never_listens(
        || {
            let (ours, theirs) = socket_pair();
            drop(theirs);
            (stdio(ours), ())
        },
        "stdin a socket whose peer closed before the server started",
    );
}

#[test]
fn spec_1_4_exits_with_status_0_when_a_stdin_socket_closed_with_text_in_it() {
    assert_exits_with_0_in(
        RUNS,
        || {
            let (ours, mut theirs) = socket_pair();
            theirs.write_all(b"hello\n").expect("failed to write");
            drop(theirs);
            (stdio(ours), ())
        },
        "stdin a socket written to and closed before the server started",
    );
}

#[test]
fn spec_1_4_never_prints_listening_when_a_stdin_socket_shut_down_for_writing_before_it_started() {
    assert_never_listens(
        || {
            let (ours, theirs) = socket_pair();
            theirs
                .shutdown(Shutdown::Write)
                .expect("failed to shut down");
            (stdio(ours), theirs)
        },
        "stdin a socket whose peer shut down writing before the server started",
    );
}

#[test]
fn spec_1_4_never_prints_listening_when_a_non_blocking_stdin_socket_shut_down_before_it_started() {
    assert_never_listens(
        || {
            let (ours, theirs) = socket_pair();
            theirs
                .shutdown(Shutdown::Write)
                .expect("failed to shut down");
            ours.set_nonblocking(true)
                .expect("failed to make the socket non-blocking");
            (stdio(ours), theirs)
        },
        "stdin a non-blocking socket whose peer shut down writing before the server started",
    );
}

#[test]
fn spec_1_4_never_prints_listening_when_a_tcp_stdin_shut_down_for_writing_before_it_started() {
    assert_never_listens(
        || {
            let (ours, theirs) = tcp_pair();
            theirs
                .shutdown(Shutdown::Write)
                .expect("failed to shut down");
            // Let the FIN arrive before the server starts.
            std::thread::sleep(Duration::from_millis(20));
            (stdio(ours), theirs)
        },
        "stdin a TCP connection whose peer shut down writing before the server started",
    );
}

#[test]
fn spec_1_4_never_prints_listening_when_a_tcp_stdin_closed_before_it_started() {
    assert_never_listens(
        || {
            let (ours, theirs) = tcp_pair();
            drop(theirs);
            std::thread::sleep(Duration::from_millis(20));
            (stdio(ours), ())
        },
        "stdin a TCP connection whose peer closed before the server started",
    );
}

#[test]
fn spec_1_4_never_prints_listening_when_stdin_is_an_empty_file() {
    assert_never_listens(
        || {
            let dir = Dir::new();
            let path = dir.0.join("stdin.txt");
            std::fs::write(&path, b"").expect("failed to write the file");
            let _lock = spawn_lock();
            let file = std::fs::File::open(&path).expect("failed to open the file");
            (stdio(file), dir)
        },
        "stdin an empty file",
    );
}
