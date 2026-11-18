//! SPEC 1.4: with `MYBUDGET_EXIT_ON_STDIN_EOF=1`, only end of file on stdin ends the server.
//! A read that finds nothing waiting, as on a non-blocking pipe or socket, isn't end of file:
//! not when stdin turns non-blocking after the server has started, nor however often a read
//! finds it empty. End of file on a non-blocking stdin still makes the server exit with
//! status 0 within one second, however it arrives.

use std::io::Write;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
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

/// A pipe, as `(read end, write end)`, the read end wrapped so it can be put in
/// non-blocking mode (which only sets the descriptor's flag; it is still a pipe).
fn pipe_pair() -> (UnixStream, std::io::PipeWriter) {
    let (reader, writer) = {
        let _lock = spawn_lock();
        std::io::pipe().expect("failed to create a pipe")
    };
    (UnixStream::from(OwnedFd::from(reader)), writer)
}

/// A connected pair of Unix sockets: the server's stdin and the end the test holds.
fn socket_pair() -> (UnixStream, UnixStream) {
    let _lock = spawn_lock();
    UnixStream::pair().expect("failed to create a socket pair")
}

/// A connected pair of TCP sockets on localhost: the server's stdin and the end the test
/// holds.
fn tcp_pair() -> (TcpStream, TcpStream) {
    let _lock = spawn_lock();
    let listener = TcpListener::bind("127.0.0.1:0").expect("failed to listen on localhost");
    let peer =
        TcpStream::connect(listener.local_addr().unwrap()).expect("failed to connect on localhost");
    let (stdin, _) = listener.accept().expect("failed to accept on localhost");
    (stdin, peer)
}

/// Starts a server with `MYBUDGET_EXIT_ON_STDIN_EOF=1` and stdin `stdin`.
fn start_exiting(stdin: impl Into<OwnedFd>) -> Server {
    Launch::new()
        .exit_on_stdin_eof("1")
        .stdin(Stdio::from(stdin.into()))
        .start()
}

/// Watches a server whose stdin was made non-blocking while it ran: text written to it
/// wakes any read already waiting, so the server's next read finds nothing. It must keep
/// serving, then exit once `writer`, the only writer, closes.
fn assert_survives_turning_non_blocking(
    mut server: Server,
    shared: &UnixStream,
    mut writer: impl Write,
    what: &str,
) {
    sleep(Duration::from_millis(300));
    server
        .process
        .assert_running(&format!("{what}, still blocking"));
    shared
        .set_nonblocking(true)
        .expect("failed to make the server's stdin non-blocking");
    sleep(Duration::from_millis(300));
    server
        .process
        .assert_running(&format!("{what}, just made non-blocking"));
    writer.write_all(b"some text\n").unwrap();
    sleep(STAYS_UP_FOR);
    server
        .process
        .assert_running(&format!("{what}, made non-blocking, after text"));
    assert_serving(&server, &format!("{what}, made non-blocking, after text"));
    writer.write_all(b"more text\n").unwrap();
    sleep(STAYS_UP_FOR);
    server
        .process
        .assert_running(&format!("{what}, made non-blocking, after more text"));
    assert_serving(
        &server,
        &format!("{what}, made non-blocking, after more text"),
    );
    drop(writer);
    server.process.assert_exits_with_0(
        EXIT_WITHIN,
        &format!("{what}, made non-blocking, after it closed"),
    );
}

#[test]
fn spec_1_4_keeps_serving_when_a_stdin_pipe_turns_non_blocking_after_startup() {
    // The test keeps a second descriptor for the server's end of the pipe. The two share the
    // non-blocking flag, so setting it through the test's copy sets it for the server too.
    let (reader, writer) = pipe_pair();
    let shared = reader
        .try_clone()
        .expect("failed to duplicate the pipe's read end");
    // Closing the write end still ends the server's input: end of file depends on the
    // writers alone.
    let server = start_exiting(reader);
    assert_survives_turning_non_blocking(server, &shared, writer, "stdin pipe");
}

#[test]
fn spec_1_4_keeps_serving_when_a_stdin_socket_turns_non_blocking_after_startup() {
    let (stdin, peer) = socket_pair();
    let shared = stdin
        .try_clone()
        .expect("failed to duplicate the server's socket");
    let server = start_exiting(stdin);
    assert_survives_turning_non_blocking(server, &shared, peer, "stdin socket");
}

#[test]
fn spec_1_4_keeps_serving_while_text_trickles_into_a_non_blocking_stdin_pipe() {
    // Between writes, each read finds nothing waiting.
    let (reader, mut writer) = pipe_pair();
    reader
        .set_nonblocking(true)
        .expect("failed to make the pipe non-blocking");
    // Text is already waiting when the server starts.
    writer.write_all(b"waiting at startup\n").unwrap();
    let mut server = start_exiting(reader);
    for i in 0..12 {
        writer.write_all(format!("line {i}\n").as_bytes()).unwrap();
        sleep(Duration::from_millis(150));
        server
            .process
            .assert_running(&format!("non-blocking stdin pipe, after line {i}"));
        if i % 4 == 3 {
            assert_serving(&server, &format!("non-blocking stdin pipe, after line {i}"));
        }
    }
    sleep(STAYS_UP_FOR);
    server
        .process
        .assert_running("non-blocking stdin pipe, after the lines");
    assert_serving(&server, "non-blocking stdin pipe, after the lines");
    drop(writer);
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "after the non-blocking stdin pipe closed");
}

#[test]
fn spec_1_4_exits_with_status_0_when_a_non_blocking_stdin_pipe_is_closed_before_startup() {
    // A read finds the text, then end of file, never "nothing waiting".
    let (reader, mut writer) = pipe_pair();
    reader
        .set_nonblocking(true)
        .expect("failed to make the pipe non-blocking");
    writer.write_all(b"exit\nsome text").unwrap();
    drop(writer);
    let mut process = Launch::new()
        .exit_on_stdin_eof("1")
        .stdin(Stdio::from(OwnedFd::from(reader)))
        .spawn();
    process.assert_exits_with_0(
        STARTUP_AND_EXIT_WITHIN,
        "stdin a non-blocking pipe already closed",
    );
}

#[test]
fn spec_1_4_exits_with_status_0_when_a_non_blocking_stdin_socket_is_shut_down_for_writing() {
    // The peer stays open but sends nothing more, so stdin reaches end of file.
    let (stdin, peer) = socket_pair();
    stdin
        .set_nonblocking(true)
        .expect("failed to make the socket non-blocking");
    let mut server = start_exiting(stdin);
    sleep(Duration::from_millis(300));
    server
        .process
        .assert_running("non-blocking stdin socket open");
    assert_serving(&server, "non-blocking stdin socket open");
    peer.shutdown(Shutdown::Write)
        .expect("failed to shut the socket down for writing");
    server.process.assert_exits_with_0(
        EXIT_WITHIN,
        "after the non-blocking stdin socket's peer shut down writing",
    );
    drop(peer);
}

#[test]
fn spec_1_4_exits_when_the_process_holding_a_non_blocking_stdin_pipe_dies() {
    let (reader, writer) = pipe_pair();
    reader
        .set_nonblocking(true)
        .expect("failed to make the pipe non-blocking");
    let mut holder = {
        let _lock = spawn_lock();
        Command::new("/bin/sleep")
            .arg("60")
            .stdin(Stdio::null())
            .stdout(writer)
            .stderr(Stdio::null())
            .spawn()
            .expect("failed to start /bin/sleep")
    };
    let mut server = start_exiting(reader);
    sleep(STAYS_UP_FOR);
    server
        .process
        .assert_running("while the non-blocking pipe's holder is alive");
    assert_serving(&server, "while the non-blocking pipe's holder is alive");
    holder.kill().expect("failed to kill the pipe's holder");
    holder.wait().expect("failed to wait for the pipe's holder");
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "after the non-blocking pipe's holder died");
}

#[test]
fn spec_1_4_keeps_serving_while_a_non_blocking_tcp_stdin_stays_open() {
    let (stdin, mut peer) = tcp_pair();
    stdin
        .set_nonblocking(true)
        .expect("failed to make the TCP socket non-blocking");
    let mut server = start_exiting(stdin);
    sleep(STAYS_UP_FOR);
    server
        .process
        .assert_running("non-blocking TCP stdin open, nothing written");
    assert_serving(&server, "non-blocking TCP stdin open, nothing written");
    peer.write_all(b"some text\n").unwrap();
    sleep(STAYS_UP_FOR);
    server
        .process
        .assert_running("non-blocking TCP stdin open, after text");
    assert_serving(&server, "non-blocking TCP stdin open, after text");
    drop(peer);
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "after the non-blocking TCP stdin closed");
}

#[test]
fn spec_1_4_exits_within_one_second_whenever_a_non_blocking_stdin_pipe_closes() {
    // Several servers, their stdin closed at different moments, so a server that only looks
    // for end of file now and then is caught between looks.
    let mut servers: Vec<(Server, std::io::PipeWriter)> = (0..4)
        .map(|_| {
            let (reader, writer) = pipe_pair();
            reader
                .set_nonblocking(true)
                .expect("failed to make the pipe non-blocking");
            (start_exiting(reader), writer)
        })
        .collect();
    sleep(Duration::from_millis(300));
    for (i, (server, writer)) in servers.drain(..).enumerate() {
        let mut server = server;
        let what = format!("server {i}, non-blocking stdin pipe");
        server.process.assert_running(&what);
        sleep(Duration::from_millis(50 + 230 * i as u64));
        drop(writer);
        server
            .process
            .assert_exits_with_0(EXIT_WITHIN, &format!("{what}, after it closed"));
    }
}

#[test]
fn spec_1_4_keeps_serving_after_its_stdout_and_stderr_close() {
    // Only end of file on stdin ends the server: not the pipes from its stdout and stderr
    // closing, as when the app that started it stops reading them.
    let mut server = Launch::new()
        .exit_on_stdin_eof("1")
        .stdin_pipe()
        .hold_output()
        .start();
    assert_serving(&server, "before stdout and stderr close");
    server.process.close_output();
    for i in 0..20 {
        let res = server.get("/no-such-path");
        assert_status(
            &res,
            404,
            &format!("stdout and stderr closed, GET /no-such-path {i}"),
        );
    }
    assert_serving(&server, "stdout and stderr closed");
    sleep(STAYS_UP_FOR);
    server
        .process
        .assert_running("stdout and stderr closed, stdin open");
    assert_serving(&server, "stdout and stderr closed, stdin open");
    server.process.close_stdin();
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "stdout and stderr closed, after stdin closed");
}
