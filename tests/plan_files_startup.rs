//! SPEC 15.6 to 15.9: complete files between requests, files skipped at startup, schema
//! versions, and `mybudget-server migrate`.

use std::ffi::OsStr;
use std::fs;
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use mybudget_testsuite::*;

/// Asserts that the server wrote a line to stderr naming the file `name`, with more to it
/// than the file's path.
fn assert_reported(server: &Server, name: &str) {
    let found = server
        .process
        .wait_for_stderr(Duration::from_secs(5), |line| {
            line.contains(name)
                && line
                    .split_whitespace()
                    .filter(|word| !word.contains(name))
                    .flat_map(str::chars)
                    .filter(|c| c.is_alphabetic())
                    .count()
                    >= 3
        });
    assert!(
        found,
        "no line on stderr names {name} and why it was skipped; stderr: {:?}",
        server.process.stderr_lines()
    );
}

/// The bytes of each of `names` in `dir`.
fn contents(dir: &DataDir, names: &[&str]) -> Vec<Vec<u8>> {
    names.iter().map(|n| read_bytes(dir.file(n))).collect()
}

fn assert_unchanged(dir: &DataDir, names: &[&str], was: &[Vec<u8>], what: &str) {
    for (name, bytes) in names.iter().zip(was) {
        assert!(
            &read_bytes(dir.file(name)) == bytes,
            "{what}: {name} was changed"
        );
    }
}

// ---- 15.6 ----

#[test]
fn spec_15_6_nothing_is_left_beside_plan_files_between_requests() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let check = |what: &str| dir.assert_no_leftovers(what);
    check("after startup");
    let b = Budget::new(&s);
    check("after making a plan with accounts and categories");
    let t = s.create_transaction(&b.plan, &b.spend(-100));
    check("after POST a transaction");
    s.patch_transaction_ok(
        &b.plan,
        &id_of(&t),
        &json!({"memo": "edited", "amount": -150}),
    );
    check("after PATCH a transaction");
    s.create_transaction(&b.plan, &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -10, "payee_id": b.savings.payee}));
    check("after POST a transfer");
    s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-06", "amount": -3,
                "subtransactions": [{"amount": -1, "category_id": b.groceries}, {"amount": -2, "category_id": b.household}]}),
    );
    check("after POST a split");
    s.assign(&b.plan, "2026-10", &b.groceries, 5000);
    check("after assigning");
    assert_status(
        &s.delete_transaction(&b.plan, &id_of(&t)),
        204,
        "DELETE a transaction",
    );
    check("after DELETE a transaction");
    assert_error(
        &s.post(&b.path("/payees"), &json!({"name": ""})),
        400,
        "POST a payee with an empty name",
    );
    check("after a 400");
    let res = s.delete(&b.path(&format!(
        "/categories/{}?reassign_to={}",
        b.household, b.groceries
    )));
    assert_status(&res, 204, "DELETE Household reassigning to Groceries");
    check("after deleting a category");
    s.patch_ok(
        &format!("/plans/{}", b.plan),
        &json!({"name": "Home", "currency_code": "GBP"}),
    );
    check("after renaming the plan");
    let other = s.plan_id("Other");
    check("after POST /plans");
    assert_status(&s.delete(&format!("/plans/{other}")), 204, "DELETE a plan");
    check("after DELETE a plan");
    s.restart();
    s.list("/plans");
    check("after a restart");
}

#[test]
fn spec_15_6_a_plan_file_copied_between_requests_is_complete_on_its_own() {
    let dir = DataDir::new();
    let server = dir.start();
    let plan = build_rich_plan(&server, "Household");
    let check = |file: &str, what: &str| {
        let copy = DataDir::new();
        copy_file(dir.file(file), copy.file(file));
        assert!(
            integrity_ok(copy.file(file)),
            "{what}: a copy of {file} fails SQLite's integrity check"
        );
        let other = copy.start();
        assert_same_data(
            &other.everything(&rich_months()),
            &server.everything(&rich_months()),
            &format!("{what}: a copy of {file}"),
        );
    };
    check("Household.sqlite", "after building the plan");
    let checking = id_of(&server.accounts(&plan)[0]);
    let groups = server.groups(&plan);
    let category = id_of(&groups[1]["categories"][0]);
    let txn = server.create_transaction(
        &plan,
        &json!({"account_id": checking, "date": "2026-11-20", "amount": -4200, "category_id": category, "memo": "late"}),
    );
    check("Household.sqlite", "after POST a transaction");
    server.assign(&plan, "2026-12", &category, 999);
    check("Household.sqlite", "after assigning");
    server.patch_ok(&format!("/plans/{plan}"), &json!({"name": "Home"}));
    check("Home.sqlite", "after renaming the plan");
    assert_status(
        &server.delete_transaction(&plan, &id_of(&txn)),
        204,
        "DELETE the transaction",
    );
    check("Home.sqlite", "after DELETE a transaction");
}

#[test]
fn spec_15_6_nothing_is_left_beside_plan_files_after_a_kill_during_saves() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let b = Budget::new(&server);
    let other = server.plan_id("Other");
    // Each round kills the server at a different point while it saves changes to both
    // plans, starts it again, and checks the directory once the first requests are done.
    // The kill comes a varying few milliseconds after the round's first saves are
    // acknowledged, so it lands while saves go on however busy the machine is. (Kills
    // made later in longer rounds found a journal on disk no more often.)
    let saved = AtomicUsize::new(0);
    for round in 0..40u64 {
        let remote = server.remote();
        saved.store(0, Ordering::SeqCst);
        std::thread::scope(|scope| {
            let saved = &saved;
            for t in 0..3i64 {
                let (remote, b) = (&remote, &b);
                scope.spawn(move || {
                    for i in 0i64.. {
                        let body = match (t + i) % 3 {
                            0 => json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -(i + 1),
                                        "category_id": b.groceries, "memo": format!("round {round}, thread {t}, {i}")}),
                            1 => json!({"account_id": b.checking.id, "date": "2026-10-06", "amount": -(i + 1),
                                        "payee_id": b.savings.payee}),
                            _ => json!({"account_id": b.wallet.id, "date": "2026-10-07", "amount": -2 * (i + 1),
                                        "subtransactions": [{"amount": -(i + 1), "category_id": b.groceries},
                                                            {"amount": -(i + 1), "category_id": b.household}]}),
                        };
                        match remote.try_request("POST", &b.path("/transactions"), Some(&body)) {
                            Ok(res) => assert_eq!(res.status, 201, "POST {body}: {}", res.text()),
                            Err(_) => return,
                        }
                        saved.fetch_add(1, Ordering::SeqCst);
                    }
                });
            }
            let (remote, other) = (&remote, &other);
            scope.spawn(move || {
                for i in 0i64.. {
                    let body = json!({"currency_code": if i % 2 == 0 { "EUR" } else { "USD" }});
                    match remote.try_request("PATCH", &format!("/plans/{other}"), Some(&body)) {
                        Ok(res) => assert_eq!(res.status, 200, "PATCH {body}: {}", res.text()),
                        Err(_) => return,
                    }
                    saved.fetch_add(1, Ordering::SeqCst);
                }
            });
            // Bounded, so a server that stops answering still gets killed and the
            // threads' failures are reported.
            let deadline = Instant::now() + Duration::from_secs(10);
            while saved.load(Ordering::SeqCst) < 4 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            std::thread::sleep(Duration::from_millis(2 * (round % 10)));
            server.kill();
        });
        server.restart();
        assert_eq!(
            server.list("/plans").len(),
            2,
            "plans after kill {round} and a restart"
        );
        server.transactions(&b.plan);
        server.get_json(&format!("/plans/{other}"));
        dir.assert_no_leftovers(&format!(
            "after kill {round}, a restart and the first requests"
        ));
    }
}

#[test]
fn spec_15_6_a_plan_file_left_in_wal_mode_has_nothing_beside_it_once_served() {
    // Its file is a plan file the server can read, so the plan is served (15.5); between
    // requests nothing may be left beside it.
    let dir = DataDir::new();
    let mut s = dir.start();
    let household = build_rich_plan(&s, "Household");
    let before = s.everything(&rich_months());
    s.kill();
    set_wal_mode(dir.file("Household.sqlite"));
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "with Household.sqlite in WAL mode",
    );
    dir.assert_no_leftovers("after startup and reading everything");
    s.create_payee(&household, "Saved");
    s.patch_ok(
        &format!("/plans/{household}"),
        &json!({"currency_code": "GBP"}),
    );
    dir.assert_no_leftovers("after changes");
    let after = s.everything(&rich_months());
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &after,
        "after changes and a restart",
    );
    dir.assert_no_leftovers("after a restart");
}

// ---- 15.7 ----

#[test]
fn spec_15_7_files_that_are_not_plan_files_are_skipped_and_left_alone() {
    let dir = DataDir::new();
    let mut s = dir.start();
    build_rich_plan(&s, "Household");
    let spare = s.plan_id("Spare");
    s.add_account(&spare, "Checking", "checking", 1000);
    let household = id_of(&s.list("/plans")[0]);
    let before = s.plan_everything(&household, &rich_months());
    s.kill();
    zero_all_but_the_first_page(dir.file("Spare.sqlite"));
    fs::write(
        dir.file("Junk.sqlite"),
        b"this is not an SQLite database, only some text\n",
    )
    .unwrap();
    fs::write(dir.file("Empty.sqlite"), b"").unwrap();
    plant_sqlite(
        dir.file("Other.sqlite"),
        "CREATE TABLE notes (body TEXT); INSERT INTO notes VALUES ('not a plan');",
    );
    plant_sqlite(
        dir.file("Pretend.sqlite"),
        "CREATE TABLE notes (body TEXT); PRAGMA user_version = 1;",
    );
    let skipped = [
        "Spare.sqlite",
        "Junk.sqlite",
        "Empty.sqlite",
        "Other.sqlite",
        "Pretend.sqlite",
    ];
    let was = contents(&dir, &skipped);
    s.restart();
    assert_eq!(
        ids_of(&s.list("/plans")),
        vec![household.clone()],
        "plans served"
    );
    assert_same_data(
        &s.plan_everything(&household, &rich_months()),
        &before,
        "the plan served beside the skipped files",
    );
    for name in skipped {
        assert_reported(&s, name);
    }
    assert_unchanged(&dir, &skipped, &was, "after startup");
    assert_eq!(
        read_bytes(dir.file("Empty.sqlite")).len(),
        0,
        "Empty.sqlite was written to"
    );
    // Requests don't touch them either.
    s.plan_id("Another");
    assert_unchanged(&dir, &skipped, &was, "after POST /plans");
}

#[test]
fn spec_15_7_files_with_a_newer_schema_version_are_skipped_and_left_alone() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let household = build_rich_plan(&s, "Household");
    let before = s.plan_everything(&household, &rich_months());
    build_rich_plan(&s, "Future");
    s.plan_id("Far");
    s.kill();
    set_user_version(dir.file("Future.sqlite"), NEWER_VERSION);
    set_user_version(dir.file("Far.sqlite"), 1000);
    let skipped = ["Future.sqlite", "Far.sqlite"];
    let was = contents(&dir, &skipped);
    s.restart();
    assert_eq!(
        ids_of(&s.list("/plans")),
        vec![household.clone()],
        "plans served"
    );
    assert_same_data(
        &s.plan_everything(&household, &rich_months()),
        &before,
        "the plan with version 1",
    );
    for name in skipped {
        assert_reported(&s, name);
    }
    assert_unchanged(&dir, &skipped, &was, "after startup");
    assert_eq!(user_version(dir.file("Future.sqlite")), NEWER_VERSION);
}

#[test]
fn spec_15_7_every_copy_of_a_plan_is_skipped() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let household = build_rich_plan(&s, "Household");
    let garden = s.plan_id("Garden");
    s.add_account(&garden, "Checking", "checking", 2000);
    let household_before = s.plan_everything(&household, &rich_months());
    let garden_before = s.plan_everything(&garden, &rich_months());
    s.kill();
    copy_file(
        dir.file("Household.sqlite"),
        dir.file("Household copy.sqlite"),
    );
    copy_file(dir.file("Household.sqlite"), dir.file("Third.sqlite"));
    let copies = ["Household.sqlite", "Household copy.sqlite", "Third.sqlite"];
    let was = contents(&dir, &copies);
    s.restart();
    assert_eq!(
        ids_of(&s.list("/plans")),
        vec![garden.clone()],
        "plans served while Household is in three files"
    );
    assert_same_data(
        &s.plan_everything(&garden, &rich_months()),
        &garden_before,
        "Garden",
    );
    assert_error(
        &s.get(&format!("/plans/{household}")),
        404,
        "GET the plan that's in three files",
    );
    for name in copies {
        assert_reported(&s, name);
    }
    // Their names still count as taken.
    let again = s.plan_id("Household");
    let copy = s.plan_id("Household copy");
    assert_unchanged(
        &dir,
        &copies,
        &was,
        "after making plans with the same names",
    );
    dir.assert_files(
        &[
            "Household.sqlite",
            "Household copy.sqlite",
            "Third.sqlite",
            "Garden.sqlite",
            &suffixed("Household", &again),
            &suffixed("Household copy", &copy),
        ],
        "after making plans named like the skipped files",
    );
    // With the copies gone, the plan is served again.
    s.kill();
    fs::remove_file(dir.file("Household copy.sqlite")).unwrap();
    fs::remove_file(dir.file("Third.sqlite")).unwrap();
    s.restart();
    assert_eq!(
        ids_of(&s.list("/plans")),
        vec![household.clone(), garden, again, copy],
        "plans with the copies gone"
    );
    assert_same_data(
        &s.plan_everything(&household, &rich_months()),
        &household_before,
        "Household with its copies gone",
    );
}

/// Breaks the plan file at `path` so that the row holding the plan's `name` can still be
/// read but nothing else in the file can; if every table holds `name`, so that nothing past
/// its first page can be read.
fn break_past_the_plan_row(path: &Path, name: &str) {
    if break_tables_without(path, name) == 0 {
        zero_all_but_the_first_page(path);
    }
}

/// Gives the file at `path` mode 000 and checks it can't be read; returns its bytes.
fn lock(path: &Path) -> Vec<u8> {
    let bytes = read_bytes(path);
    chmod(path, 0o000);
    assert!(
        fs::read(path).is_err(),
        "test premise: {} can still be read with mode 000 (running as root?)",
        path.display()
    );
    bytes
}

/// Gives the file at `path` back mode 644 and checks it still holds `bytes`.
fn unlock(path: &Path, bytes: &[u8]) {
    chmod(path, 0o644);
    assert!(
        read_bytes(path) == bytes,
        "{} was changed while it couldn't be read",
        path.display()
    );
}

#[test]
fn spec_15_7_copies_skipped_for_another_reason_do_not_hide_the_plan() {
    // Only files the server could otherwise use count as holding a plan, so copies that are
    // newer than the server knows, can't be read, or can be read only up to the plan's own
    // row never cause the original to be skipped.
    let dir = DataDir::new();
    let mut s = dir.start();
    let household = build_rich_plan(&s, "Household");
    let garden = s.plan_id("Garden");
    s.add_account(&garden, "Checking", "checking", 2000);
    let before = s.everything(&rich_months());
    s.kill();
    let original = dir.file("Household.sqlite");
    let copies = [
        "Newer.sqlite",
        "Far newer.sqlite",
        "Broken.sqlite",
        "Wrecked.sqlite",
        "Locked.sqlite",
    ];
    for name in copies {
        copy_file(&original, dir.file(name));
    }
    set_user_version(dir.file("Newer.sqlite"), NEWER_VERSION);
    set_user_version(dir.file("Far newer.sqlite"), 1000);
    break_past_the_plan_row(&dir.file("Broken.sqlite"), "Household");
    zero_all_but_the_first_page(dir.file("Wrecked.sqlite"));
    let readable = &copies[..4];
    let was = contents(&dir, readable);
    let locked = lock(&dir.file("Locked.sqlite"));
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "beside copies of Household.sqlite skipped for other reasons",
    );
    for name in copies {
        assert_reported(&s, name);
    }
    assert_unchanged(&dir, readable, &was, "after startup");
    // Changes to the plan are saved in its own file and kept; the copies are left alone.
    s.create_payee(&household, "Saved");
    s.patch_ok(
        &format!("/plans/{household}"),
        &json!({"currency_code": "GBP"}),
    );
    let after = s.everything(&rich_months());
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &after,
        "after changing Household and a restart",
    );
    assert_unchanged(
        &dir,
        readable,
        &was,
        "after changing Household and a restart",
    );
    s.kill();
    unlock(&dir.file("Locked.sqlite"), &locked);
}

#[test]
fn spec_15_7_a_copy_is_served_when_its_original_is_skipped_for_another_reason() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let household = build_rich_plan(&s, "Household");
    let garden = build_rich_plan(&s, "Garden");
    let cottage = build_rich_plan(&s, "Cottage");
    let before = s.everything(&rich_months());
    s.kill();
    for name in ["Household", "Garden", "Cottage"] {
        copy_file(
            dir.file(&format!("{name}.sqlite")),
            dir.file(&format!("{name} copy.sqlite")),
        );
    }
    // Each original is skipped for a different reason; each copy is the only file the
    // server can use that holds its plan.
    set_user_version(dir.file("Household.sqlite"), NEWER_VERSION);
    break_past_the_plan_row(&dir.file("Cottage.sqlite"), "Cottage");
    let readable = ["Household.sqlite", "Cottage.sqlite"];
    let was = contents(&dir, &readable);
    let locked = lock(&dir.file("Garden.sqlite"));
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "each plan served from its copy",
    );
    for name in ["Household.sqlite", "Garden.sqlite", "Cottage.sqlite"] {
        assert_reported(&s, name);
    }
    assert_unchanged(&dir, &readable, &was, "after startup");
    // Changes are saved in the copies, and kept; the originals are left alone.
    for plan in [&household, &garden, &cottage] {
        s.create_payee(plan, "Saved in the copy");
        s.patch_ok(&format!("/plans/{plan}"), &json!({"currency_code": "JPY"}));
    }
    let after = s.everything(&rich_months());
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &after,
        "after changing each plan and a restart",
    );
    assert_unchanged(
        &dir,
        &readable,
        &was,
        "after changing each plan and a restart",
    );
    s.kill();
    unlock(&dir.file("Garden.sqlite"), &locked);
}

#[test]
fn spec_15_7_a_read_only_copy_in_wal_mode_hides_the_plan_only_if_usable_alone() {
    // Whether the server can use a read-only plan file in WAL mode is up to it: started on a
    // directory holding only such a copy, it shows whether it can. Beside the original, the
    // copy then makes both files be skipped if the server could use it, and neither if it
    // couldn't, since only files the server could otherwise use count as holding a plan.
    let dir = DataDir::new();
    let mut s = dir.start();
    let household = build_rich_plan(&s, "Household");
    let garden = s.plan_id("Garden");
    s.add_account(&garden, "Checking", "checking", 2000);
    let before = s.everything(&rich_months());
    s.kill();
    let copy = dir.file("Copy.sqlite");
    copy_file(dir.file("Household.sqlite"), &copy);
    set_wal_mode(&copy);
    let was = read_bytes(&copy);
    chmod(&copy, 0o444);

    let alone = DataDir::new();
    copy_file(&copy, alone.file("Copy.sqlite"));
    chmod(alone.file("Copy.sqlite"), 0o444);
    let solo = alone.start();
    let served_alone = ids_of(&solo.list("/plans"));
    let solo_stderr = solo.process.stderr_lines();
    drop(solo);
    let usable = served_alone == [household.clone()];

    s.restart();
    let served = ids_of(&s.list("/plans"));
    let what = format!(
        "with Copy.sqlite beside Household.sqlite, the server served {served:?} (stderr {:?}); \
         started on Copy.sqlite alone, it served {served_alone:?} (stderr {solo_stderr:?})",
        s.process.stderr_lines()
    );
    if usable {
        assert_eq!(served, vec![garden], "plans served {what}");
        assert_reported(&s, "Household.sqlite");
    } else {
        assert_same_data(&s.everything(&rich_months()), &before, &what);
    }
    assert_reported(&s, "Copy.sqlite");
    assert!(read_bytes(&copy) == was, "Copy.sqlite was changed");
}

#[test]
fn spec_15_7_copies_in_wal_mode_are_skipped_and_left_alone() {
    // A plan file in WAL mode records that in its header, so a server that readied the
    // copies for use before finding they hold the same plan would change them.
    let dir = DataDir::new();
    let mut s = dir.start();
    let household = build_rich_plan(&s, "Household");
    let garden = s.plan_id("Garden");
    s.add_account(&garden, "Checking", "checking", 2000);
    let garden_before = s.plan_everything(&garden, &rich_months());
    s.kill();
    copy_file(dir.file("Household.sqlite"), dir.file("Copy.sqlite"));
    let copies = ["Household.sqlite", "Copy.sqlite"];
    for name in copies {
        set_wal_mode(dir.file(name));
    }
    let was = contents(&dir, &copies);
    s.restart();
    assert_eq!(
        ids_of(&s.list("/plans")),
        vec![garden.clone()],
        "plans served while Household is in two files in WAL mode"
    );
    assert_same_data(
        &s.plan_everything(&garden, &rich_months()),
        &garden_before,
        "Garden",
    );
    assert_error(
        &s.get(&format!("/plans/{household}")),
        404,
        "GET the plan that's in two files",
    );
    for name in copies {
        assert_reported(&s, name);
    }
    assert_unchanged(&dir, &copies, &was, "after startup");
    s.plan_id("Another");
    assert_unchanged(&dir, &copies, &was, "after POST /plans");
}

#[test]
fn spec_15_7_usable_copies_are_skipped_beside_unusable_ones() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let household = build_rich_plan(&s, "Household");
    let garden = s.plan_id("Garden");
    s.add_account(&garden, "Checking", "checking", 2000);
    let household_before = s.plan_everything(&household, &rich_months());
    let garden_before = s.plan_everything(&garden, &rich_months());
    s.kill();
    for name in ["Copy.sqlite", "Newer.sqlite", "Broken.sqlite"] {
        copy_file(dir.file("Household.sqlite"), dir.file(name));
    }
    set_user_version(dir.file("Newer.sqlite"), NEWER_VERSION);
    break_past_the_plan_row(&dir.file("Broken.sqlite"), "Household");
    let files = [
        "Household.sqlite",
        "Copy.sqlite",
        "Newer.sqlite",
        "Broken.sqlite",
    ];
    let was = contents(&dir, &files);
    s.restart();
    // Household.sqlite and Copy.sqlite are both usable and hold the same plan.
    assert_eq!(
        ids_of(&s.list("/plans")),
        vec![garden.clone()],
        "plans served while Household is in two usable files and two unusable ones"
    );
    assert_same_data(
        &s.plan_everything(&garden, &rich_months()),
        &garden_before,
        "Garden",
    );
    assert_error(
        &s.get(&format!("/plans/{household}")),
        404,
        "GET the plan that's in two usable files",
    );
    for name in files {
        assert_reported(&s, name);
    }
    assert_unchanged(&dir, &files, &was, "after startup");
    // With the usable copy gone, the original is served, and the unusable copies are
    // still skipped.
    s.kill();
    fs::remove_file(dir.file("Copy.sqlite")).unwrap();
    s.restart();
    assert_eq!(
        ids_of(&s.list("/plans")),
        vec![household.clone(), garden],
        "plans with the usable copy gone"
    );
    assert_same_data(
        &s.plan_everything(&household, &rich_months()),
        &household_before,
        "Household with the usable copy gone",
    );
    for name in ["Newer.sqlite", "Broken.sqlite"] {
        assert_reported(&s, name);
    }
    assert_unchanged(&dir, &files[2..], &was[2..], "after the second startup");
}

#[test]
fn spec_15_7_a_skipped_files_name_still_counts_as_taken() {
    let dir = DataDir::new();
    let mut s = dir.start();
    s.plan_id("Garden");
    s.kill();
    set_user_version(dir.file("Garden.sqlite"), NEWER_VERSION);
    fs::write(dir.file("Household.sqlite"), b"junk").unwrap();
    let skipped = ["Garden.sqlite", "Household.sqlite"];
    let was = contents(&dir, &skipped);
    s.restart();
    let household = s.plan_id("Household");
    let garden = s.plan_id("Garden");
    let other = s.plan_id("Other");
    s.patch_ok(&format!("/plans/{other}"), &json!({"name": "Household"}));
    let mut expected = vec![
        "Garden.sqlite".to_owned(),
        "Household.sqlite".to_owned(),
        suffixed("Household", &household),
        suffixed("Garden", &garden),
        suffixed("Household", &other),
    ];
    let refs: Vec<&str> = expected.iter().map(String::as_str).collect();
    dir.assert_files(&refs, "after making plans named like the skipped files");
    // A name the file system treats as the same one is taken too.
    s.patch_ok(&format!("/plans/{other}"), &json!({"name": "household"}));
    expected.pop();
    expected.push(if same_file_name("Household.sqlite", "household.sqlite") {
        suffixed("household", &other)
    } else {
        "household.sqlite".to_owned()
    });
    let refs: Vec<&str> = expected.iter().map(String::as_str).collect();
    dir.assert_files(&refs, "after renaming the last plan to household");
    assert_unchanged(&dir, &skipped, &was, "after the renames");
}

// ---- 15.8 ----

#[test]
fn spec_15_8_plan_files_record_the_latest_schema_version() {
    // Version 3 (18.8) holds assignments and targets, which every plan can have, so every
    // plan file the server writes is at version 3.
    let dir = DataDir::new();
    let mut s = dir.start();
    let empty = s.plan_id("Empty");
    assert_eq!(
        user_version(dir.file("Empty.sqlite")),
        LATEST_VERSION,
        "a new plan's file"
    );
    build_rich_plan(&s, "Household");
    assert_eq!(
        user_version(dir.file("Household.sqlite")),
        LATEST_VERSION,
        "a plan's file after many changes"
    );
    s.patch_ok(&format!("/plans/{empty}"), &json!({"name": "Bare"}));
    assert_eq!(
        user_version(dir.file("Bare.sqlite")),
        LATEST_VERSION,
        "a renamed plan's file"
    );
    s.restart();
    s.list("/plans");
    for name in ["Bare.sqlite", "Household.sqlite"] {
        assert_eq!(
            user_version(dir.file(name)),
            LATEST_VERSION,
            "{name} after a restart"
        );
    }
}

#[test]
fn spec_15_8_a_file_whose_user_version_is_below_1_is_not_a_plan_file() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let household = build_rich_plan(&s, "Household");
    let before = s.plan_everything(&household, &rich_months());
    build_rich_plan(&s, "Zero");
    s.plan_id("Minus");
    s.plan_id("Lowest");
    s.kill();
    // Files the server made, then given versions below 1, and a database with nothing in
    // it, which SQLite gives version 0.
    for (name, version) in [
        ("Zero.sqlite", 0),
        ("Minus.sqlite", -1),
        ("Lowest.sqlite", i32::MIN as i64),
    ] {
        set_user_version(dir.file(name), version);
        assert_eq!(
            user_version(dir.file(name)),
            version,
            "test premise: {name}'s user_version"
        );
    }
    plant_sqlite(dir.file("Blank.sqlite"), BLANK_DATABASE);
    let skipped = [
        "Zero.sqlite",
        "Minus.sqlite",
        "Lowest.sqlite",
        "Blank.sqlite",
    ];
    let was = contents(&dir, &skipped);
    s.restart();
    assert_eq!(
        ids_of(&s.list("/plans")),
        vec![household.clone()],
        "plans served"
    );
    assert_same_data(
        &s.plan_everything(&household, &rich_months()),
        &before,
        "the plan served beside the skipped files",
    );
    for name in skipped {
        assert_reported(&s, name);
    }
    assert_unchanged(&dir, &skipped, &was, "after startup");
    // Requests don't touch them either.
    s.plan_id("Another");
    s.plan_id("Zero");
    assert_unchanged(&dir, &skipped, &was, "after POST /plans");
}

#[test]
fn spec_15_8_a_copy_whose_user_version_is_below_1_does_not_hide_the_plan() {
    // A file with user_version below 1 isn't a plan file, so it doesn't hold the plan, and
    // the plan isn't in two files (15.7).
    let dir = DataDir::new();
    let mut s = dir.start();
    build_rich_plan(&s, "Household");
    let before = s.everything(&rich_months());
    s.kill();
    let copies = ["Old copy.sqlite", "Older copy.sqlite"];
    for (name, version) in copies.iter().zip([0, -3]) {
        copy_file(dir.file("Household.sqlite"), dir.file(name));
        set_user_version(dir.file(name), version);
    }
    let was = contents(&dir, &copies);
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "beside copies of Household.sqlite with user_version below 1",
    );
    for name in copies {
        assert_reported(&s, name);
    }
    assert_unchanged(&dir, &copies, &was, "after startup");
}

// ---- 15.9 ----

/// A data directory with `build_rich_plan`'s Household and Garden, the server killed.
fn two_plans() -> (DataDir, Server, Value) {
    let dir = DataDir::new();
    let mut s = dir.start();
    build_rich_plan(&s, "Household");
    build_rich_plan(&s, "Garden");
    let before = s.everything(&rich_months());
    s.kill();
    (dir, s, before)
}

#[test]
fn spec_15_9_example_migrating_a_file_to_its_own_version_changes_nothing() {
    let (dir, mut s, before) = two_plans();
    let household = dir.file("Household.sqlite");
    let dumps = [dump(&household), dump(dir.file("Garden.sqlite"))];
    let finished = migrate(&household, LATEST);
    finished.assert_succeeded("migrate Household.sqlite to its own version");
    assert!(
        !finished.printed_listening(),
        "migrate printed {:?}",
        finished.stdout
    );
    // A relative path, from the working directory.
    let finished = Launch::new()
        .current_dir(dir.path())
        .args(["migrate", "Garden.sqlite", LATEST])
        .run_unless_listening(EXIT_TIMEOUT);
    finished
        .assert_succeeded("migrate Garden.sqlite to its own version, run in the data directory");
    assert_eq!(dump(&household), dumps[0], "Household.sqlite changed");
    assert_eq!(
        dump(dir.file("Garden.sqlite")),
        dumps[1],
        "Garden.sqlite changed"
    );
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "after migrating to the latest version",
    );
}

#[test]
fn spec_15_9_migrate_neither_listens_nor_reads_mybudget_data() {
    let (dir, mut s, before) = two_plans();
    let file = dir.file("Household.sqlite");
    let was = dump(&file);
    let busy = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = busy.local_addr().unwrap().to_string();
    let missing = dir.scratch().join("never/made");
    let args = [OsStr::new("migrate"), file.as_os_str(), OsStr::new(LATEST)];
    let finished = Launch::new()
        .data(&missing)
        .addr(&addr)
        .args(args)
        .run_unless_listening(EXIT_TIMEOUT);
    finished.assert_succeeded("migrate with MYBUDGET_DATA missing and MYBUDGET_ADDR taken");
    assert!(
        !finished.printed_listening(),
        "migrate printed {:?}",
        finished.stdout
    );
    assert!(
        !missing.exists(),
        "migrate made the directory MYBUDGET_DATA names"
    );
    let plain = dir.scratch().join("plain-file");
    fs::write(&plain, b"not a directory").unwrap();
    let finished = Launch::new()
        .data(&plain)
        .args(args)
        .run_unless_listening(EXIT_TIMEOUT);
    finished.assert_succeeded("migrate with MYBUDGET_DATA naming a file");
    assert_eq!(read_bytes(&plain), b"not a directory");
    drop(busy);
    assert_eq!(dump(&file), was, "the plan file changed");
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "after the migrations",
    );
}

#[test]
fn spec_15_9_migrate_rejects_versions_it_does_not_have() {
    let (dir, mut s, before) = two_plans();
    let file = dir.file("Household.sqlite");
    let was = read_bytes(&file);
    for version in [
        "0",
        "5",
        "-1",
        "abc",
        "1.0",
        "",
        "1x",
        "0x1",
        "99999999999999999999",
        "1e0",
    ] {
        let finished = migrate(&file, version);
        finished.assert_failed(&format!("migrate Household.sqlite {version:?}"));
        assert!(
            read_bytes(&file) == was,
            "migrate to {version:?} changed the file"
        );
    }
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "after the refused migrations",
    );
}

#[test]
fn spec_15_9_migrate_refuses_a_version_with_a_sign_or_a_leading_zero() {
    let (dir, mut s, before) = two_plans();
    let file = dir.file("Household.sqlite");
    let was = read_bytes(&file);
    // 4 is the latest version, so these name real versions, written in a form 15.9 refuses.
    for version in ["+1", "+4", "01", "04", "001", "+0"] {
        let finished = migrate(&file, version);
        finished.assert_failed(&format!("migrate Household.sqlite {version:?}"));
        assert!(
            read_bytes(&file) == was,
            "migrate to {version:?} changed the file"
        );
    }
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "after the refused migrations",
    );
}

#[test]
fn spec_15_9_migrate_rejects_files_that_are_not_plan_files() {
    let scratch = Scratch::new();
    let junk = scratch.join("Junk.sqlite");
    fs::write(&junk, b"this is not an SQLite database").unwrap();
    let empty = scratch.join("Empty.sqlite");
    fs::write(&empty, b"").unwrap();
    let other = scratch.join("Other.sqlite");
    plant_sqlite(
        &other,
        "CREATE TABLE notes (body TEXT); INSERT INTO notes VALUES ('not a plan');",
    );
    let pretend = scratch.join("Pretend.sqlite");
    plant_sqlite(
        &pretend,
        "CREATE TABLE notes (body TEXT); PRAGMA user_version = 1;",
    );
    for file in [&junk, &empty, &other, &pretend] {
        let was = read_bytes(file);
        let finished = migrate(file, "1");
        finished.assert_failed(&format!("migrate {} 1", file.display()));
        assert!(
            read_bytes(file) == was,
            "migrate changed {}",
            file.display()
        );
    }
    let missing = scratch.join("Missing.sqlite");
    migrate(&missing, "1").assert_failed("migrate a file that doesn't exist");
    assert!(!missing.exists(), "migrate made a file that didn't exist");
    let folder = scratch.join("Folder.sqlite");
    fs::create_dir(&folder).unwrap();
    migrate(&folder, "1").assert_failed("migrate a directory");
    assert!(
        folder.is_dir() && list_names(&folder).is_empty(),
        "migrate changed the directory"
    );
}

#[test]
fn spec_15_9_migrate_rejects_files_whose_user_version_is_below_1() {
    let dir = DataDir::new();
    let mut s = dir.start();
    build_rich_plan(&s, "Household");
    s.kill();
    let scratch = dir.scratch();
    let mut files = Vec::new();
    for (name, version) in [
        ("Zero.sqlite", 0),
        ("Minus.sqlite", -1),
        ("Lowest.sqlite", i32::MIN as i64),
    ] {
        let file = scratch.join(name);
        copy_file(dir.file("Household.sqlite"), &file);
        set_user_version(&file, version);
        files.push(file);
    }
    let blank = scratch.join("Blank.sqlite");
    plant_sqlite(&blank, BLANK_DATABASE);
    files.push(blank);
    for file in &files {
        let was = read_bytes(file);
        migrate(file, "1").assert_failed(&format!("migrate {} 1", file.display()));
        assert!(
            read_bytes(file) == was,
            "migrate changed {}",
            file.display()
        );
    }
}

#[test]
fn spec_15_9_migrate_rejects_files_newer_than_it_knows() {
    let (dir, _s, _) = two_plans();
    for (name, version) in [("Household.sqlite", NEWER_VERSION), ("Garden.sqlite", 1000)] {
        let file = dir.file(name);
        set_user_version(&file, version);
        let was = read_bytes(&file);
        migrate(&file, "1").assert_failed(&format!("migrate a file with version {version} to 1"));
        assert!(read_bytes(&file) == was, "migrate changed {name}");
    }
}
