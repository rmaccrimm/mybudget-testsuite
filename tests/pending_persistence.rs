//! SPEC 19.6: pending imports and fingerprints are schema version 4 (15.8). They survive a
//! restart, and migrate both ways: migrating to version 3 or below drops them, and migrating
//! back up restores everything else exactly.

use mybudget_testsuite::*;

fn months() -> Vec<String> {
    months_between("2026-09", "2026-12")
}

/// A plan, Household, with one import (of `numbered_file(1)`, so its fingerprint is had), one
/// pending import for Checking (the example), and one dismissed pending import (of
/// `numbered_file(2)`, whose fingerprint stays had). Returns the plan and the pending import
/// still pending.
fn build(s: &Server) -> (ExamplePlan, String) {
    let e = ExamplePlan::new(s);
    s.import_into(&e.plan, &numbered_file(1), &e.checking);
    let pending = id_of(&s.add_pending(&e.plan, &example_file(), "October.ofx", json!(e.checking)));
    let dismissed = id_of(&s.add_pending(&e.plan, &numbered_file(2), "gone.ofx", Value::Null));
    assert_status(
        &s.dismiss_pending(&e.plan, &dismissed),
        204,
        "the dismissal",
    );
    (e, pending)
}

/// What the plan serves about its pending imports: the list, and the preview of the first.
fn pending_state(s: &Server, plan: &str, pending: &str) -> Value {
    json!({
        "list": s.pending_list(plan),
        "preview": s.preview_pending(plan, pending).json(),
    })
}

#[test]
fn spec_19_6_pending_imports_and_fingerprints_survive_a_restart() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let (e, pending) = build(&s);
    assert_eq!(
        user_version(dir.file("Household.sqlite")),
        4,
        "the plan file's schema version"
    );
    let before = pending_state(&s, &e.plan, &pending);
    assert_eq!(
        before["list"].as_array().map(Vec::len),
        Some(1),
        "test premise: {before}"
    );
    s.restart();
    assert_eq!(
        pending_state(&s, &e.plan, &pending),
        before,
        "the pending imports and their previews after a restart"
    );
    for (what, file) in [
        ("the example", example_file()),
        ("the imported file", numbered_file(1)),
        ("the dismissed file", numbered_file(2)),
    ] {
        assert_error(
            &s.pending_attempt(&e.plan, &file, "again.ofx", Value::Null),
            409,
            &format!("{what} after a restart"),
        );
    }
    assert_status(
        &s.import_pending(&e.plan, &pending, json!([{"account_id": e.checking}])),
        200,
        "the import of the pending import after a restart",
    );
    assert!(s.pending_list(&e.plan).is_empty());
}

#[test]
fn spec_19_6_migrating_to_version_3_or_below_drops_pending_imports_and_fingerprints() {
    for version in ["3", "2", "1"] {
        let dir = DataDir::new();
        let mut s = dir.start();
        let (e, _pending) = build(&s);
        s.kill();
        let file = dir.file("Household.sqlite");
        migrate(&file, version).assert_succeeded(&format!("migrate to version {version}"));
        assert_eq!(
            user_version(&file),
            version.parse::<i64>().unwrap(),
            "the file's version after migrating to {version}"
        );
        s.restart();
        assert!(
            s.pending_list(&e.plan).is_empty(),
            "pending imports after migrating to version {version}"
        );
        // The fingerprints went with them: both files are accepted again (19.1).
        let added = s.add_pending(&e.plan, &example_file(), "October.ofx", json!(e.checking));
        assert_eq!(
            added["sha256"],
            json!(sha256_hex(&example_file())),
            "after migrating to version {version}"
        );
        s.add_pending(&e.plan, &numbered_file(1), "one.ofx", Value::Null);
    }
}

#[test]
fn spec_19_6_migrating_to_version_3_and_back_keeps_everything_else() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let rich = build_rich_plan(&s, "Rich");
    let checking = id_of(&s.accounts(&rich)[0]);
    s.import_into(&rich, &example_file(), &checking);
    s.add_pending(&rich, &numbered_file(9), "rich.ofx", json!(checking));
    let (e, _pending) = build(&s);
    let before = s.everything(&months());
    s.kill();
    for name in ["Rich.sqlite", "Household.sqlite"] {
        let file = dir.file(name);
        migrate(&file, "3").assert_succeeded(&format!("migrate {name} to version 3"));
        assert_eq!(
            user_version(&file),
            3,
            "{name}'s version after migrating to 3"
        );
        migrate(&file, LATEST).assert_succeeded(&format!("migrate {name} back up"));
        assert_eq!(
            user_version(&file),
            4,
            "{name}'s version after migrating back up"
        );
        let dumped = dump(&file);
        migrate(&file, LATEST).assert_succeeded(&format!("migrate {name} to its own version"));
        assert_eq!(
            dump(&file),
            dumped,
            "{name} after migrating to its own version"
        );
    }
    s.restart();
    assert_same_data(
        &s.everything(&months()),
        &before,
        "everything but pending imports and fingerprints after migrating down and up",
    );
    assert!(s.pending_list(&rich).is_empty(), "Rich's pending imports");
    assert!(
        s.pending_list(&e.plan).is_empty(),
        "Household's pending imports"
    );
    assert_status(
        &s.pending_attempt(&rich, &numbered_file(9), "rich again.ofx", Value::Null),
        201,
        "a file that was pending in Rich, after migrating down and up",
    );
}

#[test]
fn spec_19_6_a_version_3_file_starts_at_version_4_with_no_pending_imports() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let (e, _pending) = build(&s);
    let before = s.plan_snapshot(&e.plan);
    s.kill();
    let file = dir.file("Household.sqlite");
    migrate(&file, "3").assert_succeeded("migrate to version 3");
    s.restart();
    assert_eq!(user_version(&file), 4, "the file's version after starting");
    assert_eq!(
        s.plan_snapshot(&e.plan),
        before,
        "the plan after the upgrade"
    );
    assert!(s.pending_list(&e.plan).is_empty());
}

#[test]
fn spec_19_1_received_is_kept_across_a_restart_on_a_later_day() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let e = ExamplePlan::new(&s);
    let first = id_of(&s.add_pending(&e.plan, &numbered_file(1), "a.ofx", json!(e.checking)));
    s.restart_on("2026-11-20");
    let listed = s.pending_list(&e.plan);
    assert_eq!(
        listed[0]["received"], "2026-11-05",
        "the date it was added, after a restart on a later day: {listed:?}"
    );
    let second = s.add_pending(&e.plan, &numbered_file(2), "b.ofx", json!(e.checking));
    assert_eq!(second["received"], "2026-11-20", "{second}");
    assert_eq!(
        s.pending_get(&e.plan, &first).json()["received"],
        "2026-11-05",
        "the first one's date, from its own request"
    );
}

#[test]
fn spec_19_2_the_list_is_in_the_order_added_whatever_the_received_dates() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let e = ExamplePlan::new(&s);
    let a = id_of(&s.add_pending(&e.plan, &numbered_file(1), "a.ofx", json!(e.checking)));
    // A restart on an earlier day, so the second import has an earlier received date.
    s.restart_on("2026-10-20");
    let b = id_of(&s.add_pending(&e.plan, &numbered_file(2), "b.ofx", json!(e.checking)));
    s.restart_on("2026-12-01");
    let c = id_of(&s.add_pending(&e.plan, &numbered_file(3), "c.ofx", json!(e.checking)));
    assert_eq!(
        ids_of(&s.pending_list(&e.plan)),
        vec![a, b, c],
        "the list after restarts on other days"
    );
}
