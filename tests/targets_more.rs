//! More of SPEC section 18: targets that start again with the values of an older one,
//! values a target can't take, underfunded amounts past the request limit, and the
//! conventions (section 3) for category PATCHes with targets and concurrent assignments.

use mybudget_testsuite::*;

/// A plan with one group holding one category, on `s`.
fn one_category(s: &Server) -> (String, String) {
    let plan = s.plan_id("Household");
    let group = id_of(&s.create_group(&plan, "Everyday"));
    let cat = id_of(&s.create_category(&plan, &group, "Groceries"));
    (plan, cat)
}

/// The `target` of `category`'s month entry for each of `months`.
fn targets_in(s: &Server, plan: &str, category: &str, months: &[&str]) -> Vec<Value> {
    months
        .iter()
        .map(|m| s.month_entry(plan, m, category)["target"].clone())
        .collect()
}

// ---- 18.3 ----

#[test]
fn spec_18_3_rejects_by_date_and_start_month_values_out_of_range() {
    let s = Launch::new().today("2026-11-05").start();
    let e = Example::new(&s);
    s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "refill", "amount": 400000, "by_date": 15}),
    );
    let before = (
        s.plan_snapshot(&e.plan),
        s.history(&e.plan, &months_between("2026-10", "2027-01")),
    );
    let mut targets = Vec::new();
    // Integers that wrap to a day from 1 to 31 in 8, 16, 32 or 64 bits, and others past 31.
    for by_date in [
        "-0",
        "271",
        "65551",
        "4294967311",
        "-4294967281",
        "18446744073709551631",
        "99999999999999999999",
        "1E1",
        "15e0",
        "1.5e1",
        "{}",
    ] {
        targets.push(format!(
            r#"{{"type": "refill", "amount": 1000, "by_date": {by_date}}}"#
        ));
    }
    for start in [
        r#"" 2026-12""#,
        r#""2026-12 ""#,
        r#""+2026-12""#,
        r#""2026-012""#,
        r#""02026-12""#,
        r#""2026/12""#,
        r#""2026-12\u0000""#,
        r#""２０２６-１２""#,
        r#""1899-12""#,
        "[\"2026-12\"]",
    ] {
        targets.push(format!(
            r#"{{"type": "refill", "amount": 1000, "start_month": {start}}}"#
        ));
    }
    for ty in [
        r#""refill ""#,
        r#""set aside""#,
        r#""SET_ASIDE""#,
        r#""setAside""#,
    ] {
        targets.push(format!(r#"{{"type": {ty}, "amount": 1000}}"#));
    }
    let path = category_path(&e.plan, &e.groceries);
    for t in &targets {
        let body = format!(r#"{{"target": {t}}}"#);
        assert_error(
            &s.request_raw("PATCH", &path, &body),
            400,
            &format!("PATCH {body}"),
        );
    }
    let after = (
        s.plan_snapshot(&e.plan),
        s.history(&e.plan, &months_between("2026-10", "2027-01")),
    );
    assert_eq!(after, before, "the rejected PATCHes changed something");
}

#[test]
fn spec_18_3_a_start_month_before_todays_returns_400_even_with_the_current_targets_values() {
    // 18.4's "changes nothing" is for a target that may be set; this one may not.
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-09-10");
    let (plan, cat) = one_category(&s);
    let body = json!({"type": "set_aside", "amount": 1000, "by_date": 10});
    s.set_target(&plan, &cat, body.clone());
    let current = target("set_aside", 1000, Some(10), "2026-09");
    s.restart_on("2026-11-05");
    let before = s.history(&plan, &months_between("2026-08", "2026-12"));
    for start in ["2026-09", "2026-10", "2026-08", "1900-01"] {
        let res = s.patch_target(&plan, &cat, merged(&body, &json!({"start_month": start})));
        assert_error(
            &res,
            400,
            &format!("the current target's values with start_month {start}, today 2026-11-05"),
        );
    }
    assert_eq!(
        s.history(&plan, &months_between("2026-08", "2026-12")),
        before,
        "the rejected PATCHes changed something"
    );
    assert_matches(
        &s.category(&plan, &cat)["target"],
        &current,
        "the current target",
    );
}

// ---- 18.4 ----

#[test]
fn spec_18_4_the_values_of_a_target_that_is_not_current_start_anew() {
    // Only the current target (the one without end) is kept when the values are the same.
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-09-10");
    let (plan, cat) = one_category(&s);
    let body = json!({"type": "set_aside", "amount": 1000, "by_date": 10});
    s.set_target(&plan, &cat, body.clone());
    let a = target("set_aside", 1000, Some(10), "2026-09");
    s.restart_on("2026-11-05");
    s.set_target(
        &plan,
        &cat,
        json!({"type": "refill", "amount": 2000, "start_month": "2027-01"}),
    );
    // A applies from September to December and the refill from January.
    let got = s.set_target(
        &plan,
        &cat,
        merged(&body, &json!({"start_month": "2027-01"})),
    );
    let from_january = target("set_aside", 1000, Some(10), "2027-01");
    assert_matches(
        &got["target"],
        &from_january,
        "A's values from January, replacing the refill",
    );
    let months = ["2026-08", "2026-09", "2026-12", "2027-01", "2027-02"];
    let want = vec![
        Value::Null,
        a.clone(),
        a.clone(),
        from_january.clone(),
        from_january,
    ];
    let got = targets_in(&s, &plan, &cat, &months);
    for ((month, got), want) in months.iter().zip(&got).zip(&want) {
        assert_matches(
            got,
            want,
            &format!("{month}'s target after A's values from January"),
        );
    }

    // And from today's month, after a target with other values from December.
    s.set_target(
        &plan,
        &cat,
        json!({"type": "refill", "amount": 3000, "start_month": "2026-12"}),
    );
    let got = s.set_target(&plan, &cat, body.clone());
    let from_november = target("set_aside", 1000, Some(10), "2026-11");
    assert_matches(
        &got["target"],
        &from_november,
        "A's values from today's month, after another target",
    );
    let months = ["2026-09", "2026-10", "2026-11", "2026-12", "2027-01"];
    let want = vec![
        a.clone(),
        a,
        from_november.clone(),
        from_november.clone(),
        from_november,
    ];
    let got = targets_in(&s, &plan, &cat, &months);
    for ((month, got), want) in months.iter().zip(&got).zip(&want) {
        assert_matches(
            got,
            want,
            &format!("{month}'s target after A's values from November"),
        );
    }
}

#[test]
fn spec_18_4_resending_the_current_target_with_by_date_null_or_left_out_changes_nothing() {
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-09-10");
    let (plan, cat) = one_category(&s);
    s.set_target(&plan, &cat, json!({"type": "set_aside", "amount": 1000}));
    let current = target("set_aside", 1000, None, "2026-09");
    s.restart_on("2026-11-05");
    for body in [
        json!({"type": "set_aside", "amount": 1000, "by_date": null}),
        json!({"type": "set_aside", "amount": 1000}),
        json!({"type": "set_aside", "amount": 1000, "by_date": null, "start_month": "2027-03"}),
    ] {
        let got = s.set_target(&plan, &cat, body.clone());
        assert_matches(&got["target"], &current, &format!("sending {body} again"));
    }
    assert_matches(
        &s.month_entry(&plan, "2026-10", &cat)["target"],
        &current,
        "October's target",
    );
    // A by_date of 31 is due on the same days as null, but it's another value.
    let got = s.set_target(
        &plan,
        &cat,
        json!({"type": "set_aside", "amount": 1000, "by_date": 31}),
    );
    let new = target("set_aside", 1000, Some(31), "2026-11");
    assert_matches(&got["target"], &new, "the same target with by_date 31");
    assert_matches(
        &s.month_entry(&plan, "2026-10", &cat)["target"],
        &current,
        "October's target after by_date 31",
    );
    assert_matches(
        &s.month_entry(&plan, "2026-11", &cat)["target"],
        &new,
        "November's target after by_date 31",
    );
}

#[test]
fn spec_18_4_removing_the_target_after_today_moves_back_removes_those_starting_from_then() {
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-11-05");
    let (plan, cat) = one_category(&s);
    s.set_target(&plan, &cat, json!({"type": "set_aside", "amount": 1000}));
    s.set_target(
        &plan,
        &cat,
        json!({"type": "refill", "amount": 2000, "start_month": "2027-01"}),
    );
    s.restart_on("2026-09-10");
    let got = s.set_target(&plan, &cat, Value::Null);
    assert!(got["target"].is_null(), "after target null: {got}");
    let months = [
        "2026-08", "2026-09", "2026-11", "2026-12", "2027-01", "2027-06",
    ];
    for (month, got) in months.iter().zip(targets_in(&s, &plan, &cat, &months)) {
        assert!(
            got.is_null(),
            "{month}'s target after target null with today 2026-09-10: {got}"
        );
    }
    // September is today's month now, so a target may start there.
    let got = s.set_target(
        &plan,
        &cat,
        json!({"type": "refill", "amount": 500, "start_month": "2026-09"}),
    );
    let t = target("refill", 500, None, "2026-09");
    assert_matches(&got["target"], &t, "a target from September");
    for (month, got) in months.iter().zip(targets_in(&s, &plan, &cat, &months)) {
        let want = if *month == "2026-08" {
            Value::Null
        } else {
            t.clone()
        };
        assert_eq!(got, want, "{month}'s target after a target from September");
    }
}

// ---- 18.7 and 18.8 ----

#[test]
fn spec_18_7_reassigned_assignments_keep_their_order_after_a_restart() {
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-10-01");
    let plan = s.plan_id("Household");
    let group = id_of(&s.create_group(&plan, "Everyday"));
    let groceries = id_of(&s.create_category(&plan, &group, "Groceries"));
    let dining = id_of(&s.create_category(&plan, &group, "Dining"));
    let rent = id_of(&s.create_category(&plan, &group, "Rent"));
    s.assign(&plan, "2026-10", &dining, 30000);
    s.assign(&plan, "2026-10", &groceries, 40000);
    s.assign(&plan, "2026-10", &rent, 900000);
    s.restart_on("2026-10-10");
    s.assign(&plan, "2026-10", &groceries, 50000);
    s.assign(&plan, "2026-12", &dining, 5000);
    s.assign(&plan, "2026-10", &dining, 20000);
    s.restart_on("2026-10-03");
    s.assign(&plan, "2026-10", &groceries, 45000);
    s.assign(&plan, "2026-10", &rent, 1000000);
    s.assign(&plan, "2026-10", &dining, 25000);
    let res = s.delete(&format!(
        "/plans/{plan}/categories/{dining}?reassign_to={groceries}"
    ));
    assert_status(&res, 204, "DELETE Dining reassigning to Groceries");
    let october = json!([
        {"date": "2026-10-01", "amount": 30000},
        {"date": "2026-10-01", "amount": 40000},
        {"date": "2026-10-10", "amount": 10000},
        {"date": "2026-10-10", "amount": -10000},
        {"date": "2026-10-03", "amount": -5000},
        {"date": "2026-10-03", "amount": 5000},
    ]);
    let check = |s: &Server, what: &str| {
        assert_matches(
            &Value::Array(s.assignments(&plan, "2026-10", &groceries)),
            &october,
            &format!("{what}: Groceries' October"),
        );
        assert_matches(
            &Value::Array(s.assignments(&plan, "2026-12", &groceries)),
            &json!([{"date": "2026-10-10", "amount": 5000}]),
            &format!("{what}: Groceries' December"),
        );
        assert_matches(
            &Value::Array(s.assignments(&plan, "2026-10", &rent)),
            &json!([{"date": "2026-10-01", "amount": 900000},
                    {"date": "2026-10-03", "amount": 100000}]),
            &format!("{what}: Rent's October"),
        );
        assert_eq!(
            s.month_entry(&plan, "2026-10", &groceries)["assigned"],
            json!(70000),
            "{what}: Groceries' October assigned"
        );
    };
    check(&s, "after the delete");
    s.restart_on("2026-10-20");
    check(&s, "after a restart");
    assert_error(
        &s.get(&assignments_path(&plan, "2026-10", &dining)),
        404,
        "Dining's assignments after a restart",
    );
}

// ---- 18.5 and 18.6 ----

#[test]
fn spec_18_5_underfunded_can_pass_the_largest_amount() {
    // underfunded is a result, not a request amount (3.7): a target of the largest amount
    // with the most negative assigned asks for twice the largest amount.
    let s = Launch::new().today("2026-11-05").start();
    let plan = s.plan_id("Household");
    let group = id_of(&s.create_group(&plan, "Everyday"));
    let big = 1000000000000_i64;
    let mut cats = Vec::new();
    for kind in ["set_aside", "refill"] {
        let cat = id_of(&s.create_category(&plan, &group, kind));
        s.set_target(&plan, &cat, json!({"type": kind, "amount": big}));
        s.assign(&plan, "2026-11", &cat, -big);
        cats.push((cat, kind));
    }
    for (cat, kind) in &cats {
        assert_matches(
            &s.month_entry(&plan, "2026-11", cat),
            &targeted(&target(kind, big, None, "2026-11"), "2026-11-30", 2 * big),
            &format!("November's {kind} entry"),
        );
    }
    assert_eq!(
        s.month(&plan, "2026-11")["underfunded"],
        json!(4 * big),
        "18.6: November's underfunded"
    );
}

// ---- 3.11 ----

#[test]
fn spec_3_11_a_rejected_category_patch_changes_no_target() {
    let s = Launch::new().today("2026-11-05").start();
    let e = Example::new(&s);
    s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "refill", "amount": 400000, "by_date": 15}),
    );
    let months = months_between("2026-10", "2027-01");
    let before = (s.plan_snapshot(&e.plan), s.history(&e.plan, &months));
    let missing = "3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37";
    let long = "x".repeat(101);
    let path = category_path(&e.plan, &e.groceries);
    for target in [
        json!({"type": "set_aside", "amount": 300000, "start_month": "2026-12"}),
        json!({"type": "set_aside", "amount": 300000}),
        Value::Null,
    ] {
        for other in [
            json!({"name": ""}),
            json!({"name": "   "}),
            json!({"name": long}),
            json!({"name": null}),
            json!({"hidden": null}),
            json!({"hidden": "yes"}),
            json!({"group_id": missing}),
            json!({"group_id": null}),
            json!({"group_id": "ready_to_assign"}),
            json!({"note": 5}),
        ] {
            let body = merged(&other, &json!({ "target": target }));
            assert_error(&s.patch(&path, &body), 400, &format!("PATCH {body}"));
        }
    }
    assert_eq!(
        (s.plan_snapshot(&e.plan), s.history(&e.plan, &months)),
        before,
        "the rejected PATCHes changed something"
    );
}

#[test]
fn spec_3_11_concurrent_assigned_patches_keep_one_assignment_per_change() {
    // Handled one at a time, each PATCH that changes assigned adds new - old, so every
    // running total of the list is a value some PATCH sent, the list sums to assigned,
    // and no assignment is 0.
    let s = Launch::new().today("2026-11-05").start();
    let (plan, cat) = one_category(&s);
    let path = entry_path(&plan, "2026-11", &cat);
    let threads = 16;
    let per_thread = 12;
    // Values repeat across threads, so some PATCHes leave assigned as it was.
    let value = |t: i64, i: i64| ((t * 7 + i * 3) % 9) * 1000 - 2000;
    let sent: std::collections::HashSet<i64> = (0..threads)
        .flat_map(|t| (0..per_thread).map(move |i| value(t, i)))
        .collect();
    let statuses: Vec<u16> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                let (s, path) = (&s, &path);
                scope.spawn(move || {
                    (0..per_thread)
                        .map(|i| s.patch(path, &json!({"assigned": value(t, i)})).status)
                        .collect::<Vec<u16>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    assert!(
        statuses.iter().all(|&st| st == 200),
        "statuses {statuses:?}"
    );
    let list = s.assignments(&plan, "2026-11", &cat);
    let assigned = s.month_entry(&plan, "2026-11", &cat)["assigned"]
        .as_i64()
        .expect("assigned is an integer");
    let mut total = 0;
    for (n, a) in list.iter().enumerate() {
        assert_eq!(a["date"], json!("2026-11-05"), "assignment {n}: {a}");
        let amount = a["amount"].as_i64().expect("amount is an integer");
        assert_ne!(amount, 0, "assignment {n} is 0\nall: {list:?}");
        total += amount;
        assert!(
            sent.contains(&total),
            "after assignment {n}, the total {total} is no value a PATCH sent\nall: {list:?}"
        );
    }
    assert_eq!(
        total, assigned,
        "the assignments' sum and assigned\nall: {list:?}"
    );
    assert!(
        list.len() <= statuses.len(),
        "{} assignments from {} PATCHes",
        list.len(),
        statuses.len()
    );
}
