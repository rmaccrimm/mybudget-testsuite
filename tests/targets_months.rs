//! SPEC 18.5: month entries show the target that applies, when it's due and how much more to
//! assign; 18.6: each month's `underfunded`; 18.7: deleting a category deletes its targets.

use mybudget_testsuite::*;

/// The number of days in month `YYYY-MM` (Gregorian calendar).
fn days_in(month: &str) -> i64 {
    let y: i64 = month[..4].parse().unwrap();
    let m: i64 = month[5..7].parse().unwrap();
    match m {
        4 | 6 | 9 | 11 => 30,
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        _ => 31,
    }
}

/// 18.5's `due` for `by_date` in `month`.
fn due(month: &str, by_date: Option<i64>) -> String {
    let last = days_in(month);
    let day = by_date.map_or(last, |d| d.min(last));
    format!("{month}-{day:02}")
}

// ---- 18.5 ----

#[test]
fn spec_18_5_example_a_refill_target_counts_money_carried_in() {
    let s = Launch::new().today("2026-11-05").start();
    let e = Example::new(&s);
    s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "refill", "amount": 400000, "by_date": 15}),
    );
    let res = s.get(&entry_path(&e.plan, "2026-11", &e.groceries));
    assert_status(&res, 200, "GET November's Groceries");
    assert_matches(
        &res.json(),
        &json!({"category_id": e.groceries, "assigned": 0, "activity": 0, "available": 280000,
                "cash_overspending": 0, "credit_overspending": 0,
                "target": {"type": "refill", "amount": 400000, "by_date": 15, "start_month": "2026-11"},
                "due": "2026-11-15", "underfunded": 120000}),
        "18.5's example",
    );
    assert_matches(
        &s.month_entry(&e.plan, "2026-10", &e.groceries),
        &merged(
            &entry(&e.groceries, 400000, -120000, 280000, 0),
            &no_target(),
        ),
        "October's Groceries",
    );
}

#[test]
fn spec_18_5_example_a_set_aside_target_ignores_money_carried_in() {
    let s = Launch::new().today("2026-11-05").start();
    let e = Example::new(&s);
    s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "refill", "amount": 400000, "by_date": 15}),
    );
    s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "set_aside", "amount": 300000, "start_month": "2026-12"}),
    );
    assert_matches(
        &s.month_entry(&e.plan, "2026-12", &e.groceries),
        &merged(
            &entry(&e.groceries, 0, 0, 280000, 0),
            &targeted(
                &target("set_aside", 300000, None, "2026-12"),
                "2026-12-31",
                300000,
            ),
        ),
        "December's Groceries",
    );
    assert_matches(
        &s.month_entry(&e.plan, "2026-11", &e.groceries),
        &targeted(
            &target("refill", 400000, Some(15), "2026-11"),
            "2026-11-15",
            120000,
        ),
        "November's Groceries",
    );
}

#[test]
fn spec_18_5_example_by_date_31_in_february() {
    let s = Launch::new().today("2026-11-05").start();
    let e = Example::new(&s);
    s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "set_aside", "amount": 300000, "by_date": 31, "start_month": "2026-12"}),
    );
    let entry = s.month_entry(&e.plan, "2027-02", &e.groceries);
    assert_eq!(entry["due"], json!("2027-02-28"), "{entry}");
}

#[test]
fn spec_18_5_due_falls_on_by_date_or_the_months_last_day() {
    let s = Launch::new().today("2026-11-05").start();
    let plan = s.plan_id("Household");
    let group = id_of(&s.create_group(&plan, "Everyday"));
    let by_dates = [
        None,
        Some(1),
        Some(15),
        Some(28),
        Some(29),
        Some(30),
        Some(31),
    ];
    let mut cats = Vec::new();
    for by in by_dates {
        let cat = id_of(&s.create_category(&plan, &group, &format!("By {by:?}")));
        s.set_target(
            &plan,
            &cat,
            json!({"type": "set_aside", "amount": 1000, "by_date": by}),
        );
        cats.push((cat, by));
    }
    for month in [
        "2026-11", "2026-12", "2027-02", "2027-04", "2028-02", "2028-06", "2100-02", "2999-12",
    ] {
        for (cat, by) in &cats {
            let got = s.month_entry(&plan, month, cat);
            assert_eq!(
                got["due"],
                json!(due(month, *by)),
                "{month}'s due with by_date {by:?}: {got}"
            );
        }
    }
}

#[test]
fn spec_18_5_due_follows_the_calendar_from_1900() {
    // 1900 and 2100 aren't leap years; 2000 is.
    let s = Launch::new().today("1900-01-15").start();
    let plan = s.plan_id("Household");
    let group = id_of(&s.create_group(&plan, "Everyday"));
    let mut cats = Vec::new();
    for by in [None, Some(29), Some(31)] {
        let cat = id_of(&s.create_category(&plan, &group, &format!("By {by:?}")));
        let got = s.set_target(
            &plan,
            &cat,
            json!({"type": "refill", "amount": 1000, "by_date": by}),
        );
        assert_eq!(got["target"]["start_month"], json!("1900-01"), "{got}");
        cats.push((cat, by));
    }
    for month in [
        "1900-01", "1900-02", "1904-02", "2000-02", "2100-02", "2400-02",
    ] {
        for (cat, by) in &cats {
            let got = s.month_entry(&plan, month, cat);
            assert_eq!(
                got["due"],
                json!(due(month, *by)),
                "{month}'s due with by_date {by:?}: {got}"
            );
        }
    }
}

#[test]
fn spec_18_5_set_aside_underfunded_is_the_amount_less_what_is_assigned() {
    let s = Launch::new().today("2026-11-05").start();
    let b = CashBudget::new(&s);
    s.set_target(
        &b.plan,
        &b.groceries,
        json!({"type": "set_aside", "amount": 100000}),
    );
    let t = target("set_aside", 100000, None, "2026-11");
    b.assign(&s, "2026-10", &b.groceries, 500000);
    b.assign(&s, "2026-11", &b.groceries, 30000);
    b.assign(&s, "2026-12", &b.groceries, 100000);
    b.txn(&s, &b.checking, "2026-12-10", -400000, &b.groceries);
    b.assign(&s, "2027-01", &b.groceries, 150000);
    b.assign(&s, "2027-02", &b.groceries, -20000);
    assert_matches(
        &b.entry(&s, "2026-10", &b.groceries),
        &no_target(),
        "October, before the target",
    );
    for (month, underfunded) in [
        ("2026-11", 70000),
        ("2026-12", 0),
        ("2027-01", 0),
        ("2027-02", 120000),
        ("2027-03", 100000),
    ] {
        assert_matches(
            &b.entry(&s, month, &b.groceries),
            &targeted(&t, &due(month, None), underfunded),
            &format!("{month}'s Groceries"),
        );
    }
}

#[test]
fn spec_18_5_refill_underfunded_counts_carryover_but_not_spending() {
    let s = Launch::new().today("2026-11-05").start();
    let b = CashBudget::new(&s);
    s.set_target(
        &b.plan,
        &b.household,
        json!({"type": "refill", "amount": 100000, "by_date": 20}),
    );
    let t = target("refill", 100000, Some(20), "2026-11");
    b.assign(&s, "2026-10", &b.household, 30000);
    b.assign(&s, "2026-11", &b.household, 20000);
    assert_matches(
        &b.entry(&s, "2026-11", &b.household),
        &targeted(&t, "2026-11-20", 50000),
        "November before spending",
    );
    b.txn(&s, &b.checking, "2026-11-20", -45000, &b.household);
    b.txn(&s, &b.checking, "2026-12-02", -80000, &b.household);
    b.assign(&s, "2027-01", &b.household, 10000);
    b.assign(&s, "2027-02", &b.household, 95000);
    for (month, available, underfunded) in [
        // 100000 - 30000 carried in - 20000 assigned; spending doesn't count.
        ("2026-11", 5000, 50000),
        // 5000 carried in.
        ("2026-12", -75000, 95000),
        // December was overspent, so nothing is carried in.
        ("2027-01", 10000, 90000),
        ("2027-02", 105000, 0),
        ("2027-03", 105000, 0),
    ] {
        let got = b.entry(&s, month, &b.household);
        assert_eq!(
            got["available"],
            json!(available),
            "test premise: {month}: {got}"
        );
        assert_matches(
            &got,
            &targeted(&t, &due(month, Some(20)), underfunded),
            &format!("{month}'s Household"),
        );
    }
}

#[test]
fn spec_18_5_every_month_entry_has_target_due_and_underfunded() {
    let s = Launch::new().today("2026-11-05").start();
    let b = CreditBudget::new(&s);
    s.set_target(
        &b.plan,
        &b.groceries,
        json!({"type": "set_aside", "amount": 1000}),
    );
    s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-11-09", "amount": -500}),
    );
    let t = target("set_aside", 1000, None, "2026-11");
    let patched = s.assign(&b.plan, "2026-11", &b.household, 700);
    assert_matches(&patched, &no_target(), "11.2's PATCH on Household");
    let patched = s.assign(&b.plan, "2026-11", &b.groceries, 400);
    assert_matches(
        &patched,
        &targeted(&t, "2026-11-30", 600),
        "11.2's PATCH on Groceries",
    );
    let month = s.month(&b.plan, "2026-11");
    assert_matches(
        &month,
        &json!({
            "uncategorized": {"category_id": null, "activity": -500,
                              "target": null, "due": null, "underfunded": null},
            "categories": [
                merged(&zero_entry(&b.visa_payment), &no_target()),
                merged(&zero_entry(&b.line_payment), &no_target()),
                targeted(&t, "2026-11-30", 600),
                no_target(),
            ],
        }),
        "November",
    );
    for e in month["categories"].as_array().unwrap() {
        for field in ["target", "due", "underfunded"] {
            assert!(
                e.as_object().unwrap().contains_key(field),
                "an entry without `{field}`: {e}"
            );
        }
    }
    for field in ["target", "due", "underfunded"] {
        assert!(
            month["uncategorized"]
                .as_object()
                .is_some_and(|u| u.contains_key(field)),
            "uncategorized without `{field}`: {month}"
        );
    }
    assert_matches(
        &s.month_entry(&b.plan, "2026-11", &b.visa_payment),
        &no_target(),
        "GET Visa's payment category's entry",
    );
}

// ---- 18.6 ----

#[test]
fn spec_18_6_example_a_months_underfunded_sums_its_categories() {
    let s = Launch::new().today("2026-11-05").start();
    let e = Example::new(&s);
    s.set_target(
        &e.plan,
        &e.groceries,
        json!({"type": "refill", "amount": 400000, "by_date": 15}),
    );
    s.set_target(
        &e.plan,
        &e.rent,
        json!({"type": "set_aside", "amount": 1200000, "by_date": 1}),
    );
    let res = s.get(&month_path(&e.plan, "2026-11"));
    assert_status(&res, 200, "GET November");
    let rent_target = target("set_aside", 1200000, Some(1), "2026-11");
    assert_matches(
        &res.json(),
        &json!({"month": "2026-11", "underfunded": 120000, "categories": [
            targeted(&target("refill", 400000, Some(15), "2026-11"), "2026-11-15", 120000),
            merged(&entry(&e.rent, 1200000, 0, 2400000, 0), &targeted(&rent_target, "2026-11-01", 0)),
            merged(&entry(&e.dining, 0, 0, 0, 0), &no_target()),
        ]}),
        "18.6's example",
    );
    // December: Groceries is refilled from 280000 and Rent has nothing assigned.
    assert_eq!(
        s.month(&e.plan, "2026-12")["underfunded"],
        json!(120000 + 1200000),
        "December's underfunded"
    );
    assert_eq!(
        s.month(&e.plan, "2026-10")["underfunded"],
        json!(0),
        "October's underfunded, before the targets"
    );
}

#[test]
fn spec_18_6_a_month_without_targets_has_underfunded_0() {
    let s = Server::start();
    let b = CreditBudget::new(&s);
    b.assign(&s, "2026-11", &b.groceries, 5000);
    for month in ["1900-01", "2026-11", "2999-12"] {
        let got = s.month(&b.plan, month);
        assert_eq!(got["underfunded"], json!(0), "{month}: {got}");
    }
}

#[test]
fn spec_18_6_hidden_categories_count() {
    let s = Launch::new().today("2026-11-05").start();
    let b = CashBudget::new(&s);
    let bills = id_of(&s.create_group(&b.plan, "Bills"));
    let rent = id_of(&s.create_category(&b.plan, &bills, "Rent"));
    s.set_target(
        &b.plan,
        &b.groceries,
        json!({"type": "set_aside", "amount": 1000}),
    );
    s.set_target(
        &b.plan,
        &b.household,
        json!({"type": "set_aside", "amount": 2000}),
    );
    s.set_target(&b.plan, &rent, json!({"type": "refill", "amount": 4000}));
    s.patch_ok(
        &category_path(&b.plan, &b.groceries),
        &json!({"hidden": true}),
    );
    s.patch_ok(
        &format!("/plans/{}/category_groups/{bills}", b.plan),
        &json!({"hidden": true}),
    );
    assert_eq!(s.month(&b.plan, "2026-11")["underfunded"], json!(7000));
}

// ---- 18.7 ----

#[test]
fn spec_18_7_deleting_a_category_deletes_its_targets_and_not_the_others() {
    let s = Launch::new().today("2026-11-05").start();
    let b = CashBudget::new(&s);
    let dining = id_of(&s.create_category(&b.plan, &b.group, "Dining"));
    let spare = id_of(&s.create_category(&b.plan, &b.group, "Spare"));
    s.set_target(
        &b.plan,
        &b.groceries,
        json!({"type": "set_aside", "amount": 100000, "by_date": 10}),
    );
    s.set_target(
        &b.plan,
        &b.household,
        json!({"type": "refill", "amount": 50000}),
    );
    s.set_target(
        &b.plan,
        &dining,
        json!({"type": "set_aside", "amount": 30000}),
    );
    b.assign(&s, "2026-11", &dining, 10000);
    assert_eq!(
        s.month(&b.plan, "2026-11")["underfunded"],
        json!(100000 + 50000 + 20000),
        "test premise"
    );
    let groceries_target = target("set_aside", 100000, Some(10), "2026-11");

    let res = s.delete(&format!(
        "/plans/{}/categories/{dining}?reassign_to={}",
        b.plan, b.groceries
    ));
    assert_status(&res, 204, "DELETE Dining reassigning to Groceries");
    assert_matches(
        &s.category(&b.plan, &b.groceries)["target"],
        &groceries_target,
        "Groceries' target",
    );
    // Dining's 10000 now counts toward Groceries' set-aside.
    assert_matches(
        &b.entry(&s, "2026-11", &b.groceries),
        &targeted(&groceries_target, "2026-11-10", 90000),
        "November's Groceries",
    );
    assert_matches(
        &b.entry(&s, "2026-12", &b.groceries),
        &targeted(&groceries_target, "2026-12-10", 100000),
        "December's Groceries",
    );
    assert_eq!(
        s.month(&b.plan, "2026-11")["underfunded"],
        json!(90000 + 50000)
    );

    let res = s.delete(&format!(
        "/plans/{}/categories/{}?reassign_to={spare}",
        b.plan, b.household
    ));
    assert_status(&res, 204, "DELETE Household reassigning to Spare");
    assert!(
        s.category(&b.plan, &spare)["target"].is_null(),
        "Spare took a target"
    );
    for month in ["2026-11", "2026-12"] {
        assert_matches(
            &b.entry(&s, month, &spare),
            &no_target(),
            &format!("{month}'s Spare"),
        );
        assert_eq!(
            s.month(&b.plan, month)["underfunded"],
            json!(if month == "2026-11" { 90000 } else { 100000 })
        );
    }
}

#[test]
fn spec_18_7_without_reassign_to_a_deleted_categorys_target_stops_counting() {
    let s = Launch::new().today("2026-11-05").start();
    let b = CashBudget::new(&s);
    s.set_target(
        &b.plan,
        &b.groceries,
        json!({"type": "set_aside", "amount": 100000}),
    );
    s.set_target(
        &b.plan,
        &b.household,
        json!({"type": "refill", "amount": 50000}),
    );
    assert_status(
        &s.delete(&format!("/plans/{}/categories/{}", b.plan, b.groceries)),
        204,
        "DELETE Groceries",
    );
    assert_eq!(s.month(&b.plan, "2026-11")["underfunded"], json!(50000));
    assert_matches(
        &s.category(&b.plan, &b.household)["target"],
        &target("refill", 50000, None, "2026-11"),
        "Household's target",
    );
}
