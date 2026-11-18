//! SPEC 1.4: with `MYBUDGET_EXIT_ON_STDIN_EOF=1`, only end of file on stdin ends the server.
//! Not its parent exiting, not a long wait with nothing to read, not input that never ends;
//! and end of file still ends it within one second however much input came first. Other
//! variables, whatever their names, don't turn this on.

use std::io::PipeWriter;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::TcpStream;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use mybudget_testsuite::{
    EXIT_ON_STDIN_EOF, Launch, Server, Value, assert_status, id_of, json, reqwest, serde_json,
    server_bin, spawn_lock, str_field,
};

/// How soon after its stdin reaches end of file the server must have exited.
const EXIT_WITHIN: Duration = Duration::from_secs(1);

/// How long to watch a server that must not exit. Longer than `EXIT_WITHIN`.
const STAYS_UP_FOR: Duration = Duration::from_millis(1500);

/// A long wait with nothing to read on stdin.
const LONG_IDLE: Duration = Duration::from_secs(6);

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

/// A pipe, as `(read end, write end)`, the read end wrapped so it can be put in
/// non-blocking mode (which only sets the descriptor's flag; it is still a pipe).
fn pipe_pair() -> (UnixStream, PipeWriter) {
    let (reader, writer) = {
        let _lock = spawn_lock();
        std::io::pipe().expect("failed to create a pipe")
    };
    (UnixStream::from(OwnedFd::from(reader)), writer)
}

/// Puts `fd`'s open file description, which every copy of it shares, in non-blocking mode.
fn set_nonblocking(fd: &impl AsFd) {
    let _lock = spawn_lock();
    let copy = fd
        .as_fd()
        .try_clone_to_owned()
        .expect("failed to duplicate a descriptor");
    // Only to set the flag; the copy is closed straight after.
    UnixStream::from(copy)
        .set_nonblocking(true)
        .expect("failed to make a descriptor non-blocking");
}

/// A connected pair of Unix sockets: the server's stdin and the end the test holds.
fn socket_pair() -> (UnixStream, UnixStream) {
    let _lock = spawn_lock();
    UnixStream::pair().expect("failed to create a socket pair")
}

/// Starts a server with `MYBUDGET_EXIT_ON_STDIN_EOF=1` and stdin `stdin`.
fn start_exiting(stdin: impl Into<OwnedFd>) -> Server {
    Launch::new()
        .exit_on_stdin_eof("1")
        .stdin(Stdio::from(stdin.into()))
        .start()
}

// ---------------------------------------------------------------------------------------
// The parent exits, stdin stays open.

unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

const SIGKILL: i32 = 9;
const ESRCH: i32 = 3;

/// A server whose parent has exited, so the test can't wait for it. Killed when dropped,
/// unless it has been seen to exit.
struct Orphan {
    pid: Option<i32>,
    addr: String,
    client: reqwest::blocking::Client,
}

impl Orphan {
    /// Starts a server with `MYBUDGET_EXIT_ON_STDIN_EOF=1` through a shell that starts it in
    /// the background, its stdin a pipe the test holds, and exits. Returns once the shell has
    /// exited and the server is listening, with the pipe's write end.
    fn start() -> (Orphan, PipeWriter) {
        let (stdin, writer) = pipe_pair();
        let (out_reader, out_writer) = {
            let _lock = spawn_lock();
            std::io::pipe().expect("failed to create a pipe")
        };
        let mut shell = {
            let _lock = spawn_lock();
            let mut cmd = Command::new("/bin/sh");
            // The background job's stdin would be /dev/null without the explicit
            // redirection; `exec` makes `$!` the server's own pid.
            cmd.arg("-c")
                .arg(r#"exec 3<&0; (exec "$0" <&3 3<&-) & echo "pid $!""#)
                .arg(server_bin())
                .env("MYBUDGET_ADDR", "127.0.0.1:0")
                .env(EXIT_ON_STDIN_EOF, "1")
                .stdin(Stdio::from(OwnedFd::from(stdin)))
                .stdout(out_writer)
                .stderr(Stdio::null());
            let shell = cmd.spawn().expect("failed to start /bin/sh");
            drop(cmd);
            shell
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out_reader).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("failed to build HTTP client");
        let mut pid = None;
        let mut addr = None;
        let deadline = Instant::now() + Duration::from_secs(10);
        while pid.is_none() || addr.is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(line) = rx.recv_timeout(left) else {
                // Clean up whichever pid was seen.
                drop(Orphan {
                    pid,
                    addr: String::new(),
                    client,
                });
                panic!(
                    "the server started by a shell didn't print `listening on <addr>` within 10 s"
                );
            };
            if let Some(p) = line.strip_prefix("pid ") {
                pid = Some(
                    p.trim()
                        .parse::<i32>()
                        .expect("the shell printed a bad pid"),
                );
            } else if let Some(a) = line.strip_prefix("listening on ") {
                addr = Some(a.to_owned());
            }
        }
        let orphan = Orphan {
            pid,
            addr: addr.unwrap(),
            client,
        };
        let status = shell.wait().expect("failed to wait for the shell");
        assert!(
            status.success(),
            "the shell that started the server exited with {status}"
        );
        (orphan, writer)
    }

    /// Asserts that the server answers `/health` and creates and reads a plan.
    fn assert_serving(&self, what: &str) {
        let base = format!("http://{}", self.addr);
        let res = self.client.get(format!("{base}/health")).send();
        let res = res.unwrap_or_else(|e| panic!("{what}: GET /health failed: {e}"));
        assert_eq!(res.status().as_u16(), 200, "{what}: GET /health");
        assert_eq!(res.text().unwrap(), "ok", "{what}: GET /health");
        let res = self
            .client
            .post(format!("{base}/plans"))
            .header("Content-Type", "application/json")
            .body(json!({"name": "Household"}).to_string())
            .send()
            .unwrap_or_else(|e| panic!("{what}: POST /plans failed: {e}"));
        assert_eq!(res.status().as_u16(), 201, "{what}: POST /plans");
        let plan: Value =
            serde_json::from_str(&res.text().unwrap()).expect("POST /plans: body isn't JSON");
        let id = id_of(&plan);
        let res = self
            .client
            .get(format!("{base}/plans/{id}"))
            .send()
            .unwrap_or_else(|e| panic!("{what}: GET /plans/{id} failed: {e}"));
        assert_eq!(res.status().as_u16(), 200, "{what}: GET /plans/{id}");
    }

    /// Whether the process is gone.
    fn is_gone(&self) -> bool {
        let Some(pid) = self.pid else { return true };
        // SAFETY: signal 0 only checks that the process exists.
        let r = unsafe { kill(pid, 0) };
        r == -1 && std::io::Error::last_os_error().raw_os_error() == Some(ESRCH)
    }

    /// Asserts that the server stops listening within `within`, and that its process is gone
    /// soon after (allowing for the system to reap it).
    fn assert_exits(&mut self, within: Duration, what: &str) {
        let deadline = Instant::now() + within;
        loop {
            match TcpStream::connect(&self.addr) {
                Err(e) if e.kind() == ErrorKind::ConnectionRefused => break,
                _ if Instant::now() >= deadline => {
                    panic!("{what}: the server was still listening after {within:?}")
                }
                _ => sleep(Duration::from_millis(10)),
            }
        }
        let reaped_by = Instant::now() + Duration::from_secs(2);
        while !self.is_gone() {
            assert!(
                Instant::now() < reaped_by,
                "{what}: the server stopped listening but its process stayed"
            );
            sleep(Duration::from_millis(10));
        }
        self.pid = None;
    }
}

impl Drop for Orphan {
    fn drop(&mut self) {
        if let Some(pid) = self.pid {
            // SAFETY: plain syscall; the pid is the server's, not yet seen to exit.
            unsafe { kill(pid, SIGKILL) };
        }
    }
}

#[test]
fn spec_1_4_keeps_running_after_the_process_that_started_it_exits() {
    // Only end of file ends the server: its parent exiting while stdin stays open, held by
    // another process (the test), doesn't.
    let (mut server, mut writer) = Orphan::start();
    sleep(STAYS_UP_FOR);
    server.assert_serving("parent exited, stdin open");
    writer.write_all(b"some text\n").unwrap();
    sleep(STAYS_UP_FOR);
    server.assert_serving("parent exited, stdin open, after text");
    drop(writer);
    server.assert_exits(EXIT_WITHIN, "parent exited, after stdin closed");
}

// ---------------------------------------------------------------------------------------
// Input that never ends, a long wait, and a flood.

#[test]
fn spec_1_4_keeps_serving_while_stdin_never_ends() {
    // /dev/zero always has more to read and never reaches end of file; what the server reads
    // is ignored.
    let zero = {
        let _lock = spawn_lock();
        std::fs::File::open("/dev/zero").expect("failed to open /dev/zero")
    };
    let mut server = Launch::new()
        .exit_on_stdin_eof("1")
        .stdin(Stdio::from(zero))
        .start();
    let since = Instant::now();
    while since.elapsed() < 2 * STAYS_UP_FOR {
        server.process.assert_running("stdin /dev/zero");
        assert_serving(&server, "stdin /dev/zero");
        sleep(Duration::from_millis(100));
    }
    server.process.assert_running("stdin /dev/zero");
}

#[test]
fn spec_1_4_keeps_running_through_a_long_wait_with_nothing_on_stdin() {
    // However long reads find nothing waiting, stdin hasn't reached end of file.
    let (pipe, pipe_writer) = pipe_pair();
    pipe.set_nonblocking(true)
        .expect("failed to make the pipe non-blocking");
    let (socket, socket_peer) = socket_pair();
    socket
        .set_nonblocking(true)
        .expect("failed to make the socket non-blocking");
    let mut servers = vec![
        (
            "blocking stdin pipe",
            Launch::new().exit_on_stdin_eof("1").stdin_pipe().start(),
            None,
        ),
        (
            "non-blocking stdin pipe",
            start_exiting(pipe),
            Some(OwnedFd::from(pipe_writer)),
        ),
        (
            "non-blocking stdin socket",
            start_exiting(socket),
            Some(OwnedFd::from(socket_peer)),
        ),
    ];
    let since = Instant::now();
    while since.elapsed() < LONG_IDLE {
        sleep(Duration::from_millis(200));
        for (what, server, _) in &mut servers {
            server.process.assert_running(&format!(
                "{what}, nothing written for {:?}",
                since.elapsed()
            ));
        }
    }
    for (what, server, writer) in &mut servers {
        assert_serving(
            server,
            &format!("{what}, after {LONG_IDLE:?} with nothing written"),
        );
        match writer.take() {
            Some(writer) => drop(writer),
            None => server.process.close_stdin(),
        }
        server.process.assert_exits_with_0(
            EXIT_WITHIN,
            &format!("{what}, after {LONG_IDLE:?}, then closed"),
        );
    }
}

/// Writes to `writer`, made non-blocking, until a write would block (the pipe or socket is
/// full) or 8 MiB have gone in.
fn fill(writer: &mut (impl Write + AsFd)) {
    set_nonblocking(writer);
    let chunk = [b'y'; 64 * 1024];
    let mut total = 0;
    while total < 8 << 20 {
        match writer.write(&chunk) {
            Ok(n) => total += n,
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => panic!("writing to the server's stdin failed: {e}"),
        }
    }
}

/// Keeps `writer` full for a while, as the server serves, then fills it one last time and
/// closes it: the server must exit within one second, however much was still waiting.
fn assert_exits_after_a_flood(mut server: Server, mut writer: impl Write + AsFd, what: &str) {
    let since = Instant::now();
    while since.elapsed() < STAYS_UP_FOR {
        fill(&mut writer);
        server.process.assert_running(&format!("{what}, flooded"));
        assert_serving(&server, &format!("{what}, flooded"));
    }
    fill(&mut writer);
    drop(writer);
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, &format!("{what}, full when it closed"));
}

#[test]
fn spec_1_4_exits_within_one_second_when_a_full_stdin_pipe_closes() {
    let (reader, writer) = pipe_pair();
    let server = start_exiting(reader);
    assert_exits_after_a_flood(server, writer, "stdin pipe");
}

#[test]
fn spec_1_4_exits_within_one_second_when_a_full_non_blocking_stdin_pipe_closes() {
    let (reader, writer) = pipe_pair();
    reader
        .set_nonblocking(true)
        .expect("failed to make the pipe non-blocking");
    let server = start_exiting(reader);
    assert_exits_after_a_flood(server, writer, "non-blocking stdin pipe");
}

#[test]
fn spec_1_4_exits_within_one_second_when_a_full_stdin_socket_closes() {
    let (stdin, peer) = socket_pair();
    let server = start_exiting(stdin);
    assert_exits_after_a_flood(server, peer, "stdin socket");
}

// ---------------------------------------------------------------------------------------
// Other variables.

#[test]
fn spec_1_4_variables_with_other_names_dont_enable_exiting() {
    // With MYBUDGET_EXIT_ON_STDIN_EOF unset, end of file on stdin changes nothing, whatever
    // else is set to 1.
    let names = [
        "mybudget_exit_on_stdin_eof",
        "Mybudget_Exit_On_Stdin_Eof",
        "MYBUDGET_EXIT_ON_STDIN",
        "MYBUDGET_EXIT_ON_STDIN_EOF_",
        "EXIT_ON_STDIN_EOF",
        "_MYBUDGET_EXIT_ON_STDIN_EOF",
    ];
    let mut servers: Vec<(Server, &str)> = names
        .iter()
        .map(|&name| (Launch::new().env(name, "1").stdin_pipe().start(), name))
        .collect();
    for (server, _) in &mut servers {
        server.process.write_stdin(b"text\n");
        server.process.close_stdin();
    }
    sleep(STAYS_UP_FOR);
    for (server, name) in &mut servers {
        let what = format!("{EXIT_ON_STDIN_EOF} unset, {name}=1, after stdin closed");
        server.process.assert_running(&what);
        assert_serving(server, &what);
    }
}
