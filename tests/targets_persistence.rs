//! SPEC 18.8: assignments and targets are kept in schema version 3, which migrates both
//! ways; and 15.10 for target and assignment changes.

use mybudget_testsuite::*;

/// The months the plans below touch, with some either side, and the first and last.
fn months() -> Vec<String> {
    let mut all = vec!["1900-01".to_owned()];
    all.extend(months_between("2026-08", "2027-02"));
    all.push("2999-12".to_owned());
    all
}

/// One plan's ids (see `build`).
struct Built {
    plan: String,
    groceries: String,
    dining: String,
    rent: String,
}

/// On a server started with today 2026-09-10, builds a plan for each of `names` with
/// several assignments per month, made on two days, some in the first and last months,
/// some cancelling out, one in a payment category; and targets over time on three
/// categories. Restarts the server with today 2026-11-05 on the way.
fn build(s: &mut Server, names: &[&str]) -> Vec<Built> {
    let mut built = Vec::new();
    for name in names {
        let plan = s.plan_id(name);
        let checking = id_of(&s.create_account(
            &plan,
            &json!({"name": "Checking", "type": "checking", "starting_balance": 3000000,
                    "starting_date": "2026-09-01"}),
        ));
        let visa = Card::from(&s.add_account(&plan, "Visa", "creditCard", 0));
        let group = id_of(&s.create_group(&plan, "Everyday"));
        let groceries = id_of(&s.create_category(&plan, &group, "Groceries"));
        let dining = id_of(&s.create_category(&plan, &group, "Dining"));
        let rent = id_of(&s.create_category(&plan, &group, "Rent"));
        s.assign(&plan, "2026-09", &groceries, 100000);
        s.assign(&plan, "2026-09", &groceries, 150000);
        s.assign(&plan, "2026-10", &dining, 20000);
        s.assign(&plan, "2026-10", &dining, 0);
        s.assign(&plan, "1900-01", &rent, 5000);
        s.assign(&plan, "2999-12", &rent, -7000);
        s.assign(&plan, "2026-10", &visa.payment, 30000);
        s.set_target(
            &plan,
            &groceries,
            json!({"type": "set_aside", "amount": 100000, "by_date": 15}),
        );
        s.create_transaction(
            &plan,
            &json!({"account_id": checking, "date": "2026-09-12", "amount": -60000,
                    "category_id": groceries}),
        );
        s.create_transaction(
            &plan,
            &json!({"account_id": visa.id, "date": "2026-10-03", "amount": -10000,
                    "category_id": dining}),
        );
        built.push(Built {
            plan,
            groceries,
            dining,
            rent,
        });
    }
    s.restart_on("2026-11-05");
    for b in &built {
        s.assign(&b.plan, "2026-09", &b.groceries, 140000);
        s.assign(&b.plan, "2026-11", &b.groceries, -25000);
        s.assign(&b.plan, "2026-11", &b.dining, 10000);
        s.set_target(
            &b.plan,
            &b.dining,
            json!({"type": "refill", "amount": 80000, "start_month": "2027-01"}),
        );
        s.set_target(
            &b.plan,
            &b.groceries,
            json!({"type": "refill", "amount": 120000, "start_month": "2026-12"}),
        );
        s.set_target(
            &b.plan,
            &b.rent,
            json!({"type": "set_aside", "amount": 1200000, "by_date": 1}),
        );
    }
    // Test premises: the history isn't already one assignment per month on its first day.
    let b = &built[0];
    assert_eq!(s.assignments(&b.plan, "2026-09", &b.groceries).len(), 3);
    assert_eq!(s.assignments(&b.plan, "2026-10", &b.dining).len(), 2);
    assert_eq!(
        s.assignments(&b.plan, "1900-01", &b.rent),
        vec![json!({"date": "2026-09-10", "amount": 5000})]
    );
    assert_eq!(
        s.month_entry(&b.plan, "2026-10", &b.groceries)["target"]["start_month"],
        json!("2026-09")
    );
    built
}

/// Every category's `assigned` in each of `months`: (category, month, assigned).
fn totals(s: &Server, plan: &str) -> Vec<(String, String, i64)> {
    let mut out = Vec::new();
    for group in s.groups(plan) {
        for c in group["categories"].as_array().unwrap() {
            let id = id_of(c);
            for month in months() {
                let assigned = s.month_entry(plan, &month, &id)["assigned"]
                    .as_i64()
                    .expect("assigned is an integer");
                out.push((id.clone(), month, assigned));
            }
        }
    }
    out
}

/// `value` without the fields section 18 adds, at every depth.
fn without_targets(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| !["target", "due", "underfunded"].contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), without_targets(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(without_targets).collect()),
        other => other.clone(),
    }
}

/// Asserts that every category has one assignment per month with a non-zero total, for the
/// whole total, dated the month's first day, and none in other months (18.8).
fn assert_one_per_month(s: &Server, plan: &str, totals: &[(String, String, i64)], what: &str) {
    for (category, month, total) in totals {
        let want = if *total == 0 {
            json!([])
        } else {
            json!([{"date": format!("{month}-01"), "amount": total}])
        };
        assert_matches(
            &Value::Array(s.assignments(plan, month, category)),
            &want,
            &format!("{what}: category {category}'s assignments for {month}"),
        );
    }
}

/// Asserts that the plan has no targets anywhere: every category's `target`, every month
/// entry's three fields, and every month's `underfunded` of 0.
fn assert_no_targets(s: &Server, plan: &str, what: &str) {
    for group in s.groups(plan) {
        for c in group["categories"].as_array().unwrap() {
            assert!(
                c["target"].is_null(),
                "{what}: a category has a target: {c}"
            );
            assert!(
                c.as_object().unwrap().contains_key("target"),
                "{what}: a category without `target`: {c}"
            );
        }
    }
    for month in months() {
        let m = s.month(plan, &month);
        assert_eq!(m["underfunded"], json!(0), "{what}: {month}'s underfunded");
        for e in m["categories"].as_array().unwrap() {
            assert_matches(e, &no_target(), &format!("{what}: an entry in {month}"));
        }
    }
}

#[test]
fn spec_18_8_assignments_and_targets_survive_a_restart() {
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-09-10");
    let built = build(&mut s, &["Household", "Garden"]);
    let history: Vec<Value> = built
        .iter()
        .map(|b| s.history(&b.plan, &months()))
        .collect();
    let everything = s.everything(&months());
    assert_eq!(
        user_version(dir.file("Household.sqlite")),
        LATEST_VERSION,
        "the plan file's version"
    );
    for today in ["2026-11-05", "2027-03-01", "2026-09-10"] {
        s.restart_on(today);
        for (b, before) in built.iter().zip(&history) {
            assert_same_data(
                &s.history(&b.plan, &months()),
                before,
                &format!("assignments and targets after a restart with today {today}"),
            );
        }
        assert_same_data(
            &s.everything(&months()),
            &everything,
            &format!("everything after a restart with today {today}"),
        );
    }
}

#[test]
fn spec_18_8_upgrading_a_version_2_file_makes_one_assignment_per_month() {
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-09-10");
    let built = build(&mut s, &["Household"]);
    let plan = &built[0].plan;
    let totals = totals(&s, plan);
    let before = without_targets(&s.everything(&months()));
    s.kill();
    let file = dir.file("Household.sqlite");
    migrate(&file, "2").assert_succeeded("migrate the plan file to version 2");
    assert_eq!(
        user_version(&file),
        2,
        "the file's version after migrating to 2"
    );
    s.restart();
    assert_eq!(
        user_version(&file),
        LATEST_VERSION,
        "the file's version after the server started on it"
    );
    assert_same_data(
        &without_targets(&s.everything(&months())),
        &before,
        "everything but targets after migrating to version 2",
    );
    assert_one_per_month(&s, plan, &totals, "after migrating to version 2");
    assert_no_targets(&s, plan, "after migrating to version 2");
    // The history goes on from there.
    s.assign(plan, "2026-09", &built[0].groceries, 150000);
    assert_matches(
        &Value::Array(s.assignments(plan, "2026-09", &built[0].groceries)),
        &json!([{"date": "2026-09-01", "amount": 140000}, {"date": "2026-11-05", "amount": 10000}]),
        "after a new assignment",
    );
}

#[test]
fn spec_18_8_upgrading_a_version_1_file_at_startup_makes_one_assignment_per_month() {
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-09-10");
    let built = build(&mut s, &["Household"]);
    let plan = &built[0].plan;
    let totals = totals(&s, plan);
    let before = without_targets(&s.everything(&months()));
    s.kill();
    let file = dir.file("Household.sqlite");
    migrate(&file, "1").assert_succeeded("migrate the plan file to version 1");
    assert_eq!(
        user_version(&file),
        1,
        "the file's version after migrating to 1"
    );
    s.restart_on("2026-12-02");
    assert_eq!(
        user_version(&file),
        LATEST_VERSION,
        "the file's version after the server started on it"
    );
    // The plan holds no imported transactions, so version 1 loses only targets and history.
    assert_same_data(
        &without_targets(&s.everything(&months())),
        &before,
        "everything but targets after migrating to version 1",
    );
    assert_one_per_month(&s, plan, &totals, "after migrating to version 1");
    assert_no_targets(&s, plan, "after migrating to version 1");
    s.assign(plan, "2026-10", &built[0].dining, 4000);
    assert_matches(
        &Value::Array(s.assignments(plan, "2026-10", &built[0].dining)),
        &json!([{"date": "2026-12-02", "amount": 4000}]),
        "a new assignment in a month whose total was 0",
    );
}

#[test]
fn spec_18_8_migrating_down_and_back_up_gives_one_assignment_per_month() {
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-09-10");
    let built = build(&mut s, &["Household", "Garden"]);
    let totals: Vec<_> = built.iter().map(|b| totals(&s, &b.plan)).collect();
    let before = without_targets(&s.everything(&months()));
    s.kill();
    for (name, down) in [("Household.sqlite", "2"), ("Garden.sqlite", "1")] {
        let file = dir.file(name);
        migrate(&file, down).assert_succeeded(&format!("migrate {name} to {down}"));
        migrate(&file, LATEST).assert_succeeded(&format!("migrate {name} back to {LATEST}"));
        assert_eq!(user_version(&file), LATEST_VERSION, "{name}'s version");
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
        &without_targets(&s.everything(&months())),
        &before,
        "everything but targets after migrating down and up",
    );
    for (b, totals) in built.iter().zip(&totals) {
        assert_one_per_month(&s, &b.plan, totals, "after migrating down and up");
        assert_no_targets(&s, &b.plan, "after migrating down and up");
    }
}

#[test]
fn spec_18_8_migrating_to_version_2_keeps_import_data() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let e = ExamplePlan::new(&s);
    e.import_example(&s);
    let got = s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "refill", "amount": 400000}),
    );
    assert_matches(
        &got["target"],
        &target("refill", 400000, None, &DEFAULT_TODAY[..7]),
        "test premise: the target",
    );
    let transactions = s.transactions(&e.plan);
    let preview = s.preview_ok(&e.plan, &example_file());
    assert!(
        transactions.iter().any(|t| !t["import"].is_null()),
        "test premise: {transactions:?}"
    );
    s.kill();
    let file = dir.file("Household.sqlite");
    migrate(&file, "2").assert_succeeded("migrate the plan file to version 2");
    s.restart();
    assert_eq!(
        s.transactions(&e.plan),
        transactions,
        "transactions, with import, after migrating to version 2"
    );
    assert_eq!(
        s.preview_ok(&e.plan, &example_file()),
        preview,
        "the preview after migrating to version 2"
    );
    let stmt = e.import_example(&s);
    assert_eq!(
        listed_in(&stmt, "duplicates").len(),
        3,
        "importing the example again: {stmt}"
    );
    assert!(
        s.category(&e.plan, &e.groceries)["target"].is_null(),
        "the target after migrating to version 2"
    );
}

#[test]
fn spec_15_10_target_and_assignment_changes_that_cannot_be_saved_change_nothing() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let e = Example::new(&s);
    s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "refill", "amount": 400000, "by_date": 15}),
    );
    let months = months_between("2026-10", "2027-01");
    chmod(dir.path(), 0o555);
    let mut statuses = Vec::new();
    for (what, path, body) in [
        (
            "PATCH a target",
            category_path(&e.plan, &e.groceries),
            json!({"target": {"type": "set_aside", "amount": 300000, "start_month": "2026-12"}}),
        ),
        (
            "PATCH target null",
            category_path(&e.plan, &e.groceries),
            json!({"target": null}),
        ),
        (
            "PATCH assigned",
            entry_path(&e.plan, "2026-11", &e.rent),
            json!({"assigned": 1000000}),
        ),
    ] {
        let before = (s.history(&e.plan, &months), s.plan_snapshot(&e.plan));
        let what = format!("{what} with the data directory read-only");
        let res = s.patch(&path, &body);
        match res.status {
            500 => {
                assert_error(&res, 500, &what);
                assert_eq!(
                    (s.history(&e.plan, &months), s.plan_snapshot(&e.plan)),
                    before,
                    "{what}"
                );
            }
            200 => {}
            other => panic!("{what}: status {other}: {}", res.text()),
        }
        statuses.push(res.status);
    }
    let last = s.history(&e.plan, &months);
    chmod(dir.path(), 0o755);
    eprintln!("statuses with the data directory read-only: {statuses:?}");
    s.restart();
    assert_same_data(
        &s.history(&e.plan, &months),
        &last,
        "after a restart, what was served before it",
    );
}
