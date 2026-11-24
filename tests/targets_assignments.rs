//! SPEC 18.2: every change to a month's `assigned` is kept as an assignment; 18.7: deleting a
//! category with `reassign_to` moves its assignments. And the conventions (section 3) for
//! the assignments path.

use mybudget_testsuite::*;

/// A plan with a group Everyday holding Groceries and Dining, on `s`.
fn two_categories(s: &Server) -> (String, String, String) {
    let plan = s.plan_id("Household");
    let group = id_of(&s.create_group(&plan, "Everyday"));
    let groceries = id_of(&s.create_category(&plan, &group, "Groceries"));
    let dining = id_of(&s.create_category(&plan, &group, "Dining"));
    (plan, groceries, dining)
}

/// Asserts that a category's assignments for a month are exactly `want` (dates and amounts,
/// in order).
fn assert_assignments(
    s: &Server,
    plan: &str,
    month: &str,
    category: &str,
    want: &[(&str, i64)],
    what: &str,
) {
    let want: Vec<Value> = want.iter().map(|(d, a)| assignment(d, *a)).collect();
    assert_matches(
        &Value::Array(s.assignments(plan, month, category)),
        &Value::Array(want),
        &format!("{what}: assignments for {month}"),
    );
}

// ---- 18.2 ----

#[test]
fn spec_18_2_example_assignments_keep_the_date_they_were_made() {
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-10-01");
    let e = Example::new(&s);
    s.restart_on("2026-11-20");
    let res = s.patch(
        &entry_path(&e.plan, "2026-10", &e.groceries),
        &json!({"assigned": 350000}),
    );
    assert_status(&res, 200, "PATCH Groceries' October assigned");
    assert_matches(
        &res.json(),
        &json!({"category_id": e.groceries, "assigned": 350000, "activity": -120000,
                "available": 230000, "cash_overspending": 0, "credit_overspending": 0,
                "target": null, "due": null, "underfunded": null}),
        "18.2's PATCH",
    );
    let res = s.get(&assignments_path(&e.plan, "2026-10", &e.groceries));
    assert_status(&res, 200, "GET Groceries' October assignments");
    assert!(
        res.is_json_content_type(),
        "Content-Type {:?}",
        res.content_type
    );
    assert_matches(
        &res.json(),
        &json!([{"date": "2026-10-01", "amount": 400000}, {"date": "2026-11-20", "amount": -50000}]),
        "18.2's GET",
    );
    // The rest of 11.8's assignments, made on 2026-10-01.
    assert_assignments(
        &s,
        &e.plan,
        "2026-10",
        &e.rent,
        &[("2026-10-01", 1200000)],
        "Rent",
    );
    assert_assignments(
        &s,
        &e.plan,
        "2026-11",
        &e.rent,
        &[("2026-10-01", 1200000)],
        "Rent",
    );
    assert_assignments(
        &s,
        &e.plan,
        "2026-10",
        &e.dining,
        &[("2026-10-01", 50000)],
        "Dining",
    );
    assert_assignments(&s, &e.plan, "2026-11", &e.groceries, &[], "Groceries");
}

#[test]
fn spec_18_2_each_patch_that_changes_assigned_adds_one_assignment() {
    let s = Launch::new().today("2026-11-05").start();
    let (plan, groceries, _) = two_categories(&s);
    for assigned in [100000, 250000, 250000, 0, -30000, -30000] {
        s.assign(&plan, "2026-11", &groceries, assigned);
    }
    let day = "2026-11-05";
    assert_assignments(
        &s,
        &plan,
        "2026-11",
        &groceries,
        &[(day, 100000), (day, 150000), (day, -250000), (day, -30000)],
        "after six PATCHes, two of them repeating the amount before",
    );
    assert_eq!(
        s.month_entry(&plan, "2026-11", &groceries)["assigned"],
        json!(-30000),
        "the month entry's assigned"
    );
    assert_eq!(
        s.month(&plan, "2026-11")["assigned"],
        json!(-30000),
        "the month's assigned"
    );
}

#[test]
fn spec_18_2_a_patch_that_leaves_assigned_as_it_was_makes_none() {
    let s = Server::start();
    let (plan, groceries, _) = two_categories(&s);
    let path = entry_path(&plan, "2026-11", &groceries);
    s.assign(&plan, "2026-11", &groceries, 0);
    let res = s.request_raw("PATCH", &path, r#"{"assigned": -0}"#);
    assert_status(&res, 200, "PATCH assigned -0");
    s.patch_ok(&path, &json!({}));
    s.patch_ok(&path, &json!({"note": "not a month entry field"}));
    assert_assignments(
        &s,
        &plan,
        "2026-11",
        &groceries,
        &[],
        "after PATCHes leaving 0",
    );
    s.assign(&plan, "2026-11", &groceries, 5000);
    s.patch_ok(&path, &json!({}));
    s.assign(&plan, "2026-11", &groceries, 5000);
    assert_assignments(
        &s,
        &plan,
        "2026-11",
        &groceries,
        &[(DEFAULT_TODAY, 5000)],
        "after PATCHes leaving 5000",
    );
}

#[test]
fn spec_18_2_assignments_are_listed_in_the_order_they_were_made() {
    // Today can move back as well as forward; the list keeps the order of making.
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-11-20");
    let (plan, groceries, dining) = two_categories(&s);
    s.assign(&plan, "2026-10", &groceries, 1000);
    s.restart_on("2026-10-01");
    s.assign(&plan, "2026-10", &dining, 7000);
    s.assign(&plan, "2026-10", &groceries, 3000);
    s.restart_on("2026-10-15");
    s.assign(&plan, "2026-10", &groceries, 2000);
    s.assign(&plan, "2026-10", &groceries, 2500);
    assert_assignments(
        &s,
        &plan,
        "2026-10",
        &groceries,
        &[
            ("2026-11-20", 1000),
            ("2026-10-01", 2000),
            ("2026-10-15", -1000),
            ("2026-10-15", 500),
        ],
        "Groceries",
    );
    assert_assignments(
        &s,
        &plan,
        "2026-10",
        &dining,
        &[("2026-10-01", 7000)],
        "Dining",
    );
}

#[test]
fn spec_18_2_each_month_lists_only_its_own_assignments() {
    let s = Launch::new().today("2026-11-05").start();
    let (plan, groceries, dining) = two_categories(&s);
    s.assign(&plan, "2026-10", &groceries, 1000);
    s.assign(&plan, "2026-11", &groceries, 2000);
    s.assign(&plan, "2027-01", &groceries, 3000);
    s.assign(&plan, "2026-10", &dining, 4000);
    let day = "2026-11-05";
    for (month, want) in [
        ("1900-01", vec![]),
        ("2026-09", vec![]),
        ("2026-10", vec![(day, 1000)]),
        ("2026-11", vec![(day, 2000)]),
        ("2026-12", vec![]),
        ("2027-01", vec![(day, 3000)]),
        ("2999-12", vec![]),
    ] {
        assert_assignments(&s, &plan, month, &groceries, &want, "Groceries");
    }
    assert_assignments(&s, &plan, "2026-10", &dining, &[(day, 4000)], "Dining");
    assert_assignments(&s, &plan, "2026-11", &dining, &[], "Dining");
}

#[test]
fn spec_18_2_an_empty_month_lists_no_assignments() {
    let s = Server::start();
    let b = CreditBudget::new(&s);
    for category in [&b.groceries, &b.visa_payment] {
        for month in ["1900-01", "2026-11", "2999-12"] {
            let res = s.get(&assignments_path(&b.plan, month, category));
            assert_status(&res, 200, &format!("GET assignments for {month}"));
            assert!(
                res.is_json_content_type(),
                "Content-Type {:?}",
                res.content_type
            );
            assert_eq!(res.json(), json!([]), "assignments for {month}");
        }
    }
}

#[test]
fn spec_18_2_payment_categories_have_assignments() {
    let s = Launch::new().today("2026-10-20").start();
    let b = CreditBudget::new(&s);
    s.assign(&b.plan, "2026-10", &b.visa_payment, 200000);
    s.assign(&b.plan, "2026-10", &b.visa_payment, 150000);
    s.assign(&b.plan, "2026-11", &b.line_payment, -1000);
    assert_assignments(
        &s,
        &b.plan,
        "2026-10",
        &b.visa_payment,
        &[("2026-10-20", 200000), ("2026-10-20", -50000)],
        "Visa's payment category",
    );
    assert_assignments(
        &s,
        &b.plan,
        "2026-11",
        &b.line_payment,
        &[("2026-10-20", -1000)],
        "Credit Line's payment category",
    );
}

#[test]
fn spec_18_2_assignment_amounts_may_pass_the_request_limit() {
    // An assignment is the change in assigned, which can be twice the largest amount.
    let s = Server::start();
    let (plan, groceries, _) = two_categories(&s);
    s.assign(&plan, "2026-11", &groceries, -1000000000000);
    s.assign(&plan, "2026-11", &groceries, 1000000000000);
    assert_assignments(
        &s,
        &plan,
        "2026-11",
        &groceries,
        &[
            (DEFAULT_TODAY, -1000000000000),
            (DEFAULT_TODAY, 2000000000000),
        ],
        "Groceries",
    );
}

#[test]
fn spec_18_2_ready_to_assign_has_no_assignments_path() {
    let s = Server::start();
    let (plan, _, _) = two_categories(&s);
    assert_error(
        &s.get(&assignments_path(&plan, "2026-11", "ready_to_assign")),
        404,
        "GET ready_to_assign's assignments",
    );
}

#[test]
fn spec_18_2_assignments_of_a_category_that_does_not_exist_return_404() {
    let s = Server::start();
    let b = CreditBudget::new(&s);
    let missing = "3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37";
    assert_error(
        &s.get(&assignments_path(&b.plan, "2026-11", missing)),
        404,
        "GET assignments of an unknown category",
    );
    assert_error(
        &s.get(&assignments_path(missing, "2026-11", &b.groceries)),
        404,
        "GET assignments in an unknown plan",
    );
    // An account's payment category goes with it (5.9).
    let card = Card::from(&s.add_account(&b.plan, "Store Card", "creditCard", 0));
    s.assign(&b.plan, "2026-11", &card.payment, 5000);
    assert_status(
        &s.delete(&format!("/plans/{}/accounts/{}", b.plan, card.id)),
        204,
        "DELETE Store Card",
    );
    assert_error(
        &s.get(&assignments_path(&b.plan, "2026-11", &card.payment)),
        404,
        "GET assignments of a deleted account's payment category",
    );
}

#[test]
fn spec_4_5_another_plans_category_has_no_assignments_path() {
    let s = Server::start();
    let (plan, groceries, _) = two_categories(&s);
    s.assign(&plan, "2026-11", &groceries, 5000);
    let other = s.plan_id("Other");
    assert_error(
        &s.get(&assignments_path(&other, "2026-11", &groceries)),
        404,
        "GET another plan's category's assignments",
    );
}

#[test]
fn spec_13_4_a_deleted_categorys_assignments_path_returns_404() {
    let s = Server::start();
    let (plan, groceries, dining) = two_categories(&s);
    s.assign(&plan, "2026-11", &dining, 5000);
    assert_status(
        &s.delete(&format!(
            "/plans/{plan}/categories/{dining}?reassign_to={groceries}"
        )),
        204,
        "DELETE Dining",
    );
    assert_error(
        &s.get(&assignments_path(&plan, "2026-11", &dining)),
        404,
        "GET deleted Dining's assignments",
    );
}

#[test]
fn spec_3_8_assignments_path_with_a_bad_month_returns_400() {
    let s = Server::start();
    let (plan, groceries, _) = two_categories(&s);
    for month in [
        "2026-13",
        "2026-00",
        "2026-1",
        "26-11",
        "1899-12",
        "3000-01",
        "2026-11-01",
        "abc",
    ] {
        assert_error(
            &s.get(&assignments_path(&plan, month, &groceries)),
            400,
            &format!("GET assignments for month {month:?}"),
        );
    }
}

#[test]
fn spec_3_4_assignments_path_takes_only_get_and_head() {
    let s = Server::start();
    let (plan, groceries, _) = two_categories(&s);
    s.assign(&plan, "2026-11", &groceries, 5000);
    let path = assignments_path(&plan, "2026-11", &groceries);
    for method in ["POST", "PATCH", "PUT", "DELETE"] {
        let res = s.request_bytes(method, &path, Some(br#"{"amount": 1000}"#.to_vec()));
        assert_error(&res, 405, &format!("{method} assignments"));
    }
    // 405 wins over 404 (3.4).
    let missing = assignments_path(&plan, "2026-11", "3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37");
    assert_error(
        &s.request_bytes("POST", &missing, Some(b"{}".to_vec())),
        405,
        "POST assignments of an unknown category",
    );
    let res = s.head(&path);
    assert_status(&res, 200, "HEAD assignments");
    assert!(res.body.is_empty(), "HEAD has a body: {:?}", res.text());
    assert_assignments(
        &s,
        &plan,
        "2026-11",
        &groceries,
        &[(DEFAULT_TODAY, 5000)],
        "after the other methods",
    );
}

#[test]
fn spec_3_11_a_rejected_assigned_patch_makes_no_assignment() {
    let s = Server::start();
    let (plan, groceries, _) = two_categories(&s);
    s.assign(&plan, "2026-11", &groceries, 5000);
    let path = entry_path(&plan, "2026-11", &groceries);
    for body in [
        r#"{"assigned": null}"#,
        r#"{"assigned": "6000"}"#,
        r#"{"assigned": 6000.5}"#,
        r#"{"assigned": 6e3}"#,
        r#"{"assigned": 1000000000001}"#,
        r#"{"assigned": true}"#,
        r#"[6000]"#,
    ] {
        assert_error(
            &s.request_raw("PATCH", &path, body),
            400,
            &format!("PATCH {body}"),
        );
    }
    assert_assignments(
        &s,
        &plan,
        "2026-11",
        &groceries,
        &[(DEFAULT_TODAY, 5000)],
        "after rejected PATCHes",
    );
}

// ---- 18.7 (and 13.3) ----

#[test]
fn spec_18_7_reassigned_assignments_keep_their_dates_amounts_and_order() {
    let dir = DataDir::new();
    let mut s = dir.start_on("2026-10-01");
    let (plan, groceries, dining) = two_categories(&s);
    s.assign(&plan, "2026-10", &dining, 30000);
    s.assign(&plan, "2026-10", &groceries, 40000);
    s.restart_on("2026-10-10");
    s.assign(&plan, "2026-10", &groceries, 50000);
    s.assign(&plan, "2026-11", &dining, 5000);
    s.assign(&plan, "2026-10", &dining, 20000);
    s.restart_on("2026-10-03");
    s.assign(&plan, "2026-10", &groceries, 45000);
    let res = s.delete(&format!(
        "/plans/{plan}/categories/{dining}?reassign_to={groceries}"
    ));
    assert_status(&res, 204, "DELETE Dining reassigning to Groceries");
    assert_assignments(
        &s,
        &plan,
        "2026-10",
        &groceries,
        &[
            ("2026-10-01", 30000),
            ("2026-10-01", 40000),
            ("2026-10-10", 10000),
            ("2026-10-10", -10000),
            ("2026-10-03", -5000),
        ],
        "Groceries after taking Dining's",
    );
    assert_assignments(
        &s,
        &plan,
        "2026-11",
        &groceries,
        &[("2026-10-10", 5000)],
        "Groceries after taking Dining's",
    );
    // 13.3's sum, and later changes count from it.
    assert_eq!(
        s.month_entry(&plan, "2026-10", &groceries)["assigned"],
        json!(65000)
    );
    s.assign(&plan, "2026-10", &groceries, 70000);
    let all = s.assignments(&plan, "2026-10", &groceries);
    assert_matches(
        all.last().unwrap(),
        &assignment("2026-10-03", 5000),
        "the assignment after the delete",
    );
    assert_eq!(all.len(), 6, "{all:?}");
}

#[test]
fn spec_18_7_assignments_that_cancel_out_move_too() {
    let s = Launch::new().today("2026-11-05").start();
    let (plan, groceries, dining) = two_categories(&s);
    s.assign(&plan, "2026-11", &groceries, 1000);
    s.assign(&plan, "2026-11", &dining, 50000);
    s.assign(&plan, "2026-11", &dining, 0);
    let res = s.delete(&format!(
        "/plans/{plan}/categories/{dining}?reassign_to={groceries}"
    ));
    assert_status(&res, 204, "DELETE Dining reassigning to Groceries");
    let day = "2026-11-05";
    assert_assignments(
        &s,
        &plan,
        "2026-11",
        &groceries,
        &[(day, 1000), (day, 50000), (day, -50000)],
        "Groceries",
    );
    assert_eq!(
        s.month_entry(&plan, "2026-11", &groceries)["assigned"],
        json!(1000)
    );
}

#[test]
fn spec_18_7_without_reassign_to_the_other_categories_keep_their_assignments() {
    let s = Launch::new().today("2026-11-05").start();
    let (plan, groceries, dining) = two_categories(&s);
    s.assign(&plan, "2026-11", &groceries, 1000);
    s.assign(&plan, "2026-11", &dining, 2000);
    assert_status(
        &s.delete(&format!("/plans/{plan}/categories/{dining}")),
        204,
        "DELETE Dining",
    );
    assert_assignments(
        &s,
        &plan,
        "2026-11",
        &groceries,
        &[("2026-11-05", 1000)],
        "Groceries",
    );
    assert_eq!(s.month(&plan, "2026-11")["assigned"], json!(1000));
}
