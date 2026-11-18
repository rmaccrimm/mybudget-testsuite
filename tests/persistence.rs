//! SPEC 15.1 (the data directory) and 15.5 (serving what was saved, through kills).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use mybudget_testsuite::*;

/// Runs `f`, then kills the server with `SIGKILL` and starts it again on the same data.
fn then_restart<T>(server: &mut Server, f: impl FnOnce(&Server) -> T) -> T {
    let out = f(server);
    server.restart();
    out
}

/// Starts `launch`, which should refuse to run, and asserts that it exits with a non-zero
/// status and a message on stderr, without printing 1.3's line.
fn assert_refuses(launch: Launch, what: &str) {
    let finished = launch.run_unless_listening(EXIT_TIMEOUT);
    assert!(
        !finished.printed_listening(),
        "{what}: the server printed {:?}",
        finished.stdout
    );
    finished.assert_failed(what);
}

/// Makes `dir` read-only (or `mode`) and checks that the test itself can no longer create
/// files in it, which is the premise of the test.
fn take_away_write(dir: &std::path::Path, mode: u32) {
    chmod(dir, mode);
    let probe = dir.join("probe");
    if fs::write(&probe, b"x").is_ok() {
        let _ = fs::remove_file(&probe);
        chmod(dir, 0o755);
        panic!(
            "test premise: files can still be created in a directory with mode {mode:o} (running as root?)"
        );
    }
}

// ---- 15.1 ----

#[test]
fn spec_15_1_creates_the_directory_and_its_missing_parents() {
    let scratch = Scratch::new();
    let dir = scratch.join("a/b/c/data");
    let mut server = Launch::new().data(&dir).start();
    assert!(dir.is_dir(), "{} wasn't created", dir.display());
    let plan = server.plan_id("Household");
    let sqlite: Vec<String> = list_names(&dir)
        .into_iter()
        .filter(|n| n.ends_with(".sqlite"))
        .collect();
    assert_eq!(
        sqlite,
        vec!["Household.sqlite"],
        "the plan's file isn't in the new directory"
    );
    server.restart();
    assert_eq!(
        ids_of(&server.list("/plans")),
        vec![plan],
        "plans after a restart"
    );
}

#[test]
fn spec_15_1_a_relative_path_is_taken_from_the_working_directory() {
    let scratch = Scratch::new();
    let mut server = Launch::new()
        .current_dir(scratch.path())
        .data("rel/data")
        .start();
    let plan = server.plan_id("Household");
    let dir = scratch.join("rel/data");
    assert!(
        dir.join("Household.sqlite").is_file(),
        "no {}; the working directory holds {:?}",
        dir.join("Household.sqlite").display(),
        list_names(scratch.path())
    );
    server.restart();
    assert_eq!(
        ids_of(&server.list("/plans")),
        vec![plan],
        "plans after a restart"
    );

    // An existing directory named by a relative path with `.` and `..` in it.
    let other = Scratch::new();
    fs::create_dir(other.join("x")).unwrap();
    let mut server = Launch::new()
        .current_dir(other.path())
        .data("./x/../kept")
        .start();
    let plan = server.plan_id("Garden");
    assert!(
        other.join("kept/Garden.sqlite").is_file(),
        "the working directory holds {:?}",
        list_names(other.path())
    );
    server.restart();
    assert_eq!(
        ids_of(&server.list("/plans")),
        vec![plan],
        "plans after a restart"
    );
}

#[test]
fn spec_15_1_a_symbolic_link_to_a_directory_names_that_directory() {
    let scratch = Scratch::new();
    let real = scratch.join("real");
    fs::create_dir(&real).unwrap();
    let link = scratch.join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let mut server = Launch::new().data(&link).start();
    let plan = server.plan_id("Household");
    assert!(
        real.join("Household.sqlite").is_file(),
        "the linked directory holds {:?}",
        list_names(&real)
    );
    server.restart();
    assert_eq!(
        ids_of(&server.list("/plans")),
        vec![plan],
        "plans after a restart"
    );
}

#[test]
fn spec_15_1_set_but_empty_keeps_data_only_in_memory() {
    for value in [Some(""), None] {
        let what = if value.is_some() {
            "MYBUDGET_DATA empty"
        } else {
            "MYBUDGET_DATA unset"
        };
        let scratch = Scratch::new();
        let launch = Launch::new().current_dir(scratch.path());
        let launch = match value {
            Some(v) => launch.data(v),
            None => launch,
        };
        let mut server = launch.start();
        let b = Budget::new(&server);
        server.create_transaction(&b.plan, &b.spend(-1000));
        assert_eq!(
            list_names(scratch.path()),
            Vec::<String>::new(),
            "{what}: files were written in the working directory"
        );
        server.restart();
        assert_eq!(
            server.list("/plans"),
            Vec::<Value>::new(),
            "{what}: plans were kept across a restart"
        );
    }
}

#[test]
fn spec_15_1_a_path_that_is_not_a_directory_stops_the_server() {
    let scratch = Scratch::new();
    let file = scratch.join("plain-file");
    fs::write(&file, b"not a directory").unwrap();
    assert_refuses(Launch::new().data(&file), "MYBUDGET_DATA names a file");
    assert_refuses(
        Launch::new().data(file.join("data")),
        "MYBUDGET_DATA is under a file",
    );
    assert_refuses(
        Launch::new().data(file.join("a/b")),
        "MYBUDGET_DATA is two levels under a file",
    );
    assert_eq!(
        read_bytes(&file),
        b"not a directory",
        "the file was changed"
    );
}

#[test]
fn spec_15_1_a_directory_it_cannot_write_in_stops_the_server() {
    for mode in [0o555, 0o000] {
        let dir = DataDir::new();
        take_away_write(dir.path(), mode);
        assert_refuses(dir.launch(), &format!("data directory with mode {mode:o}"));
        chmod(dir.path(), 0o755);
        assert_eq!(
            dir.names(),
            Vec::<String>::new(),
            "mode {mode:o}: files appeared"
        );
    }

    // The same with a plan file in it.
    let dir = DataDir::new();
    let mut server = dir.start();
    server.plan_id("Household");
    server.kill();
    let bytes = read_bytes(dir.file("Household.sqlite"));
    take_away_write(dir.path(), 0o555);
    assert_refuses(dir.launch(), "read-only data directory holding a plan file");
    chmod(dir.path(), 0o755);
    assert_eq!(
        read_bytes(dir.file("Household.sqlite")),
        bytes,
        "the plan file was changed"
    );

    // A missing directory whose parent can't be written in can't be created.
    let scratch = Scratch::new();
    fs::create_dir(scratch.join("locked")).unwrap();
    take_away_write(&scratch.join("locked"), 0o555);
    assert_refuses(
        Launch::new().data(scratch.join("locked/data")),
        "data directory that can't be created",
    );
    chmod(scratch.join("locked"), 0o755);
}

// ---- 15.5 ----

#[test]
fn spec_15_5_example_a_plan_is_served_again_after_a_kill() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let res = server.post("/plans", &json!({"name": "Household"}));
    assert_status(&res, 201, "POST /plans");
    let plan = res.json();
    assert_eq!(
        dir.sqlite_names(),
        vec!["Household.sqlite"],
        "the data directory holds {:?}",
        dir.names()
    );
    server.restart();
    let res = server.get("/plans");
    assert_status(&res, 200, "GET /plans after the restart");
    assert_matches(
        &res.json(),
        &json!([{"id": plan["id"], "name": "Household", "currency_code": "USD"}]),
        "GET /plans after the restart",
    );
}

#[test]
fn spec_15_5_every_kind_of_data_is_served_again_after_a_kill() {
    let dir = DataDir::new();
    let mut server = dir.start();
    build_rich_plan(&server, "Household");
    build_rich_plan(&server, "Garden");
    server.plan_id("Empty");
    let before = server.everything(&rich_months());
    server.restart();
    assert_same_data(
        &server.everything(&rich_months()),
        &before,
        "after a restart",
    );
    server.restart();
    assert_same_data(
        &server.everything(&rich_months()),
        &before,
        "after a second restart",
    );
}

#[test]
fn spec_15_5_extreme_and_unusual_values_survive_a_kill() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let max = 1_000_000_000_000i64;
    // Text SQL might mangle: quotes, a NUL, an SQL comment, a decomposed é, emoji, a BOM.
    let odd = "a\u{0}b 'it''s' \"q\" ); DROP TABLE plans; -- Cafe\u{301} 😀 \u{feff}\\n %s ?1 :x";
    let plan = s.create_plan(&json!({"name": odd, "currency_code": "XYZ"}));
    let plan = id_of(&plan);
    let p = |rest: &str| format!("/plans/{plan}{rest}");
    let long_name = format!("{}😀", "n".repeat(99));
    let long_payee = format!("{}é", "p".repeat(199));
    let long_memo = "😀".repeat(500);
    let note = "line 1\nline 2\ttab\r\n\u{0}end";
    let checking = s.create_account(
        &plan,
        &json!({"name": long_name, "type": "checking", "starting_balance": -max,
                                                   "starting_date": "1900-01-01", "note": note}),
    );
    let checking = Acct::from(&checking);
    let wallet = Acct::from(&s.create_account(
        &plan,
        &json!({"name": odd, "type": "cash", "starting_balance": max,
                                                            "starting_date": "2999-12-31"}),
    ));
    let group = id_of(&s.create_group(&plan, &long_name));
    let category = id_of(&s.create(
        &p("/categories"),
        &json!({"group_id": group, "name": odd, "note": long_memo}),
    ));
    s.create_payee(&plan, &long_payee);
    s.create_payee(&plan, odd);
    for (i, (flag, cleared)) in [
        ("red", "uncleared"),
        ("orange", "cleared"),
        ("yellow", "reconciled"),
        ("green", "uncleared"),
        ("blue", "cleared"),
        ("purple", "reconciled"),
    ]
    .iter()
    .enumerate()
    {
        s.create_transaction(&plan, &json!({"account_id": checking.id, "date": "2999-12-31", "amount": if i == 0 { max } else { -(i as i64) },
                                            "payee_name": long_payee, "category_id": category, "memo": long_memo,
                                            "flag_color": flag, "cleared": cleared, "approved": i % 2 == 0}));
    }
    s.create_transaction(
        &plan,
        &json!({"account_id": wallet.id, "date": "1900-01-01", "amount": -max, "payee_name": odd,
                                        "category_id": "ready_to_assign", "memo": odd}),
    );
    s.create_transaction(&plan, &json!({"account_id": wallet.id, "date": "1900-01-01", "amount": 0, "category_id": category}));
    s.create_transaction(&plan, &json!({"account_id": checking.id, "date": "2000-02-29", "amount": -max, "payee_id": wallet.payee,
                                        "memo": note}));
    s.assign(&plan, "1900-01", &category, max);
    s.assign(&plan, "2999-12", &category, -max);
    s.assign(&plan, "2000-02", &category, -1);
    let months: Vec<String> = [
        "1900-01", "1900-02", "2000-02", "2000-03", "2026-10", "2999-11", "2999-12",
    ]
    .map(String::from)
    .to_vec();
    let before = s.everything(&months);
    assert_eq!(
        before["plans"][0]["name"], odd,
        "the plan's name before the restart"
    );
    s.restart();
    assert_same_data(&s.everything(&months), &before, "after a restart");
}

#[test]
fn spec_15_5_section_11s_example_holds_with_a_kill_after_every_change() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let plan = then_restart(&mut s, |s| s.plan_id("Household"));
    let checking = then_restart(&mut s, |s| {
        id_of(&s.create_account(
            &plan,
            &json!({"name": "Checking", "type": "checking", "starting_balance": 3000000, "starting_date": "2026-10-01"}),
        ))
    });
    let group = then_restart(&mut s, |s| id_of(&s.create_group(&plan, "Everyday")));
    let groceries = then_restart(&mut s, |s| {
        id_of(&s.create_category(&plan, &group, "Groceries"))
    });
    let rent = then_restart(&mut s, |s| id_of(&s.create_category(&plan, &group, "Rent")));
    let dining = then_restart(&mut s, |s| {
        id_of(&s.create_category(&plan, &group, "Dining"))
    });
    for (month, category, amount) in [
        ("2026-10", &groceries, 400000),
        ("2026-10", &rent, 1200000),
        ("2026-10", &dining, 50000),
        ("2026-11", &rent, 1200000),
    ] {
        then_restart(&mut s, |s| s.assign(&plan, month, category, amount));
    }
    for (date, amount, category) in [
        ("2026-10-04", -120000, &groceries),
        ("2026-10-11", -80000, &dining),
    ] {
        then_restart(&mut s, |s| {
            s.create_transaction(&plan, &json!({"account_id": checking, "date": date, "amount": amount, "category_id": category}))
        });
    }
    assert_matches(
        &s.month(&plan, "2026-10"),
        &json!({"month": "2026-10", "income": 3000000, "cash_advances": 0, "assigned": 1650000,
                "activity": -200000, "cash_overspending_last_month": 0, "left_over_from_last_month": 0,
                "assigned_in_future": 1200000, "ready_to_assign": 150000,
                "categories": [entry(&groceries, 400000, -120000, 280000, 0), entry(&rent, 1200000, 0, 1200000, 0),
                               entry(&dining, 50000, -80000, -30000, 30000)]}),
        "11.8's October",
    );
    assert_matches(
        &s.month(&plan, "2026-11"),
        &json!({"month": "2026-11", "income": 0, "cash_advances": 0, "assigned": 1200000,
                "activity": 0, "cash_overspending_last_month": 30000, "left_over_from_last_month": 1350000,
                "assigned_in_future": 0, "ready_to_assign": 120000,
                "categories": [entry(&groceries, 0, 0, 280000, 0), entry(&rent, 1200000, 0, 2400000, 0),
                               entry(&dining, 0, 0, 0, 0)]}),
        "11.8's November",
    );

    // 13.3's example on top of it.
    then_restart(&mut s, |s| {
        let res = s.delete(&format!(
            "/plans/{plan}/categories/{dining}?reassign_to={groceries}"
        ));
        assert_status(&res, 204, "DELETE Dining reassigning to Groceries");
    });
    assert_matches(
        &s.month_entry(&plan, "2026-10", &groceries),
        &entry(&groceries, 450000, -200000, 250000, 0),
        "13.3's Groceries in October",
    );
    assert_matches(
        &s.month(&plan, "2026-11"),
        &json!({"cash_overspending_last_month": 0, "ready_to_assign": 150000,
                "categories": [entry(&groceries, 0, 0, 250000, 0), entry(&rent, 1200000, 0, 2400000, 0)]}),
        "13.3's November",
    );
    assert_status(
        &s.get(&entry_path(&plan, "2026-10", &dining)),
        404,
        "Dining's entry after the restart",
    );
}

#[test]
fn spec_15_5_section_12s_example_holds_with_a_kill_after_every_change() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let plan = then_restart(&mut s, |s| s.plan_id("Household"));
    let checking = then_restart(&mut s, |s| {
        id_of(&s.create_account(
            &plan,
            &json!({"name": "Checking", "type": "checking", "starting_balance": 1000000, "starting_date": "2026-10-01"}),
        ))
    });
    let visa = then_restart(&mut s, |s| {
        Card::from(&s.create_account(
            &plan,
            &json!({"name": "Visa", "type": "creditCard", "starting_balance": -200000, "starting_date": "2026-10-01"}),
        ))
    });
    let group = then_restart(&mut s, |s| id_of(&s.create_group(&plan, "Everyday")));
    let groceries = then_restart(&mut s, |s| {
        id_of(&s.create_category(&plan, &group, "Groceries"))
    });
    then_restart(&mut s, |s| s.assign(&plan, "2026-10", &groceries, 300000));
    then_restart(&mut s, |s| {
        s.assign(&plan, "2026-10", &visa.payment, 200000)
    });
    for (date, amount) in [("2026-10-05", -100000), ("2026-10-09", -250000)] {
        then_restart(&mut s, |s| {
            s.create_transaction(&plan, &json!({"account_id": visa.id, "date": date, "amount": amount, "category_id": groceries}))
        });
    }
    then_restart(&mut s, |s| {
        s.create_transaction(&plan, &json!({"account_id": checking, "date": "2026-10-20", "amount": -200000, "payee_id": visa.payee}))
    });
    then_restart(&mut s, |s| {
        s.create_transaction(&plan, &json!({"account_id": visa.id, "date": "2026-11-03", "amount": 30000, "category_id": groceries}))
    });
    assert_matches(
        &s.month(&plan, "2026-10"),
        &json!({"month": "2026-10", "income": 1000000, "cash_advances": 0, "assigned": 500000,
                "activity": -350000, "cash_overspending_last_month": 0, "left_over_from_last_month": 0,
                "assigned_in_future": 0, "ready_to_assign": 500000,
                "categories": [credit_entry(&visa.payment, 200000, 100000, 300000, 0, 0),
                               credit_entry(&groceries, 300000, -350000, -50000, 0, 50000)]}),
        "12.7's October",
    );
    assert_matches(
        &s.month(&plan, "2026-11"),
        &json!({"month": "2026-11", "income": 0, "cash_advances": 0, "assigned": 0,
                "activity": 30000, "cash_overspending_last_month": 0, "left_over_from_last_month": 500000,
                "assigned_in_future": 0, "ready_to_assign": 500000,
                "categories": [credit_entry(&visa.payment, 0, -30000, 270000, 0, 0),
                               credit_entry(&groceries, 0, 30000, 30000, 0, 0)]}),
        "12.7's November",
    );
    assert_eq!(s.balances(&plan, &visa.id).0, -320000, "Visa's balance");
}

#[test]
fn spec_15_5_credit_funding_keeps_the_order_accounts_were_created_in() {
    // Zeta is created before Alpha, so Zeta is funded first (12.2), whatever their names
    // or ids say.
    let dir = DataDir::new();
    let mut s = dir.start();
    let plan = s.plan_id("Household");
    let zeta = Card::from(&s.add_account(&plan, "Zeta", "creditCard", 0));
    let alpha = Card::from(&s.add_account(&plan, "Alpha", "creditCard", 0));
    let group = id_of(&s.create_group(&plan, "Everyday"));
    let groceries = id_of(&s.create_category(&plan, &group, "Groceries"));
    s.assign(&plan, "2026-10", &groceries, 100000);
    s.restart();
    for card in [&alpha, &zeta] {
        s.create_transaction(&plan, &json!({"account_id": card.id, "date": "2026-10-05", "amount": -80000, "category_id": groceries}));
    }
    s.restart();
    let want = [
        credit_entry(&zeta.payment, 0, 80000, 80000, 0, 0),
        credit_entry(&alpha.payment, 0, 20000, 20000, 0, 0),
        credit_entry(&groceries, 100000, -160000, -60000, 0, 60000),
    ];
    assert_matches(
        &s.month(&plan, "2026-10"),
        &json!({"categories": want}),
        "October after restarts",
    );
}

#[test]
fn spec_15_5_a_restarted_server_goes_on_from_where_it_was() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let b = Budget::new(&s);
    let p = |rest: &str| b.path(rest);
    s.create_account(&b.plan, &json!({"name": "Start", "type": "checking", "starting_balance": 1000, "starting_date": "2026-10-01"}));
    let shop = id_of(&s.create_payee(&b.plan, "Shop"));
    let first = id_of(&s.create_transaction(&b.plan, &b.spend(-100)));
    let bills = id_of(&s.create_group(&b.plan, "Bills"));
    let rent = id_of(&s.create_category(&b.plan, &bills, "Rent"));
    // Household moves to the end of Bills, after Rent.
    s.patch_ok(
        &p(&format!("/categories/{}", b.household)),
        &json!({"group_id": bills}),
    );
    let gone = id_of(&s.create_category(&b.plan, &bills, "Gone"));
    assert_status(
        &s.delete(&p(&format!("/categories/{gone}"))),
        204,
        "DELETE Gone",
    );
    s.restart();

    // New objects go after the ones made before the restart.
    let later = id_of(&s.create_transaction(&b.plan, &b.spend(-200)));
    let on_date: Vec<String> = s
        .transactions_where(&b.plan, "since_date=2026-10-04&until_date=2026-10-04")
        .iter()
        .map(id_of)
        .collect();
    assert_eq!(
        on_date,
        vec![first.clone(), later],
        "transactions on 2026-10-04, oldest first"
    );
    let extra = id_of(&s.create_category(&b.plan, &bills, "Extra"));
    let in_bills: Vec<String> = s.get_json(&p(&format!("/category_groups/{bills}")))["categories"]
        .as_array()
        .unwrap()
        .iter()
        .map(id_of)
        .collect();
    assert_eq!(
        in_bills,
        vec![rent.clone(), b.household.clone(), extra],
        "Bills' categories, in the order they joined it"
    );
    let newer = s.plan_id("Newer");
    assert_eq!(
        ids_of(&s.list("/plans")),
        vec![b.plan.clone(), newer],
        "plans, oldest first"
    );
    let last = s.add_account(&b.plan, "Last", "savings", 0);
    assert_eq!(
        id_of(s.accounts(&b.plan).last().unwrap()),
        id_of(&last),
        "a new account is listed last"
    );

    // Names are still taken, payees are still found by name, and the Starting Balance
    // payee is found rather than made again.
    assert_error(
        &s.post(&p("/payees"), &json!({"name": "Shop"})),
        409,
        "POST a payee named Shop",
    );
    let txn = s.create_transaction(
        &b.plan,
        &merged(&b.spend(-300), &json!({"payee_name": "Shop"})),
    );
    assert_eq!(
        txn["payee_id"],
        shop.as_str(),
        "payee_name Shop after the restart"
    );
    let starting = |s: &Server| {
        s.payees(&b.plan)
            .into_iter()
            .filter(|x| x["name"] == "Starting Balance")
            .count()
    };
    s.create_account(&b.plan, &json!({"name": "Again", "type": "cash", "starting_balance": 500, "starting_date": "2026-10-02"}));
    assert_eq!(starting(&s), 1, "Starting Balance payees");

    // Conflicts and deleted things are as they were.
    assert_error(
        &s.delete(&p(&format!("/accounts/{}", b.checking.id))),
        409,
        "DELETE Checking, which has transactions",
    );
    assert_error(
        &s.delete(&p(&format!("/category_groups/{bills}"))),
        409,
        "DELETE Bills, which has categories",
    );
    assert_error(
        &s.delete(&p(&format!("/categories/{}", b.groceries))),
        409,
        "DELETE Groceries, which is in use",
    );
    assert_error(
        &s.get(&p(&format!("/categories/{gone}"))),
        404,
        "GET the deleted category",
    );
    let res = s.delete(&p(&format!("/categories/{rent}?reassign_to={gone}")));
    assert_error(&res, 400, "reassign_to the deleted category");
    // Transfers still pair up and come apart.
    let out = s.create_transaction(&b.plan, &json!({"account_id": b.checking.id, "date": "2026-10-06", "amount": -50, "payee_id": b.savings.payee}));
    let inn = str_field(&out, "transfer_transaction_id");
    s.restart();
    assert_status(
        &s.delete_transaction(&b.plan, &inn),
        204,
        "DELETE the transfer's other half",
    );
    assert_error(
        &s.get_transaction(&b.plan, &id_of(&out)),
        404,
        "the first half after deleting the other",
    );
}

#[test]
fn spec_15_5_plans_made_in_quick_succession_keep_their_order() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let ids: Vec<String> = (0..12)
        .map(|i| s.plan_id(&format!("Plan {}", 12 - i)))
        .collect();
    s.restart();
    assert_eq!(
        ids_of(&s.list("/plans")),
        ids,
        "plans after a restart, oldest first"
    );
    // A rename changes the file's name, not the plan's place.
    s.patch_ok(&format!("/plans/{}", ids[0]), &json!({"name": "ZZZ"}));
    s.patch_ok(&format!("/plans/{}", ids[11]), &json!({"name": "AAA"}));
    s.restart();
    assert_eq!(
        ids_of(&s.list("/plans")),
        ids,
        "plans after renames and a restart"
    );
}

/// Sets a file's modification time.
fn set_mtime(path: &std::path::Path, time: SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(time))
        .unwrap();
}

#[test]
fn spec_15_5_plans_are_listed_by_the_creation_time_kept_in_their_files() {
    // Zeta is made first, on another server; Alpha and Mid later. Zeta's file then arrives
    // last, and is given the newest modification time.
    let a = DataDir::new();
    let mut sa = a.start();
    let zeta = sa.plan_id("Zeta");
    sa.kill();
    std::thread::sleep(Duration::from_millis(20));
    let b = DataDir::new();
    let mut sb = b.start();
    let alpha = sb.plan_id("Alpha");
    std::thread::sleep(Duration::from_millis(20));
    let mid = sb.plan_id("Mid");
    sb.kill();
    copy_file(a.file("Zeta.sqlite"), b.file("Zeta.sqlite"));
    let now = SystemTime::now();
    set_mtime(&b.file("Alpha.sqlite"), now - Duration::from_secs(7200));
    set_mtime(&b.file("Mid.sqlite"), now - Duration::from_secs(3600));
    sb.restart();
    assert_eq!(
        ids_of(&sb.list("/plans")),
        vec![zeta, alpha, mid],
        "plans, oldest first"
    );
}

#[test]
fn spec_15_5_a_plan_file_moved_from_another_server_is_served() {
    let a = DataDir::new();
    let mut sa = a.start();
    let household = build_rich_plan(&sa, "Household");
    let household_before = sa.plan_everything(&household, &rich_months());
    sa.kill();
    let b = DataDir::new();
    let mut sb = b.start();
    let garden = build_rich_plan(&sb, "Garden");
    let garden_before = sb.plan_everything(&garden, &rich_months());
    sb.kill();
    fs::rename(a.file("Household.sqlite"), b.file("Household.sqlite")).unwrap();
    sb.restart();
    assert_eq!(
        ids_of(&sb.list("/plans")),
        vec![household.clone(), garden.clone()],
        "plans, oldest first"
    );
    assert_same_data(
        &sb.plan_everything(&household, &rich_months()),
        &household_before,
        "the moved plan",
    );
    assert_same_data(
        &sb.plan_everything(&garden, &rich_months()),
        &garden_before,
        "the plan that was there",
    );
    // It takes changes like any other plan, and keeps them.
    let accounts = sb.accounts(&household);
    let checking = id_of(&accounts[0]);
    let txn = sb.create_transaction(
        &household,
        &json!({"account_id": checking, "date": "2026-10-28", "amount": -700, "category_id": "ready_to_assign"}),
    );
    sb.restart();
    assert_eq!(
        id_of(&sb.transaction(&household, &id_of(&txn))),
        id_of(&txn),
        "a transaction made after the move"
    );
}

#[test]
fn spec_15_5_a_plan_file_renamed_by_hand_is_still_served() {
    let dir = DataDir::new();
    let mut s = dir.start();
    build_rich_plan(&s, "Household");
    let before = s.everything(&rich_months());
    s.kill();
    fs::rename(dir.file("Household.sqlite"), dir.file("Whatever.sqlite")).unwrap();
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "after renaming the file by hand",
    );
}

#[test]
fn spec_15_5_any_name_ending_in_lowercase_sqlite_is_a_plan_file() {
    let dir = DataDir::new();
    let mut s = dir.start();
    // Names that end in .sqlite, in lowercase, but that a server going by the file's
    // extension, or by anything before the end, might not take for plan files.
    let renamed = [
        ".sqlite",
        "Upper.SQLITE.sqlite",
        "two.dots.sqlite",
        " .sqlite",
        "no-stem..sqlite",
    ];
    let names = ["Household", "Garden", "Bills", "Rent", "Car"];
    let plans: Vec<String> = names.iter().map(|n| build_rich_plan(&s, n)).collect();
    let before = s.everything(&rich_months());
    s.kill();
    for (name, file) in names.iter().zip(renamed) {
        fs::rename(dir.file(&format!("{name}.sqlite")), dir.file(file)).unwrap();
    }
    s.restart();
    assert_eq!(
        ids_of(&s.list("/plans")),
        plans,
        "plans after renaming their files {renamed:?}"
    );
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "after renaming the files by hand",
    );
}

#[test]
fn spec_15_5_files_not_ending_in_sqlite_are_ignored() {
    let dir = DataDir::new();
    let mut s = dir.start();
    build_rich_plan(&s, "Household");
    let before = s.everything(&rich_months());
    s.kill();
    // Copies of the plan's file under other names, and in a subdirectory: if any of them
    // were read, the plan would be in two files and skipped (15.7).
    let original = dir.file("Household.sqlite");
    let copies = [
        "Household.sqlite.bak",
        "Household.db",
        "Household",
        "Household.sqlite3",
        "Household.sqlite~",
    ];
    for name in copies {
        copy_file(&original, dir.file(name));
    }
    fs::write(dir.file("notes.txt"), b"some notes").unwrap();
    fs::create_dir(dir.file("sub")).unwrap();
    copy_file(&original, dir.file("sub/Household.sqlite"));
    let bytes: Vec<Vec<u8>> = copies.iter().map(|n| read_bytes(dir.file(n))).collect();
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "with other files beside the plan's",
    );
    for (name, was) in copies.iter().zip(&bytes) {
        assert_eq!(&read_bytes(dir.file(name)), was, "{name} was changed");
    }
    assert_eq!(
        read_bytes(dir.file("notes.txt")),
        b"some notes",
        "notes.txt was changed"
    );
}

/// `name`, which ends in `.sqlite`, with that ending written `ending` instead.
fn with_ending(name: &str, ending: &str) -> String {
    format!(
        "{}{ending}",
        name.strip_suffix(".sqlite")
            .expect("a name ending in .sqlite")
    )
}

/// The bytes of each of `names` in `dir`.
fn contents_of(dir: &DataDir, names: &[String]) -> Vec<Vec<u8>> {
    names.iter().map(|n| read_bytes(dir.file(n))).collect()
}

/// Asserts that each of `names` in `dir` still holds the bytes in `was`.
fn assert_unchanged(dir: &DataDir, names: &[String], was: &[Vec<u8>], what: &str) {
    for (name, bytes) in names.iter().zip(was) {
        assert_eq!(
            &read_bytes(dir.file(name)),
            bytes,
            "{what}: {name} was changed"
        );
    }
}

#[test]
fn spec_15_5_files_ending_in_sqlite_in_another_case_are_ignored() {
    let dir = DataDir::new();
    let mut s = dir.start();
    build_rich_plan(&s, "Household");
    let before = s.everything(&rich_months());
    s.kill();
    // Copies of the plan's file whose names end in .sqlite in other cases: if any of them
    // were read, the plan would be in two files and skipped (15.7). Each has its own stem,
    // so that no two of them clash on a file system that ignores case.
    let original = dir.file("Household.sqlite");
    let copies: Vec<String> = [
        "Upper.SQLITE",
        "Title.Sqlite",
        "Camel.SQLite",
        "Mixed.sQlItE",
        "Last.sqlitE",
    ]
    .iter()
    .map(|n| n.to_string())
    .collect();
    for name in &copies {
        copy_file(&original, dir.file(name));
    }
    let was = contents_of(&dir, &copies);
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "with copies ending .SQLITE and the like beside it",
    );
    assert_unchanged(&dir, &copies, &was, "while the server runs");
    // Changes to the plan go to its own file, not to the copies.
    let plan = id_of(&s.list("/plans")[0]);
    s.patch_ok(&format!("/plans/{plan}"), &json!({"currency_code": "EUR"}));
    let after = s.everything(&rich_months());
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &after,
        "after a change and a restart",
    );
    s.kill();
    assert_unchanged(&dir, &copies, &was, "after a change and a restart");
}

#[test]
fn spec_15_5_a_plan_whose_file_ends_in_sqlite_in_another_case_is_not_served() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let household = build_rich_plan(&s, "Household");
    let household_before = s.plan_everything(&household, &rich_months());
    let garden = s.plan_id("Garden");
    s.kill();
    for ending in [".SQLITE", ".Sqlite", ".sqlitE"] {
        let name = with_ending("Household.sqlite", ending);
        let what = format!("with Household's file renamed {name}");
        fs::rename(dir.file("Household.sqlite"), dir.file(&name)).unwrap();
        assert!(
            dir.names().contains(&name),
            "test premise: renaming the file didn't give {name}: {:?}",
            dir.names()
        );
        let was = contents_of(&dir, &[name.clone()]);
        s.restart();
        assert_eq!(
            ids_of(&s.list("/plans")),
            vec![garden.clone()],
            "{what}: plans"
        );
        assert_error(
            &s.get(&format!("/plans/{household}")),
            404,
            &format!("{what}: GET Household's plan"),
        );
        assert_unchanged(&dir, &[name.clone()], &was, &what);
        s.kill();
        assert_unchanged(
            &dir,
            &[name.clone()],
            &was,
            &format!("{what}, after the server stopped"),
        );
        // Given its name back, the file is served as it was.
        fs::rename(dir.file(&name), dir.file("Household.sqlite")).unwrap();
        assert!(
            dir.names().contains(&"Household.sqlite".to_owned()),
            "test premise: renaming {name} back failed"
        );
        s.restart();
        assert_eq!(
            ids_of(&s.list("/plans")),
            vec![household.clone(), garden.clone()],
            "{what}, then back: plans"
        );
        assert_same_data(
            &s.plan_everything(&household, &rich_months()),
            &household_before,
            &format!("{what}, then back: Household"),
        );
        s.kill();
    }
}

#[test]
fn spec_15_5_a_name_ending_in_sqlite_in_another_case_can_still_clash() {
    let dir = DataDir::new();
    // Put there before the server first starts.
    fs::write(dir.file("Household.SQLITE"), b"somebody else's file").unwrap();
    plant_sqlite(
        dir.file("Home.Sqlite"),
        "CREATE TABLE notes (body TEXT); INSERT INTO notes VALUES ('keep me');",
    );
    let planted = ["Household.SQLITE".to_owned(), "Home.Sqlite".to_owned()];
    let was = contents_of(&dir, &planted);
    let mut s = dir.start();
    let plan = s.plan_id("Household");
    let ignores_case = same_file_name("Household.sqlite", "Household.SQLITE");
    let file = |safe: &str| {
        if ignores_case {
            suffixed(safe, &plan)
        } else {
            format!("{safe}.sqlite")
        }
    };
    dir.assert_files(
        &[&file("Household")],
        "after making a plan named Household beside Household.SQLITE",
    );
    s.patch_ok(&format!("/plans/{plan}"), &json!({"name": "Home"}));
    dir.assert_files(
        &[&file("Home")],
        "after renaming the plan to Home beside Home.Sqlite",
    );
    assert_unchanged(&dir, &planted, &was, "after making and renaming the plan");
    s.restart();
    assert_eq!(
        ids_of(&s.list("/plans")),
        vec![plan.clone()],
        "plans after a restart"
    );
    assert_eq!(
        s.get_json(&format!("/plans/{plan}"))["name"],
        "Home",
        "the plan after a restart"
    );
    dir.assert_files(&[&file("Home")], "after a restart");
    assert_unchanged(&dir, &planted, &was, "after a restart");
}

#[test]
fn spec_15_5_names_ending_in_sqlite_in_another_case_count_at_each_step_of_the_suffixes() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let plan = build_rich_plan(&s, "Household");
    s.kill();
    // Put there while the server was stopped: for Bills, the name with 8 characters of the
    // plan's id is taken too, and for Rent, every name the plan's file could have.
    let planted = [
        with_ending("Bills.sqlite", ".SQLITE"),
        with_ending(&suffixed("Bills", &plan), ".SQLITE"),
        with_ending("Rent.sqlite", ".SQLITE"),
        with_ending(&suffixed("Rent", &plan), ".Sqlite"),
        with_ending(&fully_suffixed("Rent", &plan), ".sQLite"),
    ];
    for name in &planted {
        fs::write(dir.file(name), b"somebody else's file").unwrap();
    }
    let was = contents_of(&dir, &planted);
    s.restart();
    let ignores_case = same_file_name("Bills.sqlite", "Bills.SQLITE");
    let path = format!("/plans/{plan}");

    assert_status(
        &s.patch(&path, &json!({"name": "Bills"})),
        200,
        "PATCH the plan's name to Bills",
    );
    let bills_file = if ignores_case {
        fully_suffixed("Bills", &plan)
    } else {
        "Bills.sqlite".to_owned()
    };
    dir.assert_files(&[&bills_file], "after renaming the plan to Bills");
    assert_unchanged(&dir, &planted, &was, "after renaming the plan to Bills");

    let before = s.everything(&rich_months());
    let names = dir.names();
    let res = s.patch(&path, &json!({"name": "Rent"}));
    if ignores_case {
        assert_error(
            &res,
            500,
            "PATCH the plan's name to Rent on a file system that ignores case",
        );
        assert_same_data(
            &s.everything(&rich_months()),
            &before,
            "after the refused rename to Rent",
        );
        assert_eq!(
            dir.names(),
            names,
            "after the refused rename to Rent: the data directory changed"
        );
    } else {
        assert_status(
            &res,
            200,
            "PATCH the plan's name to Rent on a file system where case matters",
        );
        dir.assert_files(&["Rent.sqlite"], "after renaming the plan to Rent");
    }
    assert_unchanged(&dir, &planted, &was, "after the rename to Rent");
    let after = s.everything(&rich_months());
    s.restart();
    assert_same_data(&s.everything(&rich_months()), &after, "after a restart");
    assert_unchanged(&dir, &planted, &was, "after a restart");
}

#[test]
fn spec_15_5_acknowledged_changes_survive_a_kill_in_the_middle_of_writes() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let b = Budget::new(&server);
    let other = server.plan_id("Other");
    let remote = server.remote();
    let acked: Mutex<Vec<Value>> = Mutex::new(Vec::new());
    // The last name a rename was acknowledged for, and the one in flight, if any.
    let names: Mutex<(String, Option<String>)> = Mutex::new(("Other".to_owned(), None));
    std::thread::scope(|scope| {
        for t in 0..4i64 {
            let (remote, acked, b) = (&remote, &acked, &b);
            scope.spawn(move || {
                for i in 0i64.. {
                    let day = 1 + (i % 28);
                    let date = format!("2026-10-{day:02}");
                    let body = match (t + i) % 3 {
                        0 => json!({"account_id": b.checking.id, "date": date, "amount": -(i + 1), "category_id": b.groceries,
                                    "memo": format!("thread {t}, {i}")}),
                        1 => json!({"account_id": b.checking.id, "date": date, "amount": -(i + 1), "payee_id": b.savings.payee}),
                        _ => json!({"account_id": b.wallet.id, "date": date, "amount": -2 * (i + 1),
                                    "subtransactions": [{"amount": -(i + 1), "category_id": b.groceries},
                                                        {"amount": -(i + 1), "category_id": b.household}]}),
                    };
                    match remote.try_request("POST", &b.path("/transactions"), Some(&body)) {
                        Ok(res) => {
                            assert_eq!(res.status, 201, "POST {body}: {}", res.text());
                            acked.lock().unwrap().push(res.json());
                        }
                        Err(_) => return,
                    }
                }
            });
        }
        let (remote, names, other) = (&remote, &names, &other);
        scope.spawn(move || {
            for i in 0.. {
                let name = if i % 2 == 0 { "Another" } else { "Other" };
                names.lock().unwrap().1 = Some(name.to_owned());
                match remote.try_request(
                    "PATCH",
                    &format!("/plans/{other}"),
                    Some(&json!({ "name": name })),
                ) {
                    Ok(res) => {
                        assert_eq!(res.status, 200, "PATCH the plan's name: {}", res.text());
                        *names.lock().unwrap() = (name.to_owned(), None);
                    }
                    Err(_) => return,
                }
            }
        });
        std::thread::sleep(Duration::from_millis(500));
        server.kill();
    });
    server.restart();

    let acked = acked.into_inner().unwrap();
    assert!(
        acked.len() >= 20,
        "only {} transactions were acknowledged before the kill",
        acked.len()
    );
    let listed = server.transactions(&b.plan);
    let by_id: HashMap<String, Value> = listed.iter().map(|t| (id_of(t), t.clone())).collect();
    let mut known = HashSet::new();
    for t in &acked {
        let id = id_of(t);
        let got = by_id
            .get(&id)
            .unwrap_or_else(|| panic!("acknowledged transaction {t} is gone after the kill"));
        assert_matches(
            got,
            &known_fields(t),
            "an acknowledged transaction after the kill",
        );
        known.insert(id);
        if let Some(half) = t["transfer_transaction_id"].as_str() {
            known.insert(half.to_owned());
        }
    }
    // Only the requests in flight when the server was killed may have added more: at most a
    // transfer (two halves) per thread.
    let unknown: Vec<&Value> = listed
        .iter()
        .filter(|t| !known.contains(&id_of(t)))
        .collect();
    assert!(
        unknown.len() <= 8,
        "{} transactions nobody was told about: {unknown:?}",
        unknown.len()
    );
    // Every transfer still has its other half.
    for t in &listed {
        if let Some(half) = t["transfer_transaction_id"].as_str() {
            let other = by_id
                .get(half)
                .unwrap_or_else(|| panic!("the other half of {t} is missing"));
            assert_eq!(
                other["transfer_transaction_id"], t["id"],
                "transfer halves don't point at each other: {t} and {other}"
            );
            assert_eq!(
                other["amount"].as_i64().unwrap(),
                -t["amount"].as_i64().unwrap(),
                "transfer halves' amounts: {t} {other}"
            );
        }
    }
    let (last, in_flight) = names.into_inner().unwrap();
    let name = server.get_json(&format!("/plans/{other}"))["name"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        name == last || Some(&name) == in_flight.as_ref(),
        "the plan is named {name:?}; the last acknowledged name was {last:?}"
    );
    assert_eq!(server.list("/plans").len(), 2, "plans after the kill");
    // Files left beside the plans' files after such a kill are 15.6's, checked in
    // spec_15_6_nothing_is_left_beside_plan_files_after_a_kill_during_saves.
}

#[test]
fn spec_15_5_acknowledged_plan_creations_and_deletions_survive_a_kill() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let remote = server.remote();
    // Per thread: plans kept (in the order made), plans whose deletion was acknowledged.
    let kept: Mutex<Vec<Vec<String>>> = Mutex::new(vec![Vec::new(); 3]);
    let deleted: Mutex<Vec<String>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for t in 0..3usize {
            let (remote, kept, deleted) = (&remote, &kept, &deleted);
            scope.spawn(move || {
                for i in 0.. {
                    let res = match remote.try_request(
                        "POST",
                        "/plans",
                        Some(&json!({"name": format!("Plan {t}-{i}")})),
                    ) {
                        Ok(res) => res,
                        Err(_) => return,
                    };
                    assert_eq!(res.status, 201, "POST /plans: {}", res.text());
                    let id = id_of(&res.json());
                    if i % 2 == 1 {
                        kept.lock().unwrap()[t].push(id);
                        continue;
                    }
                    match remote.try_request("DELETE", &format!("/plans/{id}"), None) {
                        Ok(res) => {
                            assert_eq!(res.status, 204, "DELETE the plan: {}", res.text());
                            deleted.lock().unwrap().push(id);
                        }
                        Err(_) => return,
                    }
                }
            });
        }
        std::thread::sleep(Duration::from_millis(500));
        server.kill();
    });
    server.restart();
    let listed = ids_of(&server.list("/plans"));
    let kept = kept.into_inner().unwrap();
    assert!(
        kept.iter().map(Vec::len).sum::<usize>() >= 6,
        "too few plans were made before the kill: {kept:?}"
    );
    for (t, ids) in kept.iter().enumerate() {
        let positions: Vec<usize> = ids
            .iter()
            .map(|id| {
                listed
                    .iter()
                    .position(|x| x == id)
                    .unwrap_or_else(|| panic!("thread {t}'s acknowledged plan {id} is gone"))
            })
            .collect();
        assert!(
            positions.windows(2).all(|w| w[0] < w[1]),
            "thread {t}'s plans aren't listed oldest first"
        );
    }
    for id in deleted.into_inner().unwrap() {
        assert!(
            !listed.contains(&id),
            "plan {id}, whose deletion was acknowledged, is back"
        );
    }
}
