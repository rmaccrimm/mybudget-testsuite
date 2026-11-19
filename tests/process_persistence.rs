//! SPEC 1.4 with `MYBUDGET_DATA` set (section 15): the server still exits with status 0
//! within one second of its stdin reaching end of file, while it loads its plan files and
//! while it saves changes, and (15.5) every change it acknowledged before exiting is kept.
//! When end of file comes before it is listening, it never prints 1.3's line.

use std::net::{TcpListener, TcpStream};
use std::process::ExitStatus;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use mybudget_testsuite::*;

/// How soon after its stdin reaches end of file the server must have exited (SPEC 1.4).
const EXIT_WITHIN: Duration = Duration::from_secs(1);

/// Enough plan files that loading them all takes well over a second here (about 1.5 ms
/// each when this was written).
const MANY_PLANS: usize = 2000;

/// Fills `dir` with `MANY_PLANS` plans, each with an account, and stops the server.
fn fill_with_plans(dir: &DataDir) {
    let mut s = dir.start();
    let remotes: Vec<_> = (0..4).map(|_| s.remote()).collect();
    let workers: Vec<_> = remotes
        .into_iter()
        .enumerate()
        .map(|(w, r)| {
            thread::spawn(move || {
                for i in (w..MANY_PLANS).step_by(4) {
                    let res = r
                        .try_request(
                            "POST",
                            "/plans",
                            Some(&json!({"name": format!("Plan {i}")})),
                        )
                        .expect("POST /plans got no response");
                    assert_eq!(res.status, 201, "POST /plans: {}", res.text());
                    let plan = str_field(&res.json(), "id").to_owned();
                    let res = r
                        .try_request(
                            "POST",
                            &format!("/plans/{plan}/accounts"),
                            Some(&json!({"name": "Checking", "type": "checking",
                                         "starting_balance": 1000, "starting_date": "2026-10-01"})),
                        )
                        .expect("POST accounts got no response");
                    assert_eq!(res.status, 201, "POST accounts: {}", res.text());
                }
            })
        })
        .collect();
    for w in workers {
        w.join().expect("a worker panicked");
    }
    s.kill();
}

#[test]
fn spec_1_4_exits_within_one_second_when_stdin_closes_while_plan_files_load() {
    let dir = DataDir::new();
    fill_with_plans(&dir);
    // How long loading takes, for the message below.
    let started = Instant::now();
    let s = dir.start();
    let startup = started.elapsed();
    drop(s);

    let mut process = dir.launch().exit_on_stdin_eof("1").stdin_pipe().spawn();
    let closed = Instant::now();
    process.close_stdin();
    let status = process.wait_exit(EXIT_WITHIN);
    let waited = closed.elapsed();
    match status {
        Some(status) => assert_eq!(
            status.code(),
            Some(0),
            "stdin closed as the server started on {MANY_PLANS} plan files: exited with {status}"
        ),
        None => panic!(
            "stdin closed as the server started on {MANY_PLANS} plan files: still running \
             {waited:?} later (starting on them takes {startup:?} here); stdout {:?}",
            process.stdout_lines()
        ),
    }
}

/// A localhost address with a port free at the moment, for a server whose listening the test
/// checks before the server prints its address.
fn free_addr() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("failed to find a free port");
    listener.local_addr().unwrap().to_string()
}

/// Whether something accepts connections on `addr`.
fn accepts_connections(addr: &str) -> bool {
    TcpStream::connect_timeout(&addr.parse().unwrap(), Duration::from_millis(200)).is_ok()
}

/// Waits up to `EXIT_TIMEOUT` for `process` to exit (panicking if it doesn't) and returns
/// its status, how long it took, and everything it wrote to stdout.
fn wait_for_exit(process: &mut Process, what: &str) -> (ExitStatus, Duration, Vec<String>) {
    let started = Instant::now();
    let Some(status) = process.wait_exit(EXIT_TIMEOUT) else {
        panic!(
            "{what}: still running after {EXIT_TIMEOUT:?}; stdout {:?}",
            process.stdout_lines()
        );
    };
    let waited = started.elapsed();
    // Let the reader thread take the last of stdout.
    sleep(Duration::from_millis(200));
    (status, waited, process.stdout_lines())
}

#[test]
fn spec_1_4_does_not_print_listening_when_stdin_closes_while_plan_files_load() {
    let dir = DataDir::new();
    fill_with_plans(&dir);
    let addr = free_addr();
    let mut process = dir
        .launch()
        .addr(&addr)
        .exit_on_stdin_eof("1")
        .stdin_pipe()
        .spawn();
    // A server may listen before it loads its data; end of file then doesn't come before it
    // is listening, and the line is allowed.
    let listening = accepts_connections(&addr);
    process.close_stdin();
    let what = format!("stdin closed as the server started on {MANY_PLANS} plan files");
    let (_, _, stdout) = wait_for_exit(&mut process, &what);
    if listening {
        eprintln!("{what}: the server was already listening, so it may print its address");
        return;
    }
    assert!(
        !stdout.iter().any(|l| l.starts_with("listening on")),
        "{what}, before it was listening on {addr}: it printed {stdout:?}"
    );
}

#[test]
fn spec_1_4_exits_without_listening_when_stdin_is_dev_null_and_plan_files_load() {
    let dir = DataDir::new();
    fill_with_plans(&dir);
    // Stdin is /dev/null: at end of file from the moment the server starts.
    let mut process = dir.launch().exit_on_stdin_eof("1").spawn();
    let what = format!("stdin /dev/null, starting on {MANY_PLANS} plan files");
    let (status, waited, stdout) = wait_for_exit(&mut process, &what);
    assert!(
        !stdout.iter().any(|l| l.starts_with("listening on")),
        "{what}: stdin was at end of file before it was listening, yet it printed {stdout:?}"
    );
    assert_eq!(status.code(), Some(0), "{what}: exited with {status}");
    assert!(
        waited <= EXIT_WITHIN,
        "{what}: exited only {waited:?} after it started"
    );
}

/// One plan per worker, each with an account to add transactions to.
struct Worker {
    plan: String,
    account: String,
}

/// Starts a server on `dir` with `MYBUDGET_EXIT_ON_STDIN_EOF=1`, has 4 threads create
/// transactions as fast as they can, closes stdin while they do, and waits up to
/// `EXIT_WITHIN` for the server to exit. Returns the exit status (`None` if it was still
/// running, when it's killed), and each acknowledged transaction with its plan.
fn close_stdin_while_saving(dir: &DataDir) -> (Option<ExitStatus>, Vec<(String, Value)>) {
    let mut server = dir.launch().exit_on_stdin_eof("1").stdin_pipe().start();
    let workers: Vec<Worker> = (0..4)
        .map(|i| {
            let plan = server.plan_id(&format!("Plan {i}"));
            let account = id_of(&server.add_account(&plan, "Checking", "checking", 0));
            Worker { plan, account }
        })
        .collect();
    let stop = Arc::new(AtomicBool::new(false));
    let threads: Vec<_> = workers
        .into_iter()
        .map(|w| {
            let r = server.remote();
            let stop = stop.clone();
            thread::spawn(move || {
                let mut acknowledged = Vec::new();
                let mut n = 0;
                while !stop.load(Ordering::Relaxed) {
                    n += 1;
                    let body = json!({"account_id": w.account, "date": "2026-10-05",
                                      "amount": -n, "memo": format!("txn {n}"),
                                      "category_id": "ready_to_assign"});
                    match r.try_request(
                        "POST",
                        &format!("/plans/{}/transactions", w.plan),
                        Some(&body),
                    ) {
                        Ok(res) if res.status == 201 => {
                            acknowledged.push((w.plan.clone(), res.json()))
                        }
                        Ok(res) => {
                            panic!("POST transactions: status {}: {}", res.status, res.text())
                        }
                        // The server has exited.
                        Err(_) => break,
                    }
                }
                acknowledged
            })
        })
        .collect();
    sleep(Duration::from_millis(400));
    server.process.close_stdin();
    let status = server.process.wait_exit(EXIT_WITHIN);
    stop.store(true, Ordering::Relaxed);
    if status.is_none() {
        server.kill();
    }
    let mut acknowledged = Vec::new();
    for t in threads {
        acknowledged.extend(t.join().expect("a worker panicked"));
    }
    assert!(
        !acknowledged.is_empty(),
        "test premise: no transaction was acknowledged before stdin closed"
    );
    (status, acknowledged)
}

#[test]
fn spec_1_4_exits_within_one_second_when_stdin_closes_while_changes_are_saved() {
    let dir = DataDir::new();
    let (status, _) = close_stdin_while_saving(&dir);
    match status {
        Some(status) => assert_eq!(
            status.code(),
            Some(0),
            "stdin closed while changes were being saved: exited with {status}"
        ),
        None => panic!(
            "stdin closed while changes were being saved: still running after {EXIT_WITHIN:?}"
        ),
    }
}

#[test]
fn spec_15_5_changes_acknowledged_before_an_exit_at_stdin_eof_are_kept() {
    let dir = DataDir::new();
    let (_, acknowledged) = close_stdin_while_saving(&dir);
    let server = dir.start();
    let mut missing = Vec::new();
    for (plan, txn) in &acknowledged {
        let res = server.get(&format!("/plans/{plan}/transactions/{}", id_of(txn)));
        if res.status != 200 {
            missing.push(txn.clone());
            continue;
        }
        assert_eq!(
            &res.json(),
            txn,
            "an acknowledged transaction after the restart"
        );
    }
    assert!(
        missing.is_empty(),
        "{} of {} acknowledged transactions are gone after the exit and a restart: {:?}",
        missing.len(),
        acknowledged.len(),
        &missing[..missing.len().min(5)]
    );
}
