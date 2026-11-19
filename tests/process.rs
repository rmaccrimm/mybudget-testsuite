//! SPEC 1.4: with `MYBUDGET_EXIT_ON_STDIN_EOF=1` the server exits with status 0 within one
//! second of its stdin reaching end of file, ignoring whatever it reads before; otherwise it
//! never reads stdin, and end of file there changes nothing.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::sleep;
use std::time::Duration;

use mybudget_testsuite::{
    EXIT_ON_STDIN_EOF, Launch, Server, assert_status, id_of, json, read_response, spawn_lock,
    str_field,
};

/// How soon after its stdin reaches end of file the server must have exited.
const EXIT_WITHIN: Duration = Duration::from_secs(1);

/// How long to watch a server that must not exit. Longer than `EXIT_WITHIN`, so a server
/// that wrongly exits has had the time it would be allowed to take.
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

/// Starts a server with `MYBUDGET_EXIT_ON_STDIN_EOF=1` and stdin a pipe the test holds.
fn start_exiting() -> Server {
    Launch::new().exit_on_stdin_eof("1").stdin_pipe().start()
}

#[test]
fn spec_1_4_exits_with_status_0_when_stdin_is_closed() {
    let mut server = start_exiting();
    assert_serving(&server, "before stdin closes");
    server.process.assert_running("while stdin is open");
    server.process.close_stdin();
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "after stdin closed");
}

#[test]
fn spec_1_4_keeps_serving_while_stdin_stays_open() {
    let mut server = start_exiting();
    sleep(STAYS_UP_FOR);
    server.process.assert_running("stdin open, nothing written");
    assert_serving(&server, "stdin open, nothing written");
    sleep(STAYS_UP_FOR);
    server.process.assert_running("stdin open, after requests");
    assert_serving(&server, "stdin open, after requests");
    server.process.close_stdin();
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "after stdin closed");
}

#[test]
fn spec_1_4_ignores_text_read_from_stdin() {
    let mut server = start_exiting();
    let inputs: [&[u8]; 12] = [
        b"exit\n",
        b"quit\n",
        b"q\n",
        b"0\n",
        b"\n\n\n",
        b"\x04",
        b"\x03\x1a",
        b"\0\0\0",
        b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n",
        b"{\"shutdown\": true}\n",
        &[b'x'; 6000],
        b"no newline at the end",
    ];
    for input in inputs {
        server.process.write_stdin(input);
        sleep(Duration::from_millis(30));
    }
    sleep(STAYS_UP_FOR);
    server.process.assert_running("after text on stdin");
    assert_serving(&server, "after text on stdin");
    server.process.close_stdin();
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "after stdin closed");
}

#[test]
fn spec_1_4_ignores_bytes_on_stdin_that_arent_utf8() {
    let mut server = start_exiting();
    server.process.write_stdin(b"before \xff\xfe\x80 after\n");
    sleep(Duration::from_millis(30));
    server
        .process
        .write_stdin(b"\xc3\x28\xa0\xa1\n\xed\xa0\x80\n\xf0\x28\x8c\x28");
    sleep(STAYS_UP_FOR);
    server
        .process
        .assert_running("after bytes that aren't UTF-8 on stdin");
    assert_serving(&server, "after bytes that aren't UTF-8 on stdin");
    server.process.write_stdin(b"more text\n");
    sleep(Duration::from_millis(300));
    server.process.assert_running("after more text on stdin");
    assert_serving(&server, "after more text on stdin");
    server.process.close_stdin();
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "after stdin closed");
}

#[test]
fn spec_1_4_exits_with_status_0_when_written_text_is_followed_by_eof() {
    let mut server = start_exiting();
    // The text and the end of file arrive together.
    server.process.write_stdin(b"one line\nand a partial one");
    server.process.close_stdin();
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "after text, then stdin closed");
}

#[test]
fn spec_1_4_exits_within_one_second_despite_idle_keep_alive_connections() {
    let mut server = start_exiting();
    // The client keeps its connection open for reuse.
    assert_serving(&server, "before stdin closes");
    // So does this one, after a complete exchange.
    let mut conn = server.connect();
    conn.write_all(format!("GET /health HTTP/1.1\r\nHost: {}\r\n\r\n", server.addr()).as_bytes())
        .unwrap();
    let res = read_response(&mut conn);
    assert_eq!(
        (res.status, res.text().as_str()),
        (200, "ok"),
        "GET /health over a kept-alive connection"
    );
    // And this one never sent anything.
    let _silent = server.connect();
    sleep(Duration::from_millis(200));
    server.process.close_stdin();
    server.process.assert_exits_with_0(
        EXIT_WITHIN,
        "with idle connections open, after stdin closed",
    );
}

#[test]
fn spec_1_4_exits_within_one_second_despite_requests_half_sent() {
    let mut server = start_exiting();
    let addr = server.addr().to_owned();
    // Headers not finished.
    let mut head = server.connect();
    head.write_all(format!("GET /health HTTP/1.1\r\nHost: {addr}\r\n").as_bytes())
        .unwrap();
    // Headers finished, body not.
    let mut body = server.connect();
    body.write_all(
        format!(
            "POST /plans HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n\
             Content-Length: 100\r\n\r\n{{\"name\": "
        )
        .as_bytes(),
    )
    .unwrap();
    // Chunked body not finished.
    let mut chunked = server.connect();
    chunked
        .write_all(
            format!(
                "POST /plans HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n\
                 Transfer-Encoding: chunked\r\n\r\n5\r\n{{\"nam\r\n"
            )
            .as_bytes(),
        )
        .unwrap();
    sleep(Duration::from_millis(300));
    server.process.assert_running("with requests half sent");
    server.process.close_stdin();
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "with requests half sent, after stdin closed");
}

#[test]
fn spec_1_4_exits_when_the_process_holding_the_pipe_dies() {
    // The other end of the server's stdin belongs to another process, as when the app that
    // started the server holds it, and that process is killed.
    let (reader, writer) = {
        let _lock = spawn_lock();
        std::io::pipe().expect("failed to create a pipe")
    };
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
    let mut server = Launch::new()
        .exit_on_stdin_eof("1")
        .stdin(Stdio::from(reader))
        .start();
    sleep(Duration::from_millis(300));
    server
        .process
        .assert_running("while the pipe's holder is alive");
    assert_serving(&server, "while the pipe's holder is alive");
    holder.kill().expect("failed to kill the pipe's holder");
    holder.wait().expect("failed to wait for the pipe's holder");
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "after the pipe's holder died");
}

#[test]
fn spec_1_4_exits_with_status_0_when_stdout_and_stderr_close_too() {
    // When the app that started the server dies, the pipes from the server's stdout and
    // stderr close along with its stdin.
    let mut server = Launch::new()
        .exit_on_stdin_eof("1")
        .stdin_pipe()
        .hold_output()
        .start();
    assert_serving(&server, "before the pipes close");
    server.process.close_output();
    server.process.close_stdin();
    server
        .process
        .assert_exits_with_0(EXIT_WITHIN, "after stdout, stderr and stdin closed");
}

#[test]
fn spec_1_4_exits_with_status_0_when_stdin_is_dev_null() {
    // /dev/null is at end of file from the start.
    let mut process = Launch::new().exit_on_stdin_eof("1").spawn();
    process.assert_exits_with_0(STARTUP_AND_EXIT_WITHIN, "stdin /dev/null");
}

#[test]
fn spec_1_4_exits_with_status_0_when_stdin_closes_during_startup() {
    let mut process = Launch::new().exit_on_stdin_eof("1").stdin_pipe().spawn();
    process.write_stdin(b"hello\n");
    process.close_stdin();
    process.assert_exits_with_0(
        STARTUP_AND_EXIT_WITHIN,
        "stdin closed as the server started",
    );
}

/// How many times to start a server whose stdin is at end of file from the start, so a
/// server that only sometimes prints `listening on` first is caught.
const EOF_FROM_THE_START_RUNS: usize = 20;

/// Starts a server `EOF_FROM_THE_START_RUNS` times with stdin from `stdin()`, which is at
/// end of file from the start, and asserts that each run exits with status 0 without ever
/// printing 1.3's line: end of file came before it was listening.
fn assert_never_listens(stdin: impl Fn() -> Stdio, what: &str) {
    for run in 1..=EOF_FROM_THE_START_RUNS {
        let finished = Launch::new()
            .exit_on_stdin_eof("1")
            .stdin(stdin())
            .run_unless_listening(STARTUP_AND_EXIT_WITHIN);
        assert!(
            !finished.printed_listening(),
            "{what} (run {run}): stdin was at end of file before the server started, yet it \
             printed {:?}",
            finished.stdout
        );
        assert_eq!(
            finished.status.code(),
            Some(0),
            "{what} (run {run}): exited with {}",
            finished.status
        );
    }
}

#[test]
fn spec_1_4_never_prints_listening_when_stdin_is_dev_null() {
    assert_never_listens(Stdio::null, "stdin /dev/null");
}

#[test]
fn spec_1_4_never_prints_listening_when_stdin_is_a_pipe_closed_before_it_starts() {
    assert_never_listens(
        || {
            let (reader, writer) = std::io::pipe().expect("failed to make a pipe");
            drop(writer);
            Stdio::from(reader)
        },
        "stdin a pipe whose write end closed before the server started",
    );
}

#[test]
fn spec_1_4_without_the_variable_serves_with_stdin_dev_null() {
    let mut server = Launch::new().start();
    sleep(STAYS_UP_FOR);
    server
        .process
        .assert_running("variable unset, stdin /dev/null");
    let res = server.get("/health");
    assert_status(&res, 200, "GET /health");
    assert_eq!(res.text(), "ok");
    assert_serving(&server, "variable unset, stdin /dev/null");
}

#[test]
fn spec_1_4_without_the_variable_stdin_closing_changes_nothing() {
    let mut server = Launch::new().stdin_pipe().start();
    assert_serving(&server, "before stdin closes");
    server.process.close_stdin();
    sleep(STAYS_UP_FOR);
    server
        .process
        .assert_running("variable unset, after stdin closed");
    assert_serving(&server, "variable unset, after stdin closed");
}

/// Starts a server for each `MYBUDGET_EXIT_ON_STDIN_EOF` value, closes their stdin, and
/// asserts that each keeps running and serving.
fn assert_values_dont_enable_exiting(values: &[&std::ffi::OsStr]) {
    let mut servers: Vec<Server> = values
        .iter()
        .map(|v| Launch::new().exit_on_stdin_eof(v).stdin_pipe().start())
        .collect();
    for server in &mut servers {
        server.process.write_stdin(b"text\n");
        server.process.close_stdin();
    }
    sleep(STAYS_UP_FOR);
    for (server, value) in servers.iter_mut().zip(values) {
        let what = format!("{EXIT_ON_STDIN_EOF}={value:?}, after stdin closed");
        server.process.assert_running(&what);
        assert_serving(server, &what);
    }
}

#[test]
fn spec_1_4_other_values_of_the_variable_dont_enable_exiting() {
    let values = ["0", "", "true", "TRUE", "yes", "on", "2", "-1", "10"];
    assert_values_dont_enable_exiting(&values.map(std::ffi::OsStr::new));
}

#[test]
fn spec_1_4_values_resembling_1_dont_enable_exiting() {
    // Arabic-Indic and fullwidth digit one last.
    let values = [
        "01", "1.0", "+1", " 1", "1 ", "1\n", "\t1", "\u{661}", "\u{FF11}",
    ];
    assert_values_dont_enable_exiting(&values.map(std::ffi::OsStr::new));
}

#[test]
fn spec_1_4_a_value_that_isnt_unicode_doesnt_enable_exiting() {
    use std::os::unix::ffi::OsStrExt;
    let values = [
        std::ffi::OsStr::from_bytes(b"1\xff"),
        std::ffi::OsStr::from_bytes(b"\xff"),
    ];
    assert_values_dont_enable_exiting(&values);
}

/// Starts a server with the given `MYBUDGET_EXIT_ON_STDIN_EOF` (unset if `None`) and stdin a
/// pipe, writes to the pipe from another thread, and asserts that no more is written than
/// the pipe holds, so the server read none of it.
fn assert_never_reads_stdin(value: Option<&str>) {
    const CAP: usize = 1 << 20; // more than any pipe buffer
    let launch = Launch::new().stdin_pipe();
    let launch = match value {
        Some(v) => launch.exit_on_stdin_eof(v),
        None => launch,
    };
    let mut server = launch.start();
    let what = format!("{EXIT_ON_STDIN_EOF}={value:?}");
    let mut stdin = server.process.take_stdin();
    let written = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&written);
    // The writer blocks once the pipe is full, until the server is killed.
    std::thread::spawn(move || {
        let chunk = [b'x'; 4096];
        while counter.load(Ordering::SeqCst) < 4 * CAP {
            match stdin.write(&chunk) {
                Ok(n) => counter.fetch_add(n, Ordering::SeqCst),
                Err(_) => break,
            };
        }
    });
    sleep(STAYS_UP_FOR);
    let n = written.load(Ordering::SeqCst);
    assert!(
        n < CAP,
        "{what}: {n} bytes went into the server's stdin, so it reads its stdin"
    );
    server.process.assert_running(&what);
    assert_serving(&server, &what);
}

#[test]
fn spec_1_4_never_reads_stdin_without_the_variable() {
    assert_never_reads_stdin(None);
}

#[test]
fn spec_1_4_never_reads_stdin_when_the_variable_isnt_1() {
    for value in ["0", "", "true", " 1"] {
        assert_never_reads_stdin(Some(value));
    }
}
