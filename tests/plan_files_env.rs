//! SPEC 15.5, 15.7 and 15.9 in conditions the earlier persistence tests leave out: skip
//! reports for names with characters that aren't control characters, and a `TMPDIR` the
//! server can't use. Only `MYBUDGET_DATA` names where the server keeps its data (15.1), so
//! nothing it does with plan files may depend on another directory being usable.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use mybudget_testsuite::*;

/// Values of `TMPDIR` that name nothing a program can make files in: a directory that
/// doesn't exist, a regular file, and a directory without write permission. Each is made
/// in `scratch`.
fn unusable_tmpdirs(scratch: &Scratch) -> Vec<(&'static str, PathBuf)> {
    let missing = scratch.join("no-such-tmp");
    let file = scratch.join("tmp-is-a-file");
    fs::write(&file, b"not a directory").unwrap();
    let locked = scratch.join("locked-tmp");
    fs::create_dir(&locked).unwrap();
    chmod(&locked, 0o555);
    if fs::write(locked.join("probe"), b"x").is_ok() {
        panic!("test premise: files can still be made in a directory with mode 555");
    }
    vec![
        ("TMPDIR names a missing directory", missing),
        ("TMPDIR names a regular file", file),
        ("TMPDIR names a directory without write permission", locked),
    ]
}

// ---- 15.5 ----

#[test]
fn spec_15_5_plan_files_are_served_whatever_tmpdir_names() {
    let dir = DataDir::new();
    let mut server = dir.start();
    build_rich_plan(&server, "Household");
    server.plan_id("Garden");
    let before = server.everything(&rich_months());
    server.kill();
    let elsewhere = Scratch::new();
    for (what, tmpdir) in unusable_tmpdirs(&elsewhere) {
        let mut server = dir.launch().env("TMPDIR", &tmpdir).start();
        assert_same_data(
            &server.everything(&rich_months()),
            &before,
            &format!("{what}: the plans served"),
        );
        // Changes are saved, and served again after a restart, all the same.
        let plan = server.plan_id("Extra");
        let after = server.everything(&rich_months());
        server.restart();
        assert_same_data(
            &server.everything(&rich_months()),
            &after,
            &format!("{what}: after making a plan and restarting"),
        );
        assert_status(
            &server.delete(&format!("/plans/{plan}")),
            204,
            &format!("{what}: DELETE the extra plan"),
        );
        server.kill();
    }
}

// ---- 15.7 ----

#[test]
fn spec_15_7_a_skip_report_writes_a_name_without_control_characters_as_it_is() {
    // None of these holds a control character or a line break: a variation selector (as
    // in the emoji ✈️), a no-break space, an ideographic space, a combining accent (as in
    // a decomposed é), double quotes and a backslash.
    let names = [
        "Trip \u{2708}\u{fe0f}.sqlite",
        "Rent\u{a0}2027.sqlite",
        "Ideas\u{3000}Box.sqlite",
        "Cafe\u{301} Bills.sqlite",
        "Say \"hi\".sqlite",
        "Back\\slash.sqlite",
    ];
    let dir = DataDir::new();
    for name in names {
        fs::write(dir.file(name), b"not a database, so not a plan file").unwrap();
    }
    let server = dir.start();
    assert_eq!(
        server.list("/plans"),
        Vec::<Value>::new(),
        "plans served from files that aren't plan files"
    );
    // Every skipped file gets its line before the server listens, or soon after.
    let all_named = server.process.wait_for_stderr(Duration::from_secs(5), |_| {
        let lines = server.process.stderr_lines();
        names
            .iter()
            .all(|name| lines.iter().any(|line| line.contains(name)))
    });
    let lines = server.process.stderr_lines();
    let unnamed: Vec<&str> = names
        .into_iter()
        .filter(|name| !lines.iter().any(|line| line.contains(name)))
        .collect();
    assert!(
        all_named && unnamed.is_empty(),
        "no line on stderr names these skipped files as they are: {unnamed:?}; stderr: {lines:?}"
    );
}

// ---- 15.9 ----

#[test]
fn spec_15_9_migrate_works_whatever_tmpdir_names() {
    let dir = DataDir::new();
    let mut server = dir.start();
    build_rich_plan(&server, "Household");
    let before = server.everything(&rich_months());
    server.kill();
    let file = dir.file("Household.sqlite");
    let bytes = read_bytes(&file);
    let elsewhere = Scratch::new();
    for (what, tmpdir) in unusable_tmpdirs(&elsewhere) {
        let finished = Launch::new()
            .env("TMPDIR", &tmpdir)
            .args(["migrate".as_ref(), file.as_os_str(), LATEST.as_ref()])
            .run_unless_listening(Duration::from_secs(10));
        finished.assert_succeeded(&format!("{what}: migrate to the file's own version"));
        assert!(
            read_bytes(&file) == bytes,
            "{what}: migrating to the file's own version changed it"
        );
    }
    let server = dir.start();
    assert_same_data(
        &server.everything(&rich_months()),
        &before,
        "after the migrations",
    );
}
