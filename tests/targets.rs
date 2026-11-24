//! SPEC 18.3: categories have targets, set and removed with `PATCH`; 18.4: a category's
//! targets over time.

use mybudget_testsuite::*;

/// The `target` of each month entry of `category` for `months`, in order.
fn targets_by_month(s: &Server, plan: &str, category: &str, months: &[&str]) -> Vec<Value> {
    months
        .iter()
        .map(|m| s.month_entry(plan, m, category)["target"].clone())
        .collect()
}

/// Asserts that each of `months` has the target paired with it in `want` (or `null`).
fn assert_targets(s: &Server, plan: &str, category: &str, want: &[(&str, Value)], what: &str) {
    let months: Vec<&str> = want.iter().map(|(m, _)| *m).collect();
    let got = targets_by_month(s, plan, category, &months);
    for ((month, want), got) in want.iter().zip(&got) {
        if want.is_null() {
            assert!(
                got.is_null(),
                "{what}: {month}'s target is {got}, expected null\nall: {got:?}"
            );
        } else {
            assert_matches(got, want, &format!("{what}: {month}'s target"));
        }
    }
}

/// Asserts that the category's current target (18.3) matches `want` (or is `null`).
fn assert_current(s: &Server, plan: &str, category: &str, want: &Value, what: &str) {
    let got = s.category(plan, category);
    assert!(
        got.as_object().is_some_and(|o| o.contains_key("target")),
        "{what}: the category has no `target`: {got}"
    );
    if want.is_null() {
        assert!(
            got["target"].is_null(),
            "{what}: current target {}",
            got["target"]
        );
    } else {
        assert_matches(&got["target"], want, &format!("{what}: current target"));
    }
}

// ---- 18.3 ----

#[test]
fn spec_18_3_example_sets_a_refill_target() {
    let s = Launch::new().today("2026-11-05").start();
    let e = Example::new(&s);
    let res = s.patch(
        &category_path(&e.plan, &e.groceries),
        &json!({"target": {"type": "refill", "amount": 400000, "by_date": 15}}),
    );
    assert_status(&res, 200, "18.3's PATCH");
    let want = e.groceries_with(target("refill", 400000, Some(15), "2026-11"));
    assert_matches(&res.json(), &want, "18.3's PATCH");
    assert_matches(&s.category(&e.plan, &e.groceries), &want, "GET Groceries");
    let groups = s.groups(&e.plan);
    assert_matches(
        &groups[1]["categories"][0],
        &want,
        "Groceries in 7.1's list",
    );
    assert_matches(
        &s.get_json(&format!("/plans/{}/category_groups/{}", e.plan, e.everyday))["categories"][0],
        &want,
        "Groceries in its group",
    );
}

#[test]
fn spec_18_3_every_category_object_has_a_target() {
    let s = Server::start();
    let b = CreditBudget::new(&s);
    let has_null_target = |c: &Value, what: &str| {
        assert_eq!(
            c.get("target"),
            Some(&Value::Null),
            "{what}: a category without a target: {c}"
        );
    };
    let made = s.create(
        &format!("/plans/{}/categories", b.plan),
        &json!({"group_id": b.group, "name": "Rent", "note": "due on the 1st"}),
    );
    has_null_target(&made, "POST /categories");
    let rent = id_of(&made);
    for id in [&b.groceries, &rent, &b.visa_payment, &b.line_payment] {
        has_null_target(&s.category(&b.plan, id), "GET a category");
    }
    for group in s.groups(&b.plan) {
        for c in group["categories"].as_array().unwrap() {
            has_null_target(c, "7.1's list");
        }
        let gid = id_of(&group);
        let got = s.get_json(&format!("/plans/{}/category_groups/{gid}", b.plan));
        for c in got["categories"].as_array().unwrap() {
            has_null_target(c, "GET a group");
        }
    }
    let patched = s.patch_ok(
        &format!("/plans/{}/category_groups/{}", b.plan, b.group),
        &json!({"hidden": true}),
    );
    for c in patched["categories"].as_array().unwrap() {
        has_null_target(c, "PATCH a group");
    }
    has_null_target(
        &s.patch_ok(&category_path(&b.plan, &rent), &json!({"note": "late"})),
        "PATCH a user category",
    );
    has_null_target(
        &s.patch_ok(
            &category_path(&b.plan, &b.visa_payment),
            &json!({"note": "pay"}),
        ),
        "PATCH a payment category",
    );
}

#[test]
fn spec_18_3_a_target_is_returned_with_all_four_fields() {
    let s = Launch::new().today("2026-11-05").start();
    let e = Example::new(&s);
    let got = s.set_target(
        &e.plan,
        &e.rent,
        json!({"type": "set_aside", "amount": 1200000}),
    );
    let want = target("set_aside", 1200000, None, "2026-11");
    assert_matches(&got["target"], &want, "PATCH with type and amount only");
    for field in ["type", "amount", "by_date", "start_month"] {
        assert!(
            got["target"]
                .as_object()
                .is_some_and(|t| t.contains_key(field)),
            "the target lacks `{field}`: {got}"
        );
    }
    let got = s.set_target(
        &e.plan,
        &e.dining,
        json!({"type": "refill", "amount": 1, "by_date": null, "start_month": "2027-04"}),
    );
    assert_matches(
        &got["target"],
        &target("refill", 1, None, "2027-04"),
        "PATCH with every field",
    );
    let got = s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "set_aside", "amount": 1000000000000_i64, "by_date": 31, "start_month": "2999-12"}),
    );
    assert_matches(
        &got["target"],
        &target("set_aside", 1000000000000, Some(31), "2999-12"),
        "PATCH with the largest values",
    );
    let got = s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "refill", "amount": 5000, "by_date": 1, "start_month": "2026-11"}),
    );
    assert_matches(
        &got["target"],
        &target("refill", 5000, Some(1), "2026-11"),
        "PATCH with by_date 1 and today's month",
    );
}

#[test]
fn spec_18_3_start_month_defaults_to_todays_month() {
    for (today, month) in [
        ("2027-01-01", "2027-01"),
        ("2026-12-31", "2026-12"),
        ("2028-02-29", "2028-02"),
    ] {
        let s = Launch::new().today(today).start();
        let (plan, cat) = one_category(&s);
        let got = s.set_target(
            &plan,
            &cat,
            json!({"type": "refill", "amount": 1000, "by_date": 3}),
        );
        assert_eq!(
            got["target"]["start_month"],
            json!(month),
            "with today {today}: {got}"
        );
    }
}

/// A plan with one group holding one category, on `s`.
fn one_category(s: &Server) -> (String, String) {
    let plan = s.plan_id("Household");
    let group = id_of(&s.create_group(&plan, "Everyday"));
    let cat = id_of(&s.create_category(&plan, &group, "Groceries"));
    (plan, cat)
}

#[test]
fn spec_18_3_a_start_month_before_todays_returns_400() {
    let s = Launch::new().today("2027-01-01").start();
    let (plan, cat) = one_category(&s);
    for start in ["2026-12", "2026-01", "1900-01"] {
        let res = s.patch_target(
            &plan,
            &cat,
            json!({"type": "set_aside", "amount": 1000, "start_month": start}),
        );
        assert_error(
            &res,
            400,
            &format!("start_month {start} with today 2027-01-01"),
        );
        assert_current(&s, &plan, &cat, &Value::Null, "after the rejected PATCH");
    }
    for start in ["2027-01", "2027-02", "2999-12"] {
        let got = s.set_target(
            &plan,
            &cat,
            json!({"type": "set_aside", "amount": 1000, "start_month": start}),
        );
        assert_eq!(got["target"]["start_month"], json!(start), "{got}");
    }
}

#[test]
fn spec_18_3_rejects_invalid_targets() {
    let s = Launch::new().today("2026-11-05").start();
    let e = Example::new(&s);
    s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "refill", "amount": 400000, "by_date": 15}),
    );
    let before = (
        s.plan_snapshot(&e.plan),
        s.month(&e.plan, "2026-11"),
        s.month(&e.plan, "2026-12"),
    );
    let base = r#""amount": 1000"#;
    let mut targets: Vec<String> = [
        r#""refill""#,
        "1",
        "true",
        "[]",
        r#"[{"type": "refill", "amount": 1000}]"#,
        r#"{"amount": 1000}"#,
        r#"{"type": "refill"}"#,
        "{}",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for ty in [
        r#"null"#,
        r#""Refill""#,
        r#""monthly""#,
        r#""""#,
        "1",
        r#"["refill"]"#,
    ] {
        targets.push(format!(r#"{{"type": {ty}, {base}}}"#));
    }
    for amount in [
        "null",
        "0",
        "-0",
        "-1",
        "-400000",
        r#""1000""#,
        "1000.0",
        "1000.5",
        "1e3",
        "1000000000001",
        "true",
    ] {
        targets.push(format!(r#"{{"type": "set_aside", "amount": {amount}}}"#));
    }
    for by_date in [
        "0", "32", "-1", "1.0", "15.5", "1e1", r#""15""#, "true", "[15]",
    ] {
        targets.push(format!(
            r#"{{"type": "refill", {base}, "by_date": {by_date}}}"#
        ));
    }
    for start in [
        "null",
        r#""2026-13""#,
        r#""2026-1""#,
        r#""26-12""#,
        r#""2026-12-01""#,
        r#""""#,
        "202612",
        r#""3000-01""#,
        r#""2026-10""#,
    ] {
        targets.push(format!(
            r#"{{"type": "refill", {base}, "start_month": {start}}}"#
        ));
    }
    let path = category_path(&e.plan, &e.groceries);
    for t in &targets {
        for body in [
            format!(r#"{{"target": {t}}}"#),
            format!(r#"{{"name": "Food", "note": "weekly", "target": {t}}}"#),
        ] {
            let res = s.request_raw("PATCH", &path, &body);
            assert_error(&res, 400, &format!("PATCH {body}"));
        }
    }
    let after = (
        s.plan_snapshot(&e.plan),
        s.month(&e.plan, "2026-11"),
        s.month(&e.plan, "2026-12"),
    );
    assert_eq!(after, before, "the rejected PATCHes changed something");
}

#[test]
fn spec_18_3_other_fields_in_a_target_are_ignored() {
    let s = Launch::new().today("2026-11-05").start();
    let e = Example::new(&s);
    let got = s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "refill", "amount": 400000, "by_date": 15, "due": "2026-11-20",
               "underfunded": "x", "end_month": "2026-12", "note": {"a": [1, null]}}),
    );
    assert_matches(
        &got["target"],
        &target("refill", 400000, Some(15), "2026-11"),
        "the target",
    );
    assert_matches(
        &s.month_entry(&e.plan, "2026-11", &e.groceries),
        &targeted(
            &target("refill", 400000, Some(15), "2026-11"),
            "2026-11-15",
            120000,
        ),
        "November's entry",
    );
    assert_matches(
        &s.month_entry(&e.plan, "2026-12", &e.groceries),
        &json!({"target": target("refill", 400000, Some(15), "2026-11")}),
        "December's entry",
    );
}

#[test]
fn spec_18_3_a_payment_category_never_takes_a_target() {
    let s = Server::start();
    let b = CreditBudget::new(&s);
    let before = (s.plan_snapshot(&b.plan), s.month(&b.plan, "2026-11"));
    let path = category_path(&b.plan, &b.visa_payment);
    for body in [
        json!({"target": {"type": "set_aside", "amount": 1000}}),
        json!({"target": null}),
        json!({"note": "pay in full", "target": null}),
        json!({"hidden": true, "target": {"type": "refill", "amount": 1000, "by_date": 2}}),
    ] {
        assert_error(
            &s.patch(&path, &body),
            400,
            &format!("PATCH Visa's payment category {body}"),
        );
    }
    assert_eq!(
        (s.plan_snapshot(&b.plan), s.month(&b.plan, "2026-11")),
        before,
        "the rejected PATCHes changed something"
    );
    assert_current(
        &s,
        &b.plan,
        &b.visa_payment,
        &Value::Null,
        "Visa's payment category",
    );
}

#[test]
fn spec_18_3_target_null_removes_the_target() {
    let s = Launch::new().today("2026-11-05").start();
    let e = Example::new(&s);
    s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "refill", "amount": 400000, "by_date": 15}),
    );
    let got = s.set_target(&e.plan, &e.groceries, Value::Null);
    assert_matches(&got, &e.groceries_with(Value::Null), "PATCH target null");
    assert!(got["target"].is_null(), "{got}");
    for month in ["2026-11", "2026-12", "2027-06"] {
        let entry = s.month_entry(&e.plan, month, &e.groceries);
        assert_matches(&entry, &no_target(), &format!("{month}'s entry"));
    }
}

#[test]
fn spec_18_3_a_target_can_be_set_with_other_fields() {
    let s = Launch::new().today("2026-11-05").start();
    let e = Example::new(&s);
    let housing = id_of(&s.create_group(&e.plan, "Housing"));
    let got = s.patch_ok(
        &category_path(&e.plan, &e.rent),
        &json!({"name": "Mortgage", "note": "fixed", "hidden": true, "group_id": housing,
                "target": {"type": "set_aside", "amount": 1200000, "by_date": 1}}),
    );
    assert_matches(
        &got,
        &json!({"id": e.rent, "group_id": housing, "name": "Mortgage", "hidden": true,
                "note": "fixed", "payment_account_id": null,
                "target": target("set_aside", 1200000, Some(1), "2026-11")}),
        "PATCH with every field",
    );
    // A PATCH without `target` keeps it.
    let got = s.patch_ok(&category_path(&e.plan, &e.rent), &json!({"name": "Rent"}));
    assert_matches(
        &got["target"],
        &target("set_aside", 1200000, Some(1), "2026-11"),
        "after a PATCH without target",
    );
}

#[test]
fn spec_3_6_creating_a_category_ignores_target() {
    // 7.5's POST doesn't define `target`; only 18.3's PATCH sets one.
    let s = Server::start();
    let (plan, _) = one_category(&s);
    let group = id_of(&s.create_group(&plan, "Bills"));
    let made = s.create(
        &format!("/plans/{plan}/categories"),
        &json!({"group_id": group, "name": "Rent",
                "target": {"type": "set_aside", "amount": 1000}}),
    );
    assert_eq!(made.get("target"), Some(&Value::Null), "{made}");
    let made = s.create(
        &format!("/plans/{plan}/categories"),
        &json!({"group_id": group, "name": "Water", "target": "not a target"}),
    );
    assert_eq!(made.get("target"), Some(&Value::Null), "{made}");
}

#[test]
fn spec_3_4_an_unknown_category_with_an_invalid_target_returns_404() {
    let s = Server::start();
    let (plan, _) = one_category(&s);
    for id in ["3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37", "ready_to_assign"] {
        assert_error(
            &s.patch_target(&plan, id, json!("not a target")),
            404,
            &format!("PATCH {id} with an invalid target"),
        );
        assert_error(
            &s.patch_target(&plan, id, json!({"type": "refill", "amount": 1000})),
            404,
            &format!("PATCH {id} with a valid target"),
        );
    }
}

// ---- 18.4 ----

#[test]
fn spec_18_4_example_a_later_target_keeps_the_earlier_one_for_its_months() {
    let s = Launch::new().today("2026-11-05").start();
    let e = Example::new(&s);
    let refill = target("refill", 400000, Some(15), "2026-11");
    s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "refill", "amount": 400000, "by_date": 15}),
    );
    let res = s.patch_target(
        &e.plan,
        &e.groceries,
        json!({"type": "set_aside", "amount": 300000, "start_month": "2026-12"}),
    );
    assert_status(&res, 200, "18.4's first PATCH");
    let set_aside = target("set_aside", 300000, None, "2026-12");
    assert_matches(
        &res.json(),
        &e.groceries_with(set_aside.clone()),
        "18.4's first PATCH",
    );
    let months = [
        ("2026-10", Value::Null),
        ("2026-11", refill.clone()),
        ("2026-12", set_aside.clone()),
        ("2027-01", set_aside.clone()),
        ("2030-06", set_aside.clone()),
    ];
    assert_targets(
        &s,
        &e.plan,
        &e.groceries,
        &months,
        "after 18.4's first PATCH",
    );

    let res = s.patch_target(
        &e.plan,
        &e.groceries,
        json!({"type": "set_aside", "amount": 300000, "start_month": "2026-10"}),
    );
    assert_error(&res, 400, "18.4's second PATCH");
    assert_targets(
        &s,
        &e.plan,
        &e.groceries,
        &months,
        "after 18.4's second PATCH",
    );
    assert_current(
        &s,
        &e.plan,
        &e.groceries,
        &set_aside,
        "after 18.4's second PATCH",
    );

    let got = s.set_target(&e.plan, &e.groceries, Value::Null);
    assert!(got["target"].is_null(), "after target null: {got}");
    assert_targets(
        &s,
        &e.plan,
        &e.groceries,
        &[
            ("2026-10", Value::Null),
            ("2026-11", Value::Null),
            ("2026-12", Value::Null),
            ("2027-01", Value::Null),
        ],
        "after target null",
    );
}

#[test]
fn spec_18_4_example_resending_the_current_target_keeps_its_start_month() {
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-11-05");
    let e = Example::new(&s);
    let body = json!({"type": "refill", "amount": 400000, "by_date": 15});
    let refill = target("refill", 400000, Some(15), "2026-11");
    s.set_target(&e.plan, &e.groceries, body.clone());
    let got = s.set_target(&e.plan, &e.groceries, body.clone());
    assert_matches(&got["target"], &refill, "sending 18.3's PATCH again");
    s.restart_on("2026-12-03");
    let got = s.set_target(&e.plan, &e.groceries, body.clone());
    assert_matches(&got["target"], &refill, "sending it again in December");
    let got = s.set_target(
        &e.plan,
        &e.groceries,
        merged(&body, &json!({"start_month": "2027-02"})),
    );
    assert_matches(
        &got["target"],
        &refill,
        "sending it with a later start_month",
    );
    assert_targets(
        &s,
        &e.plan,
        &e.groceries,
        &[
            ("2026-10", Value::Null),
            ("2026-11", refill.clone()),
            ("2026-12", refill.clone()),
            ("2027-02", refill.clone()),
        ],
        "after sending the same target again",
    );
}

#[test]
fn spec_18_4_a_target_differing_in_by_date_amount_or_type_starts_anew() {
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-09-10");
    let (plan, cat) = one_category(&s);
    s.set_target(&plan, &cat, json!({"type": "set_aside", "amount": 1000}));
    let a = target("set_aside", 1000, None, "2026-09");
    s.restart_on("2026-11-05");
    let got = s.set_target(
        &plan,
        &cat,
        json!({"type": "set_aside", "amount": 1000, "by_date": 31}),
    );
    let b = target("set_aside", 1000, Some(31), "2026-11");
    assert_matches(&got["target"], &b, "a different by_date");
    s.restart_on("2026-12-01");
    let got = s.set_target(
        &plan,
        &cat,
        json!({"type": "set_aside", "amount": 2000, "by_date": 31}),
    );
    let c = target("set_aside", 2000, Some(31), "2026-12");
    assert_matches(&got["target"], &c, "a different amount");
    s.restart_on("2027-01-15");
    let got = s.set_target(
        &plan,
        &cat,
        json!({"type": "refill", "amount": 2000, "by_date": 31}),
    );
    let d = target("refill", 2000, Some(31), "2027-01");
    assert_matches(&got["target"], &d, "a different type");
    assert_targets(
        &s,
        &plan,
        &cat,
        &[
            ("2026-08", Value::Null),
            ("2026-09", a.clone()),
            ("2026-10", a),
            ("2026-11", b),
            ("2026-12", c),
            ("2027-01", d.clone()),
            ("2027-02", d),
        ],
        "after four targets",
    );
}

#[test]
fn spec_18_4_the_same_target_starting_earlier_replaces_the_current_one() {
    let s = Launch::new().today("2026-11-05").start();
    let (plan, cat) = one_category(&s);
    let body = json!({"type": "set_aside", "amount": 1000, "by_date": 10});
    s.set_target(
        &plan,
        &cat,
        merged(&body, &json!({"start_month": "2027-01"})),
    );
    let got = s.set_target(
        &plan,
        &cat,
        merged(&body, &json!({"start_month": "2026-12"})),
    );
    let t = target("set_aside", 1000, Some(10), "2026-12");
    assert_matches(&got["target"], &t, "the same target from an earlier month");
    assert_targets(
        &s,
        &plan,
        &cat,
        &[
            ("2026-11", Value::Null),
            ("2026-12", t.clone()),
            ("2027-01", t),
        ],
        "after setting it from an earlier month",
    );
}

#[test]
fn spec_18_4_a_new_target_removes_later_ones_and_ends_the_one_before() {
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-09-10");
    let (plan, cat) = one_category(&s);
    s.set_target(&plan, &cat, json!({"type": "set_aside", "amount": 1000}));
    let a = target("set_aside", 1000, None, "2026-09");
    s.restart_on("2026-11-05");
    s.set_target(
        &plan,
        &cat,
        json!({"type": "set_aside", "amount": 2000, "start_month": "2027-01"}),
    );
    s.set_target(
        &plan,
        &cat,
        json!({"type": "set_aside", "amount": 3000, "start_month": "2027-03"}),
    );
    let three = target("set_aside", 3000, None, "2027-03");
    assert_current(&s, &plan, &cat, &three, "after three targets");
    let got = s.set_target(
        &plan,
        &cat,
        json!({"type": "refill", "amount": 4000, "start_month": "2026-12"}),
    );
    let d = target("refill", 4000, None, "2026-12");
    assert_matches(&got["target"], &d, "the target from December");
    assert_targets(
        &s,
        &plan,
        &cat,
        &[
            ("2026-08", Value::Null),
            ("2026-09", a.clone()),
            ("2026-10", a.clone()),
            ("2026-11", a),
            ("2026-12", d.clone()),
            ("2027-01", d.clone()),
            ("2027-02", d.clone()),
            ("2027-03", d.clone()),
            ("2027-04", d),
        ],
        "after setting a target from December",
    );
}

#[test]
fn spec_18_4_removing_the_target_keeps_those_before_todays_month() {
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-09-10");
    let (plan, cat) = one_category(&s);
    s.set_target(
        &plan,
        &cat,
        json!({"type": "refill", "amount": 1000, "by_date": 20}),
    );
    let a = target("refill", 1000, Some(20), "2026-09");
    s.restart_on("2026-11-05");
    s.set_target(
        &plan,
        &cat,
        json!({"type": "set_aside", "amount": 2000, "start_month": "2027-01"}),
    );
    let got = s.set_target(&plan, &cat, Value::Null);
    assert!(got["target"].is_null(), "after target null: {got}");
    assert_targets(
        &s,
        &plan,
        &cat,
        &[
            ("2026-08", Value::Null),
            ("2026-09", a.clone()),
            ("2026-10", a.clone()),
            ("2026-11", Value::Null),
            ("2026-12", Value::Null),
            ("2027-01", Value::Null),
        ],
        "after target null",
    );
    // With no current target, the same values as the ended one start anew.
    let got = s.set_target(
        &plan,
        &cat,
        json!({"type": "refill", "amount": 1000, "by_date": 20, "start_month": "2027-02"}),
    );
    let later = target("refill", 1000, Some(20), "2027-02");
    assert_matches(
        &got["target"],
        &later,
        "the ended target's values from February",
    );
    assert_targets(
        &s,
        &plan,
        &cat,
        &[
            ("2026-10", a.clone()),
            ("2026-11", Value::Null),
            ("2027-01", Value::Null),
            ("2027-02", later.clone()),
            ("2027-03", later),
        ],
        "after a target from February",
    );
    let got = s.set_target(
        &plan,
        &cat,
        json!({"type": "refill", "amount": 1000, "by_date": 20}),
    );
    let now = target("refill", 1000, Some(20), "2026-11");
    assert_matches(&got["target"], &now, "the same values from today's month");
    assert_targets(
        &s,
        &plan,
        &cat,
        &[("2026-10", a), ("2026-11", now.clone()), ("2027-02", now)],
        "after the same values from today's month",
    );
}

#[test]
fn spec_18_4_removing_a_target_that_is_not_there_changes_nothing() {
    let s = Launch::new().today("2026-11-05").start();
    let e = Example::new(&s);
    let before = (s.plan_snapshot(&e.plan), s.month(&e.plan, "2026-11"));
    let got = s.set_target(&e.plan, &e.groceries, Value::Null);
    assert_matches(&got, &e.groceries_with(Value::Null), "PATCH target null");
    assert_eq!(
        (s.plan_snapshot(&e.plan), s.month(&e.plan, "2026-11")),
        before
    );
}
