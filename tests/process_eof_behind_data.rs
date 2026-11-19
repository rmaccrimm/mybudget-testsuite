//! SPEC 1.4: when something is left to read on stdin, end of file comes when the server's
//! reads reach it, and it then exits with status 0 within one second. Here stdin is a
//! socket whose peer wrote several MiB and closed before the server started: the server may
//! print 1.3's line before its reads get through the bytes, but it must still exit with
//! status 0, in startup's time plus a second (reading a few MiB takes far less).

use std::io::{ErrorKind, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::Stdio;
use std::time::Duration;

use mybudget_testsuite::{Launch, spawn_lock};

/// For stdin that is at end of file before the server has started: startup's time, plus a
/// second.
const STARTUP_AND_EXIT_WITHIN: Duration = Duration::from_secs(10);

/// How many times to start each server, so one that only sometimes reads its way to the end
/// of file in time is caught.
const RUNS: usize = 20;

/// At least this much is waiting on stdin ahead of end of file.
const AT_LEAST: usize = 3 << 20;

#[cfg(target_os = "macos")]
mod sockopt {
    pub const SOL_SOCKET: i32 = 0xffff;
    pub const SO_SNDBUF: i32 = 0x1001;
    pub const SO_RCVBUF: i32 = 0x1002;
}
#[cfg(not(target_os = "macos"))]
mod sockopt {
    pub const SOL_SOCKET: i32 = 1;
    pub const SO_SNDBUF: i32 = 7;
    pub const SO_RCVBUF: i32 = 8;
}

unsafe extern "C" {
    fn setsockopt(socket: i32, level: i32, name: i32, value: *const u8, len: u32) -> i32;
}

/// Asks for buffers of `size` bytes on `socket`, halving the request until one is granted.
fn grow_buffers(socket: &UnixStream, mut size: i32) {
    for name in [sockopt::SO_SNDBUF, sockopt::SO_RCVBUF] {
        loop {
            let value = size.to_ne_bytes();
            // SAFETY: `value` is a live `int`, and its length is passed with it.
            let ok = unsafe {
                setsockopt(
                    socket.as_raw_fd(),
                    sockopt::SOL_SOCKET,
                    name,
                    value.as_ptr(),
                    value.len() as u32,
                )
            } == 0;
            if ok || size <= 1 << 16 {
                break;
            }
            size /= 2;
        }
    }
}

/// A socket whose peer wrote as much as the sockets would hold, at least `AT_LEAST` bytes,
/// and closed, as its read end, in blocking mode unless `non_blocking`.
fn socket_full_and_closed(non_blocking: bool) -> Stdio {
    let (ours, mut theirs) = {
        let _lock = spawn_lock();
        UnixStream::pair().expect("failed to make a socket pair")
    };
    grow_buffers(&ours, 16 << 20);
    grow_buffers(&theirs, 16 << 20);
    theirs
        .set_nonblocking(true)
        .expect("failed to make the socket non-blocking");
    let chunk = vec![b'x'; 64 << 10];
    let mut written = 0;
    loop {
        match theirs.write(&chunk) {
            Ok(0) => break,
            Ok(n) => written += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) => panic!("failed to write to the socket: {e}"),
        }
    }
    eprintln!("{written} bytes waiting ahead of end of file");
    assert!(
        written >= AT_LEAST,
        "the socket held only {written} bytes, not the {AT_LEAST} this test needs"
    );
    drop(theirs);
    ours.set_nonblocking(non_blocking)
        .expect("failed to set the socket's blocking mode");
    Stdio::from(OwnedFd::from(ours))
}

fn assert_exits_with_0(non_blocking: bool, what: &str) {
    for run in 1..=RUNS {
        let finished = Launch::new()
            .exit_on_stdin_eof("1")
            .stdin(socket_full_and_closed(non_blocking))
            .run(STARTUP_AND_EXIT_WITHIN);
        assert_eq!(
            finished.status.code(),
            Some(0),
            "{what} (run {run}): exited with {}; stdout {:?}",
            finished.status,
            finished.stdout
        );
    }
}

#[test]
fn spec_1_4_exits_with_status_0_when_a_stdin_socket_closed_behind_megabytes_of_text() {
    assert_exits_with_0(
        false,
        "stdin a socket whose peer wrote several MiB and closed before the server started",
    );
}

#[test]
fn spec_1_4_exits_with_status_0_when_a_non_blocking_stdin_socket_closed_behind_megabytes() {
    assert_exits_with_0(
        true,
        "stdin a non-blocking socket whose peer wrote several MiB and closed before the \
         server started",
    );
}
