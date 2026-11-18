//! SPEC 1.4 with standard inputs other than a plain blocking pipe: a pipe or socket in
//! non-blocking mode, a socket whose peer closes it or only shuts down writing, and a
//! regular file. Whatever stdin is, `MYBUDGET_EXIT_ON_STDIN_EOF=1` makes the server exit with
//! status 0 within one second of stdin reaching end of file, and not before; without it, the
//! server never reads stdin.

use std::fs::File;
use std::io::{Seek, Write};
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::sleep;
use std::time::Duration;

use mybudget_testsuite::{Launch, Server, assert_status, id_of, json, spawn_lock, str_field};

/// How soon after its stdin reaches end of file the server must have exited.
const EXIT_WITHIN: Duration = Duration::from_secs(1);

/// How long to watch a server that must not exit. Longer than `EXIT_WITHIN`.
const STAYS_UP_FOR: Duration = Duration::from_millis(1500);

/// For stdin that is at end of file before the server has started: startup's time, plus a
/// second.
const STARTUP_AND_EXIT_WITHIN: Duration = Duration::from_secs(10);

/// Asserts that the server is up and its data works: `/health`, and a plan created, read
/// and listed.
fn assert_serving(server: &Server, what: &str) {
    let res = server.get("/health");
    assert_status(&res, 200, &format!("{what}: GET /health"));
    assert_eq!(res.text(), "ok", "{what}: GET /health");
    let plan = server.create_plan(&json!({"name": "Household"}));
    let id = id_of(&plan);
    assert_eq!(
        str_field(&server.get_json(&format!("/plans/{id}")), "name"),
        "Household",
        "{what}"
    );
    let plans = server.list("/plans");
    assert!(
        plans.iter().any(|p| p["id"] == plan["id"]),
        "{what}: GET /plans lacks {plan}: {plans:?}"
    );
}

/// A connected pair of Unix sockets: the server's stdin and the end the test holds.
fn socket_pair() -> (UnixStream, UnixStream) {
    let _lock = spawn_lock();
    UnixStream::pair().expect("failed to create a socket pair")
}

/// A pipe, as `(read end, write end)`, the read end wrapped so it can be put in
/// non-blocking mode (which only sets the descriptor's flag; it is still a pipe).
fn pipe_pair() -> (UnixStream, std::io::PipeWriter) {
    let (reader, writer) = {
        let _lock = spawn_lock();
        std::io::pipe().expect("failed to create a pipe")
    };
    (UnixStream::from(OwnedFd::from(reader)), writer)
}

/// `stream` as a child's stdin.
fn as_stdin(stream: UnixStream) -> Stdio {
    Stdio::from(OwnedFd::from(stream))
}

/// Starts a server with `MYBUDGET_EXIT_ON_STDIN_EOF=1` and stdin `stdin`.
fn start_exiting(stdin: UnixStream) -> Server {
    Launch::new()
        .exit_on_stdin_eof("1")
        .stdin(as_stdin(stdin))
        .start()
}

#[test]
fn spec_1_4_keeps_serving_while_a_non_blocking_stdin_pipe_stays_open() {
    // The pipe is open, so stdin hasn't reached end of file, though a read from it finds
    // nothing yet and, the descriptor being non-blocking, returns at once.
    let (reader, mut writer) = pipe_pair();
    reader
        .set_nonblocking(true)
        .expect("failed to make the pipe non-blocking");
    let mut server = start_exiting(reader);
    sleep(STAYS_UP_FOR);
    server
        .process
        .assert_running("non-blocking stdin pipe open, nothing written");
    assert_serving(&server, "non-blocking stdin pipe open, nothing written");
    writer.write_all(b"some text\n").unwrap();
    sleep(STAYS_UP_FOR);
    server
        .process
        .assert_running("non-blocking stdin pipe open, after text");
    assert_serving(&server, "non-blocking stdin pipe open, after text");
    drop(writer);
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "after the non-blocking stdin pipe closed");
}

#[test]
fn spec_1_4_keeps_serving_while_a_non_blocking_stdin_socket_stays_open() {
    let (stdin, mut peer) = socket_pair();
    stdin
        .set_nonblocking(true)
        .expect("failed to make the socket non-blocking");
    let mut server = start_exiting(stdin);
    sleep(STAYS_UP_FOR);
    server
        .process
        .assert_running("non-blocking stdin socket open, nothing written");
    assert_serving(&server, "non-blocking stdin socket open, nothing written");
    peer.write_all(b"some text\n").unwrap();
    sleep(STAYS_UP_FOR);
    server
        .process
        .assert_running("non-blocking stdin socket open, after text");
    assert_serving(&server, "non-blocking stdin socket open, after text");
    drop(peer);
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "after the non-blocking stdin socket closed");
}

#[test]
fn spec_1_4_exits_with_status_0_when_a_stdin_socket_is_closed() {
    let (stdin, mut peer) = socket_pair();
    let mut server = start_exiting(stdin);
    sleep(STAYS_UP_FOR);
    server.process.assert_running("stdin socket open");
    assert_serving(&server, "stdin socket open");
    peer.write_all(b"exit\nsome text").unwrap();
    sleep(Duration::from_millis(300));
    server
        .process
        .assert_running("stdin socket open, after text");
    drop(peer);
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "after the stdin socket closed");
}

#[test]
fn spec_1_4_exits_with_status_0_when_a_stdin_socket_is_shut_down_for_writing() {
    // The peer stays open but sends nothing more, so stdin reaches end of file.
    let (stdin, peer) = socket_pair();
    let mut server = start_exiting(stdin);
    assert_serving(&server, "stdin socket open");
    server.process.assert_running("stdin socket open");
    peer.shutdown(Shutdown::Write)
        .expect("failed to shut the socket down for writing");
    server.process.assert_exits_with_0(
        EXIT_WITHIN,
        "after the stdin socket's peer shut down writing",
    );
    drop(peer);
}

/// A temporary file holding `contents`, removed when dropped.
struct TempFile(std::path::PathBuf);

impl TempFile {
    fn new(tag: &str, contents: &[u8]) -> TempFile {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let path =
            std::env::temp_dir().join(format!("mybudget-stdin-{}-{tag}-{n}", std::process::id()));
        std::fs::write(&path, contents).expect("failed to write a temporary file");
        TempFile(path)
    }

    /// Opens the file for reading, under the spawn lock so no other test's child inherits
    /// it.
    fn open(&self) -> File {
        let _lock = spawn_lock();
        File::open(&self.0).expect("failed to open a temporary file")
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn spec_1_4_exits_with_status_0_when_stdin_is_a_file() {
    // A regular file reaches end of file once read to its end.
    let mut contents = b"exit\nquit\n".to_vec();
    contents.extend(std::iter::repeat_n(b'x', 256 * 1024));
    contents.extend_from_slice(b"\nno newline at the end");
    let file = TempFile::new("exits", &contents);
    let mut process = Launch::new()
        .exit_on_stdin_eof("1")
        .stdin(Stdio::from(file.open()))
        .spawn();
    process.assert_exits_with_0(STARTUP_AND_EXIT_WITHIN, "stdin a regular file");
}

#[test]
fn spec_1_4_exits_with_status_0_when_stdin_is_an_empty_file() {
    let file = TempFile::new("empty", b"");
    let mut process = Launch::new()
        .exit_on_stdin_eof("1")
        .stdin(Stdio::from(file.open()))
        .spawn();
    process.assert_exits_with_0(STARTUP_AND_EXIT_WITHIN, "stdin an empty regular file");
}

/// Starts a server with the given `MYBUDGET_EXIT_ON_STDIN_EOF` (unset if `None`) and stdin a
/// regular file, and asserts that it keeps serving and that the file's offset, which the
/// server's stdin shares with the test's copy, hasn't moved: the server read none of it.
fn assert_never_reads_stdin_file(value: Option<&str>) {
    let file = TempFile::new("unread", b"exit\nsome text the server must not read\n");
    let stdin = file.open();
    let mut probe = stdin
        .try_clone()
        .expect("failed to duplicate the file descriptor");
    let launch = Launch::new().stdin(Stdio::from(stdin));
    let launch = match value {
        Some(v) => launch.exit_on_stdin_eof(v),
        None => launch,
    };
    let mut server = launch.start();
    let what = format!("MYBUDGET_EXIT_ON_STDIN_EOF={value:?}, stdin a regular file");
    sleep(STAYS_UP_FOR);
    server.process.assert_running(&what);
    assert_serving(&server, &what);
    let offset = probe
        .stream_position()
        .expect("failed to read the file offset");
    assert_eq!(
        offset, 0,
        "{what}: stdin's offset moved to {offset}, so the server read its stdin"
    );
}

#[test]
fn spec_1_4_without_the_variable_never_reads_a_stdin_file() {
    assert_never_reads_stdin_file(None);
}

#[test]
fn spec_1_4_never_reads_a_stdin_file_when_the_variable_isnt_1() {
    for value in ["0", "", "yes", "1 "] {
        assert_never_reads_stdin_file(Some(value));
    }
}

#[test]
fn spec_1_4_exits_with_status_0_while_requests_are_in_flight() {
    let mut server = Launch::new().exit_on_stdin_eof("1").stdin_pipe().start();
    assert_serving(&server, "before the load");
    let stop = Arc::new(AtomicBool::new(false));
    let answered = Arc::new(AtomicUsize::new(0));
    let mut workers = Vec::new();
    for i in 0..8 {
        let client = server.client().clone();
        let base = server.url("");
        let stop = Arc::clone(&stop);
        let answered = Arc::clone(&answered);
        workers.push(std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                // Once the server has gone, requests fail; that's expected.
                let res = if i % 2 == 0 {
                    client
                        .post(format!("{base}/plans"))
                        .header("Content-Type", "application/json")
                        .body(json!({"name": format!("Plan {i}")}).to_string())
                        .send()
                } else {
                    client.get(format!("{base}/plans")).send()
                };
                if res.and_then(|res| res.bytes()).is_ok() {
                    answered.fetch_add(1, Ordering::SeqCst);
                } else {
                    sleep(Duration::from_millis(5));
                }
            }
        }));
    }
    // Let the load build up.
    let before = std::time::Instant::now();
    while answered.load(Ordering::SeqCst) < 200 && before.elapsed() < Duration::from_secs(10) {
        sleep(Duration::from_millis(10));
    }
    server.process.assert_running("under load");
    let n = answered.load(Ordering::SeqCst);
    assert!(n > 0, "no request was answered before stdin closed");
    server.process.close_stdin();
    let status = server.process.wait_exit(EXIT_WITHIN);
    stop.store(true, Ordering::SeqCst);
    for worker in workers {
        let _ = worker.join();
    }
    match status {
        Some(status) => assert_eq!(
            status.code(),
            Some(0),
            "under load, after stdin closed: exited with {status}"
        ),
        None => panic!(
            "under load, after stdin closed: the server was still running after {EXIT_WITHIN:?}"
        ),
    }
}
