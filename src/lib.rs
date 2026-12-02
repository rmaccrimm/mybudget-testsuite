//! Test harness: each test starts its own `mybudget-server` process and talks to it over HTTP.
//!
//! The suite never links the server's code, so nothing the server does at runtime can
//! reach into the test process.

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub use reqwest;
pub use rusqlite;

mod persist;
pub use persist::*;

mod ofx;
pub use ofx::*;

mod targets;
pub use targets::*;

mod pending;
pub use pending::*;

mod order;
pub use order::*;

/// How long `Launch::start` waits for 1.3's line. The spec gives no limit, and the judge
/// runs several tests at once, so this leaves room for a slow startup, such as one loading
/// many plan files (section 15), on a busy machine.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The environment variable of SPEC 1.4.
pub const EXIT_ON_STDIN_EOF: &str = "MYBUDGET_EXIT_ON_STDIN_EOF";

/// The environment variable of SPEC 15.1.
pub const DATA_VAR: &str = "MYBUDGET_DATA";

/// The environment variable of SPEC 18.1.
pub const TODAY_VAR: &str = "MYBUDGET_TODAY";

/// The `MYBUDGET_TODAY` every launch sets unless it says otherwise (`Launch::today`,
/// `Launch::without_today`), so that no test depends on the date it runs.
pub const DEFAULT_TODAY: &str = "2026-11-05";

static SPAWN_LOCK: Mutex<()> = Mutex::new(());

/// Hold this while creating a pipe or spawning a process. macOS has no `pipe2`, so a new
/// pipe's ends can be inherited until they're marked close-on-exec; a process another test
/// spawned in that moment would keep a copy of one, and a server's stdin would then never
/// reach end of file when its test closed it.
pub fn spawn_lock() -> MutexGuard<'static, ()> {
    SPAWN_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the server's standard input is.
enum StdinKind {
    Null,
    Pipe,
    Given(Stdio),
}

/// How to start a server: by default, `MYBUDGET_EXIT_ON_STDIN_EOF` and `MYBUDGET_DATA`
/// unset, `MYBUDGET_TODAY` set to `DEFAULT_TODAY`, stdin `/dev/null`, no arguments and the
/// test's working directory, as `Server::start` does.
pub struct Launch {
    exit_on_stdin_eof: Option<OsString>,
    /// `MYBUDGET_TODAY`, or `None` to leave it unset.
    today: Option<OsString>,
    env: Vec<(OsString, OsString)>,
    stdin: StdinKind,
    hold_output: bool,
    addr: OsString,
    cwd: Option<PathBuf>,
    args: Vec<OsString>,
}

impl Default for Launch {
    fn default() -> Launch {
        Launch {
            exit_on_stdin_eof: None,
            today: Some(DEFAULT_TODAY.into()),
            env: Vec::new(),
            stdin: StdinKind::Null,
            hold_output: false,
            addr: "127.0.0.1:0".into(),
            cwd: None,
            args: Vec::new(),
        }
    }
}

/// What it takes to start a server again the same way (see `Server::restart`).
#[derive(Clone)]
struct Recipe {
    exit_on_stdin_eof: Option<OsString>,
    today: Option<OsString>,
    env: Vec<(OsString, OsString)>,
    addr: OsString,
    cwd: Option<PathBuf>,
    args: Vec<OsString>,
}

impl Recipe {
    fn launch(self) -> Launch {
        Launch {
            exit_on_stdin_eof: self.exit_on_stdin_eof,
            today: self.today,
            env: self.env,
            stdin: StdinKind::Null,
            hold_output: false,
            addr: self.addr,
            cwd: self.cwd,
            args: self.args,
        }
    }
}

/// A process that has exited, with everything it wrote.
#[derive(Debug)]
pub struct Finished {
    pub status: ExitStatus,
    pub stdout: Vec<String>,
    pub stderr: Vec<String>,
}

impl Finished {
    /// Whether it printed 1.3's `listening on` line.
    pub fn printed_listening(&self) -> bool {
        self.stdout
            .iter()
            .any(|line| line.starts_with("listening on"))
    }

    /// Whether some line on stderr has something other than white space.
    pub fn wrote_stderr(&self) -> bool {
        self.stderr.iter().any(|line| !line.trim().is_empty())
    }

    /// Asserts that it exited with a non-zero status (not killed by a signal), with a
    /// message on stderr.
    pub fn assert_failed(&self, what: &str) {
        match self.status.code() {
            Some(0) => panic!("{what}: exited with status 0; stderr {:?}", self.stderr),
            Some(_) => {}
            None => panic!(
                "{what}: was ended by a signal ({}), not an exit status",
                self.status
            ),
        }
        assert!(
            self.wrote_stderr(),
            "{what}: wrote nothing to stderr (stdout {:?})",
            self.stdout
        );
    }

    /// Asserts that it exited with status 0.
    pub fn assert_succeeded(&self, what: &str) {
        assert_eq!(
            self.status.code(),
            Some(0),
            "{what}: exited with {}; stderr {:?}",
            self.status,
            self.stderr
        );
    }
}

/// The server binary: `MYBUDGET_SERVER_BIN`, set by `scripts/test.sh`.
pub fn server_bin() -> String {
    std::env::var("MYBUDGET_SERVER_BIN")
        .expect("MYBUDGET_SERVER_BIN is not set; run the suite with scripts/test.sh")
}

impl Launch {
    pub fn new() -> Launch {
        Launch::default()
    }

    /// Sets `MYBUDGET_EXIT_ON_STDIN_EOF` to `value` (which need not be Unicode).
    pub fn exit_on_stdin_eof(mut self, value: impl AsRef<OsStr>) -> Launch {
        self.exit_on_stdin_eof = Some(value.as_ref().to_owned());
        self
    }

    /// Sets `MYBUDGET_TODAY` (SPEC 18.1) to `value` instead of `DEFAULT_TODAY`.
    pub fn today(mut self, value: impl AsRef<OsStr>) -> Launch {
        self.today = Some(value.as_ref().to_owned());
        self
    }

    /// Leaves `MYBUDGET_TODAY` unset, so the server uses the current date (SPEC 18.1).
    pub fn without_today(mut self) -> Launch {
        self.today = None;
        self
    }

    /// Sets another environment variable. `MYBUDGET_ADDR` and `MYBUDGET_EXIT_ON_STDIN_EOF`
    /// are set as above, whatever this says; this overrides `today`.
    pub fn env(mut self, name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Launch {
        self.env
            .push((name.as_ref().to_owned(), value.as_ref().to_owned()));
        self
    }

    /// Sets `MYBUDGET_DATA` (SPEC 15.1) to `dir`.
    pub fn data(self, dir: impl AsRef<OsStr>) -> Launch {
        self.env(DATA_VAR, dir)
    }

    /// Sets `MYBUDGET_ADDR` to `addr` instead of `127.0.0.1:0`.
    pub fn addr(mut self, addr: impl AsRef<OsStr>) -> Launch {
        self.addr = addr.as_ref().to_owned();
        self
    }

    /// Runs the server in `dir` instead of the test's working directory.
    pub fn current_dir(mut self, dir: impl AsRef<Path>) -> Launch {
        self.cwd = Some(dir.as_ref().to_owned());
        self
    }

    /// Passes `args` on the command line.
    pub fn args<I: IntoIterator<Item = S>, S: AsRef<OsStr>>(mut self, args: I) -> Launch {
        self.args
            .extend(args.into_iter().map(|a| a.as_ref().to_owned()));
        self
    }

    fn recipe(&self) -> Option<Recipe> {
        (matches!(self.stdin, StdinKind::Null) && !self.hold_output).then(|| Recipe {
            exit_on_stdin_eof: self.exit_on_stdin_eof.clone(),
            today: self.today.clone(),
            env: self.env.clone(),
            addr: self.addr.clone(),
            cwd: self.cwd.clone(),
            args: self.args.clone(),
        })
    }

    /// Starts the binary and waits up to `within` for it to exit (panicking if it doesn't);
    /// returns its status and everything it wrote.
    pub fn run(self, within: Duration) -> Finished {
        self.run_inner(within, false)
    }

    /// Like `run`, but if the server prints 1.3's `listening on` line it is killed at once
    /// and that is returned (its status then shows the kill).
    pub fn run_unless_listening(self, within: Duration) -> Finished {
        self.run_inner(within, true)
    }

    fn run_inner(self, within: Duration, stop_if_listening: bool) -> Finished {
        assert!(!self.hold_output, "run collects the output itself");
        let mut process = self.spawn();
        let deadline = Instant::now() + within;
        let status = loop {
            if let Some(status) = process.exit_status() {
                break status;
            }
            if stop_if_listening
                && process
                    .stdout_lines()
                    .iter()
                    .any(|l| l.starts_with("listening on"))
            {
                process.kill();
                break process
                    .exit_status()
                    .expect("the killed process has an exit status");
            }
            if Instant::now() >= deadline {
                panic!(
                    "the process was still running after {within:?}; stdout {:?}, stderr {:?}",
                    process.stdout_lines(),
                    process.stderr_lines()
                );
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        for reader in process.readers.drain(..) {
            let _ = reader.join();
        }
        Finished {
            status,
            stdout: process.stdout_lines(),
            stderr: process.stderr_lines(),
        }
    }

    /// Makes stdin a pipe whose write end the `Process` keeps.
    pub fn stdin_pipe(mut self) -> Launch {
        self.stdin = StdinKind::Pipe;
        self
    }

    /// Makes stdin `stdin`.
    pub fn stdin(mut self, stdin: Stdio) -> Launch {
        self.stdin = StdinKind::Given(stdin);
        self
    }

    /// Keeps the read ends of stdout and stderr open, unread after stdout's first line,
    /// until `Process::close_output`, instead of forwarding them to the test's stderr.
    pub fn hold_output(mut self) -> Launch {
        self.hold_output = true;
        self
    }

    /// Starts the binary named by `MYBUDGET_SERVER_BIN` (set by `scripts/test.sh`), without
    /// waiting for it to listen.
    pub fn spawn(self) -> Process {
        let bin = server_bin();
        let mut cmd = Command::new(&bin);
        cmd.args(&self.args);
        if let Some(dir) = &self.cwd {
            cmd.current_dir(dir);
        }
        // Only a test that asks for MYBUDGET_DATA gets it, whatever the suite's environment.
        cmd.env_remove(DATA_VAR);
        // Every test fixes today (18.1) unless it asks for the current date.
        match &self.today {
            Some(today) => cmd.env(TODAY_VAR, today),
            None => cmd.env_remove(TODAY_VAR),
        };
        cmd.envs(self.env);
        cmd.env("MYBUDGET_ADDR", &self.addr)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match self.exit_on_stdin_eof {
            Some(value) => cmd.env(EXIT_ON_STDIN_EOF, value),
            None => cmd.env_remove(EXIT_ON_STDIN_EOF),
        };
        match self.stdin {
            StdinKind::Null => cmd.stdin(Stdio::null()),
            StdinKind::Pipe => cmd.stdin(Stdio::piped()),
            StdinKind::Given(stdio) => cmd.stdin(stdio),
        };
        let mut child = {
            let _lock = spawn_lock();
            cmd.spawn()
                .unwrap_or_else(|e| panic!("failed to start {bin}: {e}"))
        };
        // Drop the command now: it may hold a copy of a pipe end given as stdin.
        drop(cmd);

        let stdin = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let (first_line, rx) = mpsc::channel();
        let stdout_lines = Arc::new(Mutex::new(Vec::new()));
        let stderr_lines = Arc::new(Mutex::new(Vec::new()));
        let mut readers = Vec::new();
        let held_output = if self.hold_output {
            let reader = std::thread::spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut line = String::new();
                if reader.read_line(&mut line).is_ok_and(|n| n > 0) {
                    let line = line.strip_suffix('\n').unwrap_or(&line);
                    eprintln!("[server] {line}");
                    let _ = first_line.send(line.to_owned());
                }
                reader
            });
            Some((reader, stderr))
        } else {
            // Server output is prefixed so it can't pass for test-harness output.
            readers.push(forward_output(
                stdout,
                Some(first_line),
                stdout_lines.clone(),
            ));
            readers.push(forward_output(stderr, None, stderr_lines.clone()));
            None
        };
        Process {
            child,
            stdin,
            first_line: Mutex::new(rx),
            held_output,
            stdout_lines,
            stderr_lines,
            readers,
        }
    }

    /// Starts the server and waits until it prints `listening on <addr>` (SPEC 1.3).
    pub fn start(self) -> Server {
        let recipe = self.recipe();
        let mut process = self.spawn();
        let line = process
            .first_line
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .recv_timeout(STARTUP_TIMEOUT);
        let addr = line
            .ok()
            .and_then(|line| line.strip_prefix("listening on ").map(str::to_owned));
        let Some(addr) = addr else {
            // Give a server that exited a moment to finish writing why.
            process.wait_exit(Duration::from_millis(500));
            std::thread::sleep(Duration::from_millis(100));
            panic!(
                "server did not print `listening on <addr>` within {STARTUP_TIMEOUT:?} (exit status {:?}); stderr {:?}",
                process.exit_status(),
                process.stderr_lines()
            );
        };

        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .expect("failed to build HTTP client");
        Server {
            process,
            base_url: format!("http://{addr}"),
            client,
            recipe,
        }
    }
}

/// A server process. Killed when dropped.
pub struct Process {
    child: Child,
    stdin: Option<ChildStdin>,
    /// Stdout's first line (in a `Mutex` only so that `Server` is `Sync`).
    first_line: Mutex<mpsc::Receiver<String>>,
    held_output: Option<(JoinHandle<BufReader<ChildStdout>>, ChildStderr)>,
    /// Every line read so far (not kept with `Launch::hold_output`).
    stdout_lines: Arc<Mutex<Vec<String>>>,
    stderr_lines: Arc<Mutex<Vec<String>>>,
    readers: Vec<JoinHandle<()>>,
}

impl Process {
    /// Kills the server with `SIGKILL` and waits for it to be gone.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Every line the server has written to stdout so far.
    pub fn stdout_lines(&self) -> Vec<String> {
        self.stdout_lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Every line the server has written to stderr so far.
    pub fn stderr_lines(&self) -> Vec<String> {
        self.stderr_lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Waits up to `within` for a line on stderr that `pred` accepts; returns whether one
    /// came.
    pub fn wait_for_stderr(&self, within: Duration, pred: impl Fn(&str) -> bool) -> bool {
        let deadline = Instant::now() + within;
        loop {
            if self.stderr_lines().iter().any(|line| pred(line)) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Writes `bytes` to the server's stdin pipe.
    pub fn write_stdin(&mut self, bytes: &[u8]) {
        let stdin = self
            .stdin
            .as_mut()
            .expect("the server's stdin isn't a pipe the test holds");
        stdin
            .write_all(bytes)
            .and_then(|_| stdin.flush())
            .unwrap_or_else(|e| panic!("writing to the server's stdin failed: {e}"));
    }

    /// Takes the write end of the server's stdin pipe.
    pub fn take_stdin(&mut self) -> ChildStdin {
        self.stdin
            .take()
            .expect("the server's stdin isn't a pipe the test holds")
    }

    /// Closes the write end of the server's stdin pipe, so its stdin reaches end of file.
    pub fn close_stdin(&mut self) {
        drop(self.take_stdin());
    }

    /// Closes the read ends of the server's stdout and stderr (see `Launch::hold_output`).
    pub fn close_output(&mut self) {
        let (reader, stderr) = self
            .held_output
            .take()
            .expect("start the server with hold_output");
        drop(reader.join().expect("the stdout reader panicked"));
        drop(stderr);
    }

    /// The exit status, if the server has exited.
    pub fn exit_status(&mut self) -> Option<ExitStatus> {
        self.child
            .try_wait()
            .expect("failed to check on the server process")
    }

    /// Waits up to `within` for the server to exit; returns its status, or `None` if it's
    /// still running.
    pub fn wait_exit(&mut self, within: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + within;
        loop {
            if let Some(status) = self.exit_status() {
                return Some(status);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Asserts that the server exits with status 0 within `within`.
    pub fn assert_exits_with_0(&mut self, within: Duration, what: &str) {
        match self.wait_exit(within) {
            Some(status) => assert_eq!(
                status.code(),
                Some(0),
                "{what}: the server exited with {status}"
            ),
            None => panic!("{what}: the server was still running after {within:?}"),
        }
    }

    /// Asserts that the server hasn't exited.
    pub fn assert_running(&mut self, what: &str) {
        if let Some(status) = self.exit_status() {
            panic!("{what}: the server exited with {status}");
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A running server process on a free localhost port. Killed when dropped.
pub struct Server {
    /// The server's process.
    pub process: Process,
    base_url: String,
    client: reqwest::blocking::Client,
    recipe: Option<Recipe>,
}

impl Server {
    /// Starts the binary named by `MYBUDGET_SERVER_BIN` (set by `scripts/test.sh`), with
    /// `MYBUDGET_EXIT_ON_STDIN_EOF` unset and stdin `/dev/null`.
    pub fn start() -> Server {
        Launch::new().start()
    }

    /// Kills the server with `SIGKILL` (SPEC 15.5) and waits for it to be gone.
    pub fn kill(&mut self) {
        self.process.kill();
    }

    /// Kills the server with `SIGKILL`, then starts it again as it was started (same
    /// environment, so the same `MYBUDGET_DATA`, and the same working directory), and waits
    /// for it to listen. Its port may change.
    pub fn restart(&mut self) {
        self.kill();
        let recipe = self
            .recipe
            .clone()
            .expect("only a server started with stdin /dev/null can be restarted");
        let fresh = recipe.launch().start();
        self.process = fresh.process;
        self.base_url = fresh.base_url;
    }

    /// Like `restart`, but with `MYBUDGET_TODAY` set to `today` (SPEC 18.1), for this and
    /// later restarts.
    pub fn restart_on(&mut self, today: &str) {
        let recipe = self
            .recipe
            .as_mut()
            .expect("only a server started with stdin /dev/null can be restarted");
        recipe.today = Some(today.into());
        recipe.env.retain(|(name, _)| name != TODAY_VAR);
        self.restart();
    }

    /// A handle that sends requests to this server from another thread, and reports a
    /// failed connection instead of panicking.
    pub fn remote(&self) -> Remote {
        Remote {
            base_url: self.base_url.clone(),
            client: self.client.clone(),
        }
    }

    /// Full URL for `path`, which should start with `/`.
    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    /// The `ip:port` the server listens on.
    pub fn addr(&self) -> &str {
        self.base_url.strip_prefix("http://").unwrap()
    }

    /// Opens a plain TCP connection to the server.
    pub fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(self.addr())
            .unwrap_or_else(|e| panic!("connect to {}: {e}", self.addr()));
        stream.set_read_timeout(Some(REQUEST_TIMEOUT)).unwrap();
        stream.set_write_timeout(Some(REQUEST_TIMEOUT)).unwrap();
        stream
    }

    /// HTTP client to use with this server (no proxy, request timeout).
    pub fn client(&self) -> &reqwest::blocking::Client {
        &self.client
    }
}

/// Reads one complete response from `stream`. One framed by `Content-Length` or chunked
/// encoding leaves the connection open; any other is read to end of file.
pub fn read_response(stream: &mut TcpStream) -> Response {
    let framed = |raw: &[u8]| {
        let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
            return false;
        };
        let head = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
        head.split("\r\n").skip(1).any(|line| {
            line.starts_with("content-length:")
                || (line.starts_with("transfer-encoding:") && line.contains("chunked"))
        })
    };
    let mut raw = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        if framed(&raw)
            && let Some(res) = parse_response(&raw) {
                return res;
            }
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(e) => panic!(
                "reading a response failed: {e}; got {:?}",
                String::from_utf8_lossy(&raw)
            ),
        }
    }
    parse_response(&raw)
        .unwrap_or_else(|| panic!("malformed response {:?}", String::from_utf8_lossy(&raw)))
}

/// Re-emits each line as `[server] ...` on the test's stderr (shown when a test fails) and
/// keeps it in `sink`, sending the first line to `first` if given.
fn forward_output(
    stream: impl Read + Send + 'static,
    mut first: Option<mpsc::Sender<String>>,
    sink: Arc<Mutex<Vec<String>>>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut raw = Vec::new();
        loop {
            raw.clear();
            match reader.read_until(b'\n', &mut raw) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let text = String::from_utf8_lossy(&raw);
            let line = text.strip_suffix('\n').unwrap_or(&text).to_owned();
            sink.lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(line.clone());
            if let Some(tx) = first.take() {
                let _ = tx.send(line.clone());
            }
            eprintln!("[server] {line}");
        }
    })
}

/// Sends requests to a server from any thread (see `Server::remote`).
#[derive(Clone)]
pub struct Remote {
    base_url: String,
    client: reqwest::blocking::Client,
}

impl Remote {
    /// Sends `method path`, with `body` as JSON if given. `Err` if no response came, as when
    /// the server has been killed.
    pub fn try_request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Response, String> {
        let method = reqwest::Method::from_bytes(method.as_bytes()).expect("bad method");
        let mut req = self
            .client
            .request(method, format!("{}{path}", self.base_url));
        if let Some(body) = body {
            req = req
                .header("Content-Type", "application/json")
                .body(body.to_string());
        }
        let res = req.send().map_err(|e| e.to_string())?;
        let status = res.status().as_u16();
        let content_type = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
        let body = res.bytes().map_err(|e| e.to_string())?.to_vec();
        Ok(Response {
            status,
            content_type,
            body,
        })
    }
}

pub use serde_json::{self, Value, json};

/// Bodies larger than this are sent by `Server::request_over_tcp`.
const LARGE_BODY: usize = 1024 * 1024;

/// Parses a complete HTTP/1.1 response (Content-Length, chunked, or read to EOF).
fn parse_response(raw: &[u8]) -> Option<Response> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..end]).ok()?;
    let rest = &raw[end + 4..];
    let mut lines = head.split("\r\n");
    let status = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let mut content_type = None;
    let mut content_length = None;
    let mut chunked = false;
    for line in lines {
        let (name, value) = line.split_once(':')?;
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "content-type" => content_type = Some(value.to_owned()),
            "content-length" => content_length = value.parse::<usize>().ok(),
            "transfer-encoding" => chunked = value.to_ascii_lowercase().contains("chunked"),
            _ => {}
        }
    }
    let body = if chunked {
        let mut body = Vec::new();
        let mut rest = rest;
        loop {
            let line_end = rest.windows(2).position(|w| w == b"\r\n")?;
            let size = std::str::from_utf8(&rest[..line_end])
                .ok()?
                .split(';')
                .next()?
                .trim();
            let size = usize::from_str_radix(size, 16).ok()?;
            rest = &rest[line_end + 2..];
            if size == 0 {
                break;
            }
            body.extend_from_slice(rest.get(..size)?);
            rest = rest.get(size + 2..)?;
        }
        body
    } else if let Some(len) = content_length {
        rest.get(..len)?.to_vec()
    } else {
        rest.to_vec()
    };
    Some(Response {
        status,
        content_type,
        body,
    })
}

/// A response read in full: status, `Content-Type` header and body.
#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

impl Response {
    /// The body as text (lossy UTF-8).
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// The body parsed as JSON. Panics with the body if it isn't JSON.
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| {
            panic!(
                "response body is not JSON ({e}): status {}, body {:?}",
                self.status,
                self.text()
            )
        })
    }

    /// Whether the `Content-Type` media type is `application/json` (parameters such as
    /// `charset` are allowed).
    pub fn is_json_content_type(&self) -> bool {
        self.content_type.as_deref().is_some_and(|ct| {
            ct.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        })
    }
}

impl Server {
    /// Sends `method path`, with `body` as a JSON-typed body if given.
    pub fn request_bytes(&self, method: &str, path: &str, body: Option<Vec<u8>>) -> Response {
        if let Some(body) = body.as_ref().filter(|b| b.len() > LARGE_BODY) {
            return self.request_over_tcp(method, path, body.clone());
        }
        let method = reqwest::Method::from_bytes(method.as_bytes()).expect("bad method");
        let mut req = self.client.request(method, self.url(path));
        if let Some(body) = body {
            req = req.header("Content-Type", "application/json").body(body);
        }
        let res = req
            .send()
            .unwrap_or_else(|e| panic!("request to {path} failed: {e}"));
        let status = res.status().as_u16();
        let content_type = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
        let body = res.bytes().expect("failed to read response body").to_vec();
        Response {
            status,
            content_type,
            body,
        }
    }

    /// Sends a JSON-typed body over a plain TCP connection, writing it on another thread
    /// while reading the response. A server may answer a large body (413) before reading
    /// all of it and close the connection; this still sees that answer.
    fn request_over_tcp(&self, method: &str, path: &str, body: Vec<u8>) -> Response {
        let addr = self.base_url.strip_prefix("http://").unwrap().to_owned();
        let mut stream =
            TcpStream::connect(&addr).unwrap_or_else(|e| panic!("connect to {addr}: {e}"));
        stream.set_read_timeout(Some(REQUEST_TIMEOUT)).unwrap();
        stream.set_write_timeout(Some(REQUEST_TIMEOUT)).unwrap();
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let mut writer = stream.try_clone().unwrap();
        let sender = std::thread::spawn(move || {
            // The server may stop reading early; write errors are expected then.
            let _ = writer
                .write_all(head.as_bytes())
                .and_then(|_| writer.write_all(&body));
        });
        let mut raw = Vec::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => raw.extend_from_slice(&buf[..n]),
                // A reset after the response arrived still leaves a usable response.
                Err(_) if !raw.is_empty() => break,
                Err(e) => panic!("request to {path} failed: no response ({e})"),
            }
        }
        let _ = stream.shutdown(std::net::Shutdown::Both);
        let _ = sender.join();
        parse_response(&raw).unwrap_or_else(|| {
            panic!(
                "request to {path}: malformed response {:?}",
                String::from_utf8_lossy(&raw)
            )
        })
    }

    /// Sends `method path` with `body` and the given `Content-Type`, optionally with chunked
    /// transfer encoding instead of a `Content-Length`.
    pub fn request_with(
        &self,
        method: &str,
        path: &str,
        content_type: &str,
        body: &[u8],
        chunked: bool,
    ) -> Response {
        let method = reqwest::Method::from_bytes(method.as_bytes()).expect("bad method");
        let req = self
            .client
            .request(method, self.url(path))
            .header("Content-Type", content_type);
        let req = if chunked {
            req.body(reqwest::blocking::Body::new(std::io::Cursor::new(
                body.to_vec(),
            )))
        } else {
            req.body(body.to_vec())
        };
        let res = req
            .send()
            .unwrap_or_else(|e| panic!("request to {path} failed: {e}"));
        let status = res.status().as_u16();
        let content_type = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
        let body = res.bytes().expect("failed to read response body").to_vec();
        Response {
            status,
            content_type,
            body,
        }
    }

    /// Sends `method path` with a raw text body (which need not be valid JSON).
    pub fn request_raw(&self, method: &str, path: &str, body: &str) -> Response {
        self.request_bytes(method, path, Some(body.as_bytes().to_vec()))
    }

    pub fn get(&self, path: &str) -> Response {
        self.request_bytes("GET", path, None)
    }

    pub fn delete(&self, path: &str) -> Response {
        self.request_bytes("DELETE", path, None)
    }

    pub fn post(&self, path: &str, body: &Value) -> Response {
        self.request_raw("POST", path, &body.to_string())
    }

    pub fn patch(&self, path: &str, body: &Value) -> Response {
        self.request_raw("PATCH", path, &body.to_string())
    }

    /// Creates a plan with `body`, asserting success, and returns the created plan.
    pub fn create_plan(&self, body: &Value) -> Value {
        let res = self.post("/plans", body);
        assert_eq!(res.status, 201, "POST /plans {body} failed: {}", res.text());
        res.json()
    }

    /// Creates a plan named `name` and returns its id.
    pub fn plan_id(&self, name: &str) -> String {
        let plan = self.create_plan(&json!({ "name": name }));
        plan["id"]
            .as_str()
            .expect("plan id is not a string")
            .to_owned()
    }
}

// ---------------------------------------------------------------------------
// Helpers for the things inside a plan (sections 5 onward).

/// The date the helpers give a non-zero starting balance.
pub const START_DATE: &str = "2026-10-01";

impl Server {
    /// Sends `HEAD path`.
    pub fn head(&self, path: &str) -> Response {
        self.request_bytes("HEAD", path, None)
    }

    /// `POST path body`, asserting `201`; returns the created object.
    pub fn create(&self, path: &str, body: &Value) -> Value {
        let res = self.post(path, body);
        assert_eq!(res.status, 201, "POST {path} {body}: {}", res.text());
        res.json()
    }

    /// `GET path`, asserting `200`; returns the body.
    pub fn get_json(&self, path: &str) -> Value {
        let res = self.get(path);
        assert_eq!(res.status, 200, "GET {path}: {}", res.text());
        res.json()
    }

    /// `PATCH path body`, asserting `200`; returns the body.
    pub fn patch_ok(&self, path: &str, body: &Value) -> Value {
        let res = self.patch(path, body);
        assert_eq!(res.status, 200, "PATCH {path} {body}: {}", res.text());
        res.json()
    }

    /// `GET path`, asserting `200` and a JSON array; returns its items.
    pub fn list(&self, path: &str) -> Vec<Value> {
        let body = self.get_json(path);
        body.as_array()
            .unwrap_or_else(|| panic!("GET {path} did not return an array: {body}"))
            .clone()
    }

    /// Creates an account in `plan` from `body`, asserting success.
    pub fn create_account(&self, plan: &str, body: &Value) -> Value {
        self.create(&format!("/plans/{plan}/accounts"), body)
    }

    /// Creates an account named `name` of type `ty`; a non-zero `starting_balance` is dated
    /// `START_DATE`.
    pub fn add_account(&self, plan: &str, name: &str, ty: &str, starting_balance: i64) -> Value {
        let body = if starting_balance == 0 {
            json!({"name": name, "type": ty})
        } else {
            json!({"name": name, "type": ty, "starting_balance": starting_balance, "starting_date": START_DATE})
        };
        self.create_account(plan, &body)
    }

    /// Creates a payee named `name` in `plan`, asserting success.
    pub fn create_payee(&self, plan: &str, name: &str) -> Value {
        self.create(&format!("/plans/{plan}/payees"), &json!({ "name": name }))
    }

    /// Creates a category group named `name` in `plan`, asserting success.
    pub fn create_group(&self, plan: &str, name: &str) -> Value {
        self.create(
            &format!("/plans/{plan}/category_groups"),
            &json!({ "name": name }),
        )
    }

    /// Creates a category named `name` at the end of group `group_id`, asserting success.
    pub fn create_category(&self, plan: &str, group_id: &str, name: &str) -> Value {
        self.create(
            &format!("/plans/{plan}/categories"),
            &json!({ "group_id": group_id, "name": name }),
        )
    }

    /// `GET /plans/{plan}/accounts`.
    pub fn accounts(&self, plan: &str) -> Vec<Value> {
        self.list(&format!("/plans/{plan}/accounts"))
    }

    /// `GET /plans/{plan}/payees`.
    pub fn payees(&self, plan: &str) -> Vec<Value> {
        self.list(&format!("/plans/{plan}/payees"))
    }

    /// `GET /plans/{plan}/categories`: the plan's groups, each with its categories.
    pub fn groups(&self, plan: &str) -> Vec<Value> {
        self.list(&format!("/plans/{plan}/categories"))
    }
}

/// Asserts that `res` has `status`, showing the body if it doesn't.
pub fn assert_status(res: &Response, status: u16, what: &str) {
    assert_eq!(res.status, status, "{what}: body {:?}", res.text());
}

/// Asserts that `res` has `status` and a JSON body whose `error` is a non-empty string.
pub fn assert_error(res: &Response, status: u16, what: &str) {
    assert_status(res, status, what);
    let body: Value = serde_json::from_slice(&res.body)
        .unwrap_or_else(|e| panic!("{what}: error body is not JSON ({e}): {:?}", res.text()));
    match body.get("error") {
        Some(Value::String(s)) if !s.is_empty() => {}
        _ => panic!("{what}: body has no non-empty string `error`: {body}"),
    }
}

/// The `id` of `obj`, which must be a non-empty string.
pub fn id_of(obj: &Value) -> String {
    match obj.get("id") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => panic!("no non-empty string `id` in {obj}"),
    }
}

/// The string field `field` of `obj`.
pub fn str_field(obj: &Value, field: &str) -> String {
    obj.get(field)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("`{field}` is not a string in {obj}"))
        .to_owned()
}

/// The ids of a list of objects, in order.
pub fn ids_of(list: &[Value]) -> Vec<String> {
    list.iter().map(id_of).collect()
}

/// The names of a list of objects, in order.
pub fn names_of(list: &[Value]) -> Vec<String> {
    list.iter().map(|v| str_field(v, "name")).collect()
}

/// Asserts that `obj` is an object with every field in `fields` present (possibly `null`).
pub fn assert_fields(obj: &Value, fields: &[&str], what: &str) {
    let map = obj
        .as_object()
        .unwrap_or_else(|| panic!("{what}: not an object: {obj}"));
    for field in fields {
        assert!(
            map.contains_key(*field),
            "{what}: lacks field `{field}`: {obj}"
        );
    }
}

/// Every response field sections 4 to 10 name, and the fields section 18 adds to them.
const SPEC_FIELDS: [&str; 34] = [
    "target",
    "by_date",
    "start_month",
    "due",
    "underfunded",
    "account_id",
    "date",
    "amount",
    "payee_id",
    "category_id",
    "memo",
    "cleared",
    "approved",
    "flag_color",
    "transfer_transaction_id",
    "subtransactions",
    "id",
    "name",
    "currency_code",
    "type",
    "on_budget",
    "closed",
    "note",
    "balance",
    "cleared_balance",
    "uncleared_balance",
    "transfer_payee_id",
    "payment_category_id",
    "transfer_account_id",
    "hidden",
    "internal",
    "categories",
    "group_id",
    "payment_account_id",
];

/// `value` with only the object fields the spec names, at every depth. Responses may carry
/// other fields (SPEC 3.6), so compare objects from different responses through this.
pub fn spec_fields(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| SPEC_FIELDS.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), spec_fields(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(spec_fields).collect()),
        other => other.clone(),
    }
}

/// Asserts that `actual` has everything `expected` has: each field of an expected object,
/// present with a matching value, and arrays of the same length whose items match in order.
/// Fields that `expected` doesn't name are allowed (SPEC 3.6).
pub fn assert_matches(actual: &Value, expected: &Value, what: &str) {
    fn walk(actual: &Value, expected: &Value, at: &str, what: &str, whole: &Value) {
        match expected {
            Value::Object(fields) => {
                let Some(obj) = actual.as_object() else {
                    panic!("{what}: {at} is {actual}, expected an object\nwhole: {whole}");
                };
                for (key, want) in fields {
                    let Some(got) = obj.get(key) else {
                        panic!("{what}: {at} lacks field `{key}`\nwhole: {whole}");
                    };
                    walk(got, want, &format!("{at}.{key}"), what, whole);
                }
            }
            Value::Array(items) => {
                let Some(arr) = actual.as_array() else {
                    panic!("{what}: {at} is {actual}, expected an array\nwhole: {whole}");
                };
                assert_eq!(
                    arr.len(),
                    items.len(),
                    "{what}: {at} has {} items, expected {}\nwhole: {whole}",
                    arr.len(),
                    items.len()
                );
                for (i, (got, want)) in arr.iter().zip(items).enumerate() {
                    walk(got, want, &format!("{at}[{i}]"), what, whole);
                }
            }
            _ => assert!(
                actual == expected,
                "{what}: {at} is {actual}, expected {expected}\nwhole: {whole}"
            ),
        }
    }
    walk(actual, expected, "body", what, actual);
}

// ---------------------------------------------------------------------------
// Helpers for transactions (sections 8 to 10).

/// Every field a transaction response has (8.1's example).
pub const TRANSACTION_FIELDS: [&str; 13] = [
    "id",
    "account_id",
    "date",
    "amount",
    "payee_id",
    "category_id",
    "memo",
    "cleared",
    "approved",
    "flag_color",
    "transfer_account_id",
    "transfer_transaction_id",
    "subtransactions",
];

impl Server {
    /// `POST /plans/{plan}/transactions body`, whatever the outcome.
    pub fn post_transaction(&self, plan: &str, body: &Value) -> Response {
        self.post(&format!("/plans/{plan}/transactions"), body)
    }

    /// Creates a transaction, asserting `201`; returns it.
    pub fn create_transaction(&self, plan: &str, body: &Value) -> Value {
        self.create(&format!("/plans/{plan}/transactions"), body)
    }

    /// `PATCH /plans/{plan}/transactions/{id} body`, whatever the outcome.
    pub fn patch_transaction(&self, plan: &str, id: &str, body: &Value) -> Response {
        self.patch(&format!("/plans/{plan}/transactions/{id}"), body)
    }

    /// `PATCH` a transaction, asserting `200`; returns it.
    pub fn patch_transaction_ok(&self, plan: &str, id: &str, body: &Value) -> Value {
        self.patch_ok(&format!("/plans/{plan}/transactions/{id}"), body)
    }

    /// `GET /plans/{plan}/transactions/{id}`, asserting `200`.
    pub fn transaction(&self, plan: &str, id: &str) -> Value {
        self.get_json(&format!("/plans/{plan}/transactions/{id}"))
    }

    /// `GET /plans/{plan}/transactions/{id}`, whatever the outcome.
    pub fn get_transaction(&self, plan: &str, id: &str) -> Response {
        self.get(&format!("/plans/{plan}/transactions/{id}"))
    }

    /// `DELETE /plans/{plan}/transactions/{id}`, whatever the outcome.
    pub fn delete_transaction(&self, plan: &str, id: &str) -> Response {
        self.delete(&format!("/plans/{plan}/transactions/{id}"))
    }

    /// `GET /plans/{plan}/transactions`.
    pub fn transactions(&self, plan: &str) -> Vec<Value> {
        self.list(&format!("/plans/{plan}/transactions"))
    }

    /// `GET /plans/{plan}/transactions?{query}`.
    pub fn transactions_where(&self, plan: &str, query: &str) -> Vec<Value> {
        self.list(&format!("/plans/{plan}/transactions?{query}"))
    }

    /// `GET /plans/{plan}/accounts/{id}`, asserting `200`.
    pub fn account(&self, plan: &str, id: &str) -> Value {
        self.get_json(&format!("/plans/{plan}/accounts/{id}"))
    }

    /// The account's `(balance, cleared_balance, uncleared_balance)`.
    pub fn balances(&self, plan: &str, id: &str) -> (i64, i64, i64) {
        let a = self.account(plan, id);
        let get = |f: &str| {
            a[f].as_i64()
                .unwrap_or_else(|| panic!("`{f}` isn't an integer: {a}"))
        };
        (
            get("balance"),
            get("cleared_balance"),
            get("uncleared_balance"),
        )
    }

    /// Everything the plan's list endpoints return, to compare before and after.
    pub fn plan_snapshot(&self, plan: &str) -> Value {
        json!({
            "accounts": self.accounts(plan),
            "payees": self.payees(plan),
            "categories": self.groups(plan),
            "transactions": self.transactions(plan),
        })
    }
}

/// An account's id and its transfer payee's id.
#[derive(Clone, Debug)]
pub struct Acct {
    pub id: String,
    pub payee: String,
}

impl Acct {
    pub fn from(account: &Value) -> Acct {
        Acct {
            id: id_of(account),
            payee: str_field(account, "transfer_payee_id"),
        }
    }
}

/// A plan with one account of each type, all with zero starting balances (so no
/// transactions), and a group `Everyday` holding `Groceries` and `Household`.
pub struct Budget {
    pub plan: String,
    /// `checking`
    pub checking: Acct,
    /// `savings`
    pub savings: Acct,
    /// `cash`
    pub wallet: Acct,
    /// `creditCard`
    pub visa: Acct,
    /// Visa's payment category.
    pub visa_payment: String,
    /// `lineOfCredit`
    pub loc: Acct,
    /// `otherAsset`
    pub house: Acct,
    /// `otherLiability`
    pub mortgage: Acct,
    pub group: String,
    pub groceries: String,
    pub household: String,
}

impl Budget {
    pub fn new(server: &Server) -> Budget {
        let plan = server.plan_id("Household");
        let checking = server.add_account(&plan, "Checking", "checking", 0);
        let savings = server.add_account(&plan, "Savings", "savings", 0);
        let wallet = server.add_account(&plan, "Wallet", "cash", 0);
        let visa = server.add_account(&plan, "Visa", "creditCard", 0);
        let loc = server.add_account(&plan, "Credit Line", "lineOfCredit", 0);
        let house = server.add_account(&plan, "House", "otherAsset", 0);
        let mortgage = server.add_account(&plan, "Mortgage", "otherLiability", 0);
        let group = id_of(&server.create_group(&plan, "Everyday"));
        let groceries = id_of(&server.create_category(&plan, &group, "Groceries"));
        let household = id_of(&server.create_category(&plan, &group, "Household"));
        Budget {
            visa_payment: str_field(&visa, "payment_category_id"),
            checking: Acct::from(&checking),
            savings: Acct::from(&savings),
            wallet: Acct::from(&wallet),
            visa: Acct::from(&visa),
            loc: Acct::from(&loc),
            house: Acct::from(&house),
            mortgage: Acct::from(&mortgage),
            plan,
            group,
            groceries,
            household,
        }
    }

    /// `/plans/{plan}{rest}`.
    pub fn path(&self, rest: &str) -> String {
        format!("/plans/{}{rest}", self.plan)
    }

    /// `/plans/{plan}/transactions/{id}`.
    pub fn txn_path(&self, id: &str) -> String {
        self.path(&format!("/transactions/{id}"))
    }

    /// A valid body for spending `amount` (negative) from Checking on Groceries.
    pub fn spend(&self, amount: i64) -> Value {
        json!({"account_id": self.checking.id, "date": "2026-10-04", "amount": amount, "category_id": self.groceries})
    }
}

// ---------------------------------------------------------------------------
// Helpers for months (section 11).

/// Every field a month response has (11.8's example).
pub const MONTH_FIELDS: [&str; 10] = [
    "month",
    "income",
    "cash_advances",
    "assigned",
    "activity",
    "cash_overspending_last_month",
    "left_over_from_last_month",
    "assigned_in_future",
    "ready_to_assign",
    "categories",
];

/// Every field a category's month entry has (11.2's example).
pub const MONTH_ENTRY_FIELDS: [&str; 6] = [
    "category_id",
    "assigned",
    "activity",
    "available",
    "cash_overspending",
    "credit_overspending",
];

/// `/plans/{plan}/months/{month}`.
pub fn month_path(plan: &str, month: &str) -> String {
    format!("/plans/{plan}/months/{month}")
}

/// `/plans/{plan}/months/{month}/categories/{category}`.
pub fn entry_path(plan: &str, month: &str, category: &str) -> String {
    format!("/plans/{plan}/months/{month}/categories/{category}")
}

/// The month entry (11.3) of a category with no spending in credit accounts.
pub fn entry(
    category: &str,
    assigned: i64,
    activity: i64,
    available: i64,
    cash_overspending: i64,
) -> Value {
    json!({"category_id": category, "assigned": assigned, "activity": activity, "available": available,
           "cash_overspending": cash_overspending, "credit_overspending": 0})
}

impl Server {
    /// `GET /plans/{plan}/months/{month}`, asserting `200`.
    pub fn month(&self, plan: &str, month: &str) -> Value {
        self.get_json(&month_path(plan, month))
    }

    /// `GET /plans/{plan}/months/{month}/categories/{category}`, asserting `200`.
    pub fn month_entry(&self, plan: &str, month: &str, category: &str) -> Value {
        self.get_json(&entry_path(plan, month, category))
    }

    /// `PATCH` a category's `assigned` for a month, asserting `200`; returns the entry.
    pub fn assign(&self, plan: &str, month: &str, category: &str, assigned: i64) -> Value {
        self.patch_ok(
            &entry_path(plan, month, category),
            &json!({ "assigned": assigned }),
        )
    }
}

/// A plan without credit accounts (section 11 leaves their months to section 12): one
/// account of each cash and tracking type, all with zero starting balances, and a group
/// `Everyday` holding `Groceries` and `Household`.
pub struct CashBudget {
    pub plan: String,
    /// `checking`
    pub checking: Acct,
    /// `savings`
    pub savings: Acct,
    /// `cash`
    pub wallet: Acct,
    /// `otherAsset`
    pub house: Acct,
    /// `otherLiability`
    pub mortgage: Acct,
    pub group: String,
    pub groceries: String,
    pub household: String,
}

impl CashBudget {
    pub fn new(server: &Server) -> CashBudget {
        let plan = server.plan_id("Household");
        let checking = Acct::from(&server.add_account(&plan, "Checking", "checking", 0));
        let savings = Acct::from(&server.add_account(&plan, "Savings", "savings", 0));
        let wallet = Acct::from(&server.add_account(&plan, "Wallet", "cash", 0));
        let house = Acct::from(&server.add_account(&plan, "House", "otherAsset", 0));
        let mortgage = Acct::from(&server.add_account(&plan, "Mortgage", "otherLiability", 0));
        let group = id_of(&server.create_group(&plan, "Everyday"));
        let groceries = id_of(&server.create_category(&plan, &group, "Groceries"));
        let household = id_of(&server.create_category(&plan, &group, "Household"));
        CashBudget {
            plan,
            checking,
            savings,
            wallet,
            house,
            mortgage,
            group,
            groceries,
            household,
        }
    }

    /// Creates a transaction of `amount` in `account` on `date` with `category`; returns it.
    pub fn txn(
        &self,
        server: &Server,
        account: &Acct,
        date: &str,
        amount: i64,
        category: &str,
    ) -> Value {
        server.create_transaction(
            &self.plan,
            &json!({"account_id": account.id, "date": date, "amount": amount, "category_id": category}),
        )
    }

    /// `GET` the month.
    pub fn month(&self, server: &Server, month: &str) -> Value {
        server.month(&self.plan, month)
    }

    /// `GET` a category's month entry.
    pub fn entry(&self, server: &Server, month: &str, category: &str) -> Value {
        server.month_entry(&self.plan, month, category)
    }

    /// Sets a category's `assigned` for a month.
    pub fn assign(&self, server: &Server, month: &str, category: &str, assigned: i64) -> Value {
        server.assign(&self.plan, month, category, assigned)
    }
}

// ---------------------------------------------------------------------------
// Helpers for credit accounts in months (sections 11 and 12).

/// A category's month entry (11.3), with both overspending fields.
pub fn credit_entry(
    category: &str,
    assigned: i64,
    activity: i64,
    available: i64,
    cash_overspending: i64,
    credit_overspending: i64,
) -> Value {
    json!({"category_id": category, "assigned": assigned, "activity": activity, "available": available,
           "cash_overspending": cash_overspending, "credit_overspending": credit_overspending})
}

/// The month entry of a category with nothing in it.
pub fn zero_entry(category: &str) -> Value {
    credit_entry(category, 0, 0, 0, 0, 0)
}

/// Asserts 11.7's closing identity on a month: `ready_to_assign` = `left_over_from_last_month`
/// + `income` + `cash_advances` - `cash_overspending_last_month` - `assigned`
/// - `assigned_in_future`, with `assigned_in_future` never negative.
pub fn assert_month_identity(m: &Value) {
    let f = |k: &str| {
        m[k].as_i64()
            .unwrap_or_else(|| panic!("`{k}` isn't an integer: {m}"))
    };
    let expected = f("left_over_from_last_month") + f("income") + f("cash_advances")
        - f("cash_overspending_last_month")
        - f("assigned")
        - f("assigned_in_future");
    assert_eq!(
        f("ready_to_assign"),
        expected,
        "11.7's identity doesn't hold: {m}"
    );
    assert!(
        f("assigned_in_future") >= 0,
        "negative assigned_in_future: {m}"
    );
}

/// A credit account's id, transfer payee and payment category.
#[derive(Clone, Debug)]
pub struct Card {
    pub id: String,
    pub payee: String,
    pub payment: String,
}

impl Card {
    pub fn from(account: &Value) -> Card {
        Card {
            id: id_of(account),
            payee: str_field(account, "transfer_payee_id"),
            payment: str_field(account, "payment_category_id"),
        }
    }

    /// The account and its transfer payee.
    pub fn acct(&self) -> Acct {
        Acct {
            id: self.id.clone(),
            payee: self.payee.clone(),
        }
    }
}

/// A plan with credit accounts: Checking, Savings and Wallet (cash), Visa (`creditCard`) and
/// Credit Line (`lineOfCredit`), created in that order, then House and Mortgage (tracking),
/// all with zero starting balances, and a group `Everyday` holding `Groceries` and
/// `Household`. Its months list Visa's payment category, Credit Line's, Groceries and
/// Household, in that order.
pub struct CreditBudget {
    pub plan: String,
    /// `checking`
    pub checking: Acct,
    /// `savings`
    pub savings: Acct,
    /// `cash`
    pub wallet: Acct,
    /// `creditCard`, the first credit account.
    pub visa: Acct,
    /// Visa's payment category.
    pub visa_payment: String,
    /// `lineOfCredit`, the second credit account.
    pub line: Acct,
    /// Credit Line's payment category.
    pub line_payment: String,
    /// `otherAsset`
    pub house: Acct,
    /// `otherLiability`
    pub mortgage: Acct,
    pub group: String,
    pub groceries: String,
    pub household: String,
}

impl CreditBudget {
    pub fn new(server: &Server) -> CreditBudget {
        let plan = server.plan_id("Household");
        let checking = Acct::from(&server.add_account(&plan, "Checking", "checking", 0));
        let savings = Acct::from(&server.add_account(&plan, "Savings", "savings", 0));
        let wallet = Acct::from(&server.add_account(&plan, "Wallet", "cash", 0));
        let visa = Card::from(&server.add_account(&plan, "Visa", "creditCard", 0));
        let line = Card::from(&server.add_account(&plan, "Credit Line", "lineOfCredit", 0));
        let house = Acct::from(&server.add_account(&plan, "House", "otherAsset", 0));
        let mortgage = Acct::from(&server.add_account(&plan, "Mortgage", "otherLiability", 0));
        let group = id_of(&server.create_group(&plan, "Everyday"));
        let groceries = id_of(&server.create_category(&plan, &group, "Groceries"));
        let household = id_of(&server.create_category(&plan, &group, "Household"));
        CreditBudget {
            plan,
            checking,
            savings,
            wallet,
            visa_payment: visa.payment.clone(),
            visa: visa.acct(),
            line_payment: line.payment.clone(),
            line: line.acct(),
            house,
            mortgage,
            group,
            groceries,
            household,
        }
    }

    /// Creates a transaction of `amount` in `account` on `date` with `category`; returns it.
    pub fn txn(
        &self,
        server: &Server,
        account: &Acct,
        date: &str,
        amount: i64,
        category: &str,
    ) -> Value {
        server.create_transaction(
            &self.plan,
            &json!({"account_id": account.id, "date": date, "amount": amount, "category_id": category}),
        )
    }

    /// Creates a transfer between two on-budget accounts, entered in `from` with `to`'s
    /// transfer payee; `amount` is `from`'s half. Returns `from`'s half.
    pub fn transfer(
        &self,
        server: &Server,
        from: &Acct,
        to: &Acct,
        date: &str,
        amount: i64,
    ) -> Value {
        server.create_transaction(
            &self.plan,
            &json!({"account_id": from.id, "date": date, "amount": amount, "payee_id": to.payee}),
        )
    }

    /// `GET` the month.
    pub fn month(&self, server: &Server, month: &str) -> Value {
        server.month(&self.plan, month)
    }

    /// `GET` a category's month entry.
    pub fn entry(&self, server: &Server, month: &str, category: &str) -> Value {
        server.month_entry(&self.plan, month, category)
    }

    /// Sets a category's `assigned` for a month.
    pub fn assign(&self, server: &Server, month: &str, category: &str, assigned: i64) -> Value {
        server.assign(&self.plan, month, category, assigned)
    }

    /// Asserts that the month lists exactly `entries` (Visa's payment category, Credit
    /// Line's, Groceries, Household), that `GET` on each entry returns the same, and that
    /// the month satisfies 11.7's identity. Returns the month.
    pub fn check(&self, server: &Server, month: &str, entries: [Value; 4], what: &str) -> Value {
        let got = self.month(server, month);
        assert_matches(
            &got,
            &json!({ "categories": entries }),
            &format!("{what}: {month}"),
        );
        assert_month_identity(&got);
        for e in &entries {
            let category = e["category_id"].as_str().unwrap();
            assert_matches(
                &self.entry(server, month, category),
                e,
                &format!("{what}: GET {month} entry"),
            );
        }
        got
    }
}

/// `base` with `field` set to `value`, or removed if `value` is `None`.
pub fn with(base: &Value, field: &str, value: Option<Value>) -> Value {
    let mut body = base.clone();
    let map = body.as_object_mut().expect("base isn't an object");
    match value {
        Some(v) => {
            map.insert(field.to_owned(), v);
        }
        None => {
            map.remove(field);
        }
    }
    body
}

/// `base` with every field of `extra` (an object) added or replaced.
pub fn merged(base: &Value, extra: &Value) -> Value {
    let mut body = base.clone();
    let map = body.as_object_mut().expect("base isn't an object");
    for (k, v) in extra.as_object().expect("extra isn't an object") {
        map.insert(k.clone(), v.clone());
    }
    body
}
