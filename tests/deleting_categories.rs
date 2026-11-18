//! SPEC 13: deleting categories, with and without `reassign_to`, and how sections 3, 4.5
//! and 7.8 apply to it.

use mybudget_testsuite::*;

const RTA: &str = "ready_to_assign";

fn category_url(plan: &str, id: &str) -> String {
    format!("/plans/{plan}/categories/{id}")
}

fn group_url(plan: &str, id: &str) -> String {
    format!("/plans/{plan}/category_groups/{id}")
}

/// `DELETE` a category without `reassign_to`.
fn delete_category(server: &Server, plan: &str, id: &str) -> Response {
    server.delete(&category_url(plan, id))
}

/// `DELETE` a category with `?reassign_to={to}`.
fn delete_reassigning(server: &Server, plan: &str, id: &str, to: &str) -> Response {
    server.delete(&format!("{}?reassign_to={to}", category_url(plan, id)))
}

/// Asserts a `204` with no body (3.3).
fn assert_deleted(res: &Response, what: &str) {
    assert_status(res, 204, what);
    assert!(
        res.body.is_empty(),
        "{what}: 204 with a body {:?}",
        res.text()
    );
}

/// A month's figures other than `categories` (11.6), for a plan without credit accounts.
#[allow(clippy::too_many_arguments)]
fn figures(
    month: &str,
    income: i64,
    assigned: i64,
    activity: i64,
    cos_last: i64,
    left_over: i64,
    in_future: i64,
    ready: i64,
) -> Value {
    json!({"month": month, "income": income, "cash_advances": 0, "assigned": assigned, "activity": activity,
           "cash_overspending_last_month": cos_last, "left_over_from_last_month": left_over,
           "assigned_in_future": in_future, "ready_to_assign": ready})
}

/// A month: its figures and its category entries.
fn month_of(figures: Value, categories: Vec<Value>) -> Value {
    merged(&figures, &json!({ "categories": categories }))
}

/// The ids of a month's category entries, in order.
fn month_category_ids(server: &Server, plan: &str, month: &str) -> Vec<String> {
    let m = server.month(plan, month);
    let entries = m["categories"]
        .as_array()
        .unwrap_or_else(|| panic!("`categories` isn't an array: {m}"));
    entries
        .iter()
        .map(|e| str_field(e, "category_id"))
        .collect()
}

/// The category ids of each group in 7.1's list, in order.
fn listed_category_ids(server: &Server, plan: &str) -> Vec<Vec<String>> {
    server
        .groups(plan)
        .iter()
        .map(|g| {
            ids_of(
                g["categories"]
                    .as_array()
                    .unwrap_or_else(|| panic!("no `categories` array: {g}")),
            )
        })
        .collect()
}

/// `value` with every `category_id` field equal to `from` set to `to`, at every depth.
fn recategorized(value: &Value, from: &str, to: &str) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    if k == "category_id" && v.as_str() == Some(from) {
                        (k.clone(), json!(to))
                    } else {
                        (k.clone(), recategorized(v, from, to))
                    }
                })
                .collect(),
        ),
        Value::Array(items) => {
            Value::Array(items.iter().map(|v| recategorized(v, from, to)).collect())
        }
        other => other.clone(),
    }
}

/// 11.8's plan, which 13.2 and 13.3 use.
struct Example {
    plan: String,
    groceries: String,
    rent: String,
    dining: String,
    /// The 120.00 spent on Groceries.
    shop: String,
    /// The 80.00 spent on Dining.
    dinner: String,
}

fn example(server: &Server) -> Example {
    let plan = server.plan_id("Household");
    let checking = id_of(&server.create_account(
        &plan,
        &json!({"name": "Checking", "type": "checking", "starting_balance": 3000000, "starting_date": "2026-10-01"}),
    ));
    let group = id_of(&server.create_group(&plan, "Everyday"));
    let groceries = id_of(&server.create_category(&plan, &group, "Groceries"));
    let rent = id_of(&server.create_category(&plan, &group, "Rent"));
    let dining = id_of(&server.create_category(&plan, &group, "Dining"));
    server.assign(&plan, "2026-10", &groceries, 400000);
    server.assign(&plan, "2026-10", &rent, 1200000);
    server.assign(&plan, "2026-10", &dining, 50000);
    server.assign(&plan, "2026-11", &rent, 1200000);
    let spend = |date: &str, amount: i64, category: &str| {
        id_of(&server.create_transaction(
            &plan,
            &json!({"account_id": checking, "date": date, "amount": amount, "category_id": category}),
        ))
    };
    let shop = spend("2026-10-04", -120000, &groceries);
    let dinner = spend("2026-10-11", -80000, &dining);
    Example {
        plan,
        groceries,
        rent,
        dining,
        shop,
        dinner,
    }
}

/// Everything the plan's list endpoints return, and its months for October and November.
fn snapshot(server: &Server, plan: &str) -> Value {
    json!({
        "lists": server.plan_snapshot(plan),
        "october": server.month(plan, "2026-10"),
        "november": server.month(plan, "2026-11"),
    })
}

// ---- 3.1 ----

#[test]
fn spec_3_1_category_delete_errors_are_json() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    b.txn(&server, &b.checking, "2026-10-04", -1000, &b.household);
    for (what, status, res) in [
        (
            "in use",
            409,
            delete_category(&server, &b.plan, &b.household),
        ),
        (
            "bad reassign_to",
            400,
            delete_reassigning(&server, &b.plan, &b.household, "nope"),
        ),
        (
            "payment category",
            400,
            delete_category(&server, &b.plan, &b.visa_payment),
        ),
        (
            "missing category",
            404,
            delete_category(&server, &b.plan, "no-such-category"),
        ),
        (
            "ready_to_assign",
            404,
            delete_category(&server, &b.plan, RTA),
        ),
    ] {
        assert_status(&res, status, what);
        assert!(
            res.is_json_content_type(),
            "{what}: Content-Type {:?}",
            res.content_type
        );
        res.json();
    }
}

// ---- 3.2 ----

#[test]
fn spec_3_2_category_delete_errors_have_an_error_body() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    b.txn(&server, &b.checking, "2026-10-04", -1000, &b.household);
    assert_error(
        &delete_category(&server, &b.plan, &b.household),
        409,
        "in use",
    );
    assert_error(
        &delete_reassigning(&server, &b.plan, &b.household, "nope"),
        400,
        "bad reassign_to",
    );
    assert_error(
        &delete_reassigning(&server, &b.plan, &b.groceries, &b.groceries),
        400,
        "reassign_to itself",
    );
    assert_error(
        &delete_category(&server, &b.plan, &b.visa_payment),
        400,
        "payment category",
    );
    assert_error(
        &delete_category(&server, &b.plan, "no-such-category"),
        404,
        "missing category",
    );
    assert_error(
        &delete_category(&server, &b.plan, RTA),
        404,
        "ready_to_assign",
    );
    assert_error(
        &server.delete(&category_url("no-such-plan", &b.groceries)),
        404,
        "missing plan",
    );
}

// ---- 3.3 ----

#[test]
fn spec_3_3_category_deletes_return_204_without_body() {
    let server = Server::start();
    let ex = example(&server);
    // Unused, without reassign_to.
    assert_deleted(&delete_category(&server, &ex.plan, &ex.rent), "DELETE Rent");
    // In use, with reassign_to.
    assert_deleted(
        &delete_reassigning(&server, &ex.plan, &ex.dining, &ex.groceries),
        "DELETE Dining",
    );
    // Unused, with reassign_to.
    let group = str_field(
        &server.get_json(&category_url(&ex.plan, &ex.groceries)),
        "group_id",
    );
    let spare = id_of(&server.create_category(&ex.plan, &group, "Spare"));
    assert_deleted(
        &delete_reassigning(&server, &ex.plan, &spare, &ex.groceries),
        "DELETE Spare",
    );
}

// ---- 3.4 ----

#[test]
fn spec_3_4_category_delete_not_found_wins_over_bad_reassign_to() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let other = CashBudget::new(&server);
    b.txn(&server, &b.checking, "2026-10-04", -1000, &b.household);
    let gone = id_of(&server.create_category(&b.plan, &b.group, "Gone"));
    assert_deleted(&delete_category(&server, &b.plan, &gone), "DELETE Gone");
    let before = (snapshot(&server, &b.plan), snapshot(&server, &other.plan));
    for (what, path) in [
        (
            "missing category",
            category_url(&b.plan, "no-such-category"),
        ),
        ("deleted category", category_url(&b.plan, &gone)),
        ("ready_to_assign", category_url(&b.plan, RTA)),
        (
            "another plan's category",
            category_url(&b.plan, &other.household),
        ),
        ("missing plan", category_url("no-such-plan", &b.household)),
    ] {
        for to in ["nope", "", RTA, gone.as_str()] {
            let res = server.delete(&format!("{path}?reassign_to={to}"));
            assert_error(&res, 404, &format!("{what}, reassign_to={to:?}"));
        }
    }
    assert_eq!(
        (snapshot(&server, &b.plan), snapshot(&server, &other.plan)),
        before,
        "a 404 changed something"
    );
}

#[test]
fn spec_3_4_category_delete_bad_reassign_to_wins_over_conflict() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let other = CashBudget::new(&server);
    b.txn(&server, &b.checking, "2026-10-04", -1000, &b.household);
    b.txn(&server, &b.visa, "2026-10-05", -2000, &b.household);
    let before = snapshot(&server, &b.plan);
    for to in [
        "nope",
        "",
        RTA,
        b.household.as_str(),
        b.visa_payment.as_str(),
        other.groceries.as_str(),
        b.group.as_str(),
    ] {
        let res = delete_reassigning(&server, &b.plan, &b.household, to);
        assert_error(&res, 400, &format!("in-use category, reassign_to={to:?}"));
    }
    assert_eq!(snapshot(&server, &b.plan), before, "a 400 changed the plan");
}

// ---- 3.5 ----

#[test]
fn spec_3_5_repeated_reassign_to_checks_every_value_and_uses_the_last() {
    let server = Server::start();
    let ex = example(&server);
    let (g, r, d) = (&ex.groceries, &ex.rent, &ex.dining);
    let before = snapshot(&server, &ex.plan);
    for query in [
        format!("reassign_to={g}&reassign_to=nope"),
        format!("reassign_to=nope&reassign_to={g}"),
        format!("reassign_to={g}&reassign_to="),
        format!("reassign_to=&reassign_to={g}"),
        format!("reassign_to={d}&reassign_to={g}"),
        format!("reassign_to={g}&reassign_to={RTA}"),
    ] {
        let res = server.delete(&format!("{}?{query}", category_url(&ex.plan, d)));
        assert_error(&res, 400, &format!("DELETE Dining?{query}"));
    }
    assert_eq!(
        snapshot(&server, &ex.plan),
        before,
        "a 400 changed the plan"
    );

    let res = server.delete(&format!(
        "{}?reassign_to={r}&reassign_to={g}",
        category_url(&ex.plan, d)
    ));
    assert_deleted(&res, "DELETE Dining?reassign_to=Rent&reassign_to=Groceries");
    assert_eq!(
        server.transaction(&ex.plan, &ex.dinner)["category_id"],
        json!(g),
        "the last reassign_to counts"
    );
    assert_matches(
        &server.month_entry(&ex.plan, "2026-10", g),
        &entry(g, 450000, -200000, 250000, 0),
        "Groceries took Dining's",
    );
    assert_matches(
        &server.month_entry(&ex.plan, "2026-10", r),
        &entry(r, 1200000, 0, 1200000, 0),
        "Rent took nothing",
    );
}

#[test]
fn spec_3_5_deleted_category_ids_are_not_reused() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    assert_deleted(
        &delete_category(&server, &b.plan, &b.household),
        "DELETE Household",
    );
    for i in 0..20 {
        let group = id_of(&server.create_group(&b.plan, &format!("Group {i}")));
        let category = id_of(&server.create_category(&b.plan, &b.group, &format!("Category {i}")));
        let payee = id_of(&server.create_payee(&b.plan, &format!("Payee {i}")));
        for id in [group, category, payee] {
            assert_ne!(id, b.household, "a deleted category's id was reused");
        }
    }
    assert_error(
        &server.get(&category_url(&b.plan, &b.household)),
        404,
        "GET deleted Household",
    );
}

// ---- 3.6 ----

#[test]
fn spec_3_6_category_delete_ignores_undefined_query_parameters() {
    let server = Server::start();
    let ex = example(&server);
    let g = &ex.groceries;
    for query in [
        format!("reassign={g}"),
        format!("reassign_to_id={g}"),
        format!("category_id={g}"),
        "force=true".to_owned(),
    ] {
        let res = server.delete(&format!("{}?{query}", category_url(&ex.plan, &ex.dining)));
        assert_error(&res, 409, &format!("DELETE Dining?{query}"));
    }
    let res = server.delete(&format!(
        "{}?force=true&reassign=nope",
        category_url(&ex.plan, &ex.rent)
    ));
    assert_deleted(&res, "DELETE Rent with undefined parameters");
    let res = server.delete(&format!(
        "{}?x=1&reassign_to={g}&y=",
        category_url(&ex.plan, &ex.dining)
    ));
    assert_deleted(
        &res,
        "DELETE Dining with reassign_to among undefined parameters",
    );
    assert_eq!(
        server.transaction(&ex.plan, &ex.dinner)["category_id"],
        json!(g)
    );
}

// ---- 3.11 ----

#[test]
fn spec_3_11_rejected_category_deletes_change_nothing() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let other = CashBudget::new(&server);
    let dining = id_of(&server.create_category(&b.plan, &b.group, "Dining"));
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.txn(&server, &b.checking, "2026-10-04", -8000, &dining);
    b.txn(&server, &b.visa, "2026-10-05", -6000, &dining);
    b.assign(&server, "2026-10", &dining, 5000);
    b.assign(&server, "2026-10", &b.groceries, 1000);
    b.assign(&server, "2026-11", &b.visa_payment, 300);
    other.assign(&server, "2026-10", &other.groceries, 700);
    let before = (snapshot(&server, &b.plan), snapshot(&server, &other.plan));
    let dining_url = category_url(&b.plan, &dining);
    for (path, status) in [
        (dining_url.clone(), 409),
        (format!("{dining_url}?reassign_to=nope"), 400),
        (format!("{dining_url}?reassign_to={dining}"), 400),
        (format!("{dining_url}?reassign_to={}", b.visa_payment), 400),
        (format!("{dining_url}?reassign_to={}", other.groceries), 400),
        (format!("{dining_url}?reassign_to={RTA}"), 400),
        (category_url(&b.plan, &b.visa_payment), 400),
        (
            format!(
                "{}?reassign_to={}",
                category_url(&b.plan, &b.visa_payment),
                b.groceries
            ),
            400,
        ),
        (
            format!("{}?reassign_to={}", category_url(&b.plan, RTA), b.groceries),
            404,
        ),
        (
            format!(
                "{}?reassign_to={}",
                category_url(&b.plan, "nope"),
                b.groceries
            ),
            404,
        ),
        (category_url(&b.plan, &other.groceries), 404),
        (
            format!(
                "{}?reassign_to={}",
                category_url(&b.plan, &other.household),
                b.groceries
            ),
            404,
        ),
    ] {
        assert_error(&server.delete(&path), status, &format!("DELETE {path}"));
        assert_eq!(
            (snapshot(&server, &b.plan), snapshot(&server, &other.plan)),
            before,
            "DELETE {path} ({status}) changed something"
        );
    }
}

// ---- 4.5 ----

#[test]
fn spec_4_5_deleting_another_plans_category_returns_404() {
    let server = Server::start();
    let a = CashBudget::new(&server);
    let b = CashBudget::new(&server);
    b.assign(&server, "2026-10", &b.groceries, 1000);
    let before = (snapshot(&server, &a.plan), snapshot(&server, &b.plan));
    for query in [
        "".to_owned(),
        format!("?reassign_to={}", a.household),
        format!("?reassign_to={}", b.household),
    ] {
        let path = format!("{}{query}", category_url(&a.plan, &b.groceries));
        assert_error(&server.delete(&path), 404, &format!("DELETE {path}"));
    }
    assert_eq!(
        (snapshot(&server, &a.plan), snapshot(&server, &b.plan)),
        before,
        "a 404 changed something"
    );
    server.get_json(&category_url(&b.plan, &b.groceries));
}

// ---- 7.8 ----

#[test]
fn spec_7_8_hidden_categories_can_be_deleted_and_reassigned_to() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let secret = id_of(&server.create_group(&b.plan, "Secret"));
    server.patch_ok(&group_url(&b.plan, &secret), &json!({"hidden": true}));
    let stash = id_of(&server.create_category(&b.plan, &secret, "Stash"));
    server.patch_ok(&category_url(&b.plan, &stash), &json!({"hidden": true}));
    server.patch_ok(
        &category_url(&b.plan, &b.groceries),
        &json!({"hidden": true}),
    );
    let txn = id_of(&b.txn(&server, &b.checking, "2026-10-04", -1000, &stash));
    b.assign(&server, "2026-10", &stash, 5000);

    assert_error(
        &delete_category(&server, &b.plan, &stash),
        409,
        "DELETE hidden Stash in use",
    );
    assert_deleted(
        &delete_reassigning(&server, &b.plan, &stash, &b.groceries),
        "DELETE Stash onto hidden Groceries",
    );
    assert_eq!(
        server.transaction(&b.plan, &txn)["category_id"],
        json!(b.groceries)
    );
    assert_matches(
        &b.entry(&server, "2026-10", &b.groceries),
        &entry(&b.groceries, 5000, -1000, 4000, 0),
        "Groceries",
    );

    let spare = id_of(&server.create_category(&b.plan, &secret, "Spare"));
    server.patch_ok(&category_url(&b.plan, &spare), &json!({"hidden": true}));
    assert_deleted(
        &delete_category(&server, &b.plan, &spare),
        "DELETE hidden Spare",
    );
}

// ---- 13.1 ----

#[test]
fn spec_13_1_deletes_an_unused_user_category() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let groceries = spec_fields(&server.get_json(&category_url(&b.plan, &b.groceries)));
    assert_deleted(
        &delete_category(&server, &b.plan, &b.household),
        "DELETE Household",
    );
    assert_error(
        &server.get(&category_url(&b.plan, &b.household)),
        404,
        "GET deleted Household",
    );
    assert_eq!(
        spec_fields(&server.get_json(&category_url(&b.plan, &b.groceries))),
        groceries,
        "Groceries changed"
    );
    assert_eq!(
        listed_category_ids(&server, &b.plan),
        vec![vec![], vec![b.groceries.clone()]]
    );
}

#[test]
fn spec_13_1_deleting_a_payment_category_returns_400() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    b.assign(&server, "2026-10", &b.visa_payment, 25000);
    b.assign(&server, "2026-10", &b.groceries, 10000);
    let before = snapshot(&server, &b.plan);
    for payment in [&b.visa_payment, &b.line_payment] {
        for query in [
            "".to_owned(),
            format!("?reassign_to={}", b.groceries),
            format!("?reassign_to={}", b.household),
            "?reassign_to=nope".to_owned(),
        ] {
            let path = format!("{}{query}", category_url(&b.plan, payment));
            assert_error(&server.delete(&path), 400, &format!("DELETE {path}"));
        }
    }
    assert_eq!(
        snapshot(&server, &b.plan),
        before,
        "a rejected DELETE changed the plan"
    );
    assert_eq!(
        str_field(&server.account(&b.plan, &b.visa.id), "payment_category_id"),
        b.visa_payment
    );
    assert_matches(
        &b.entry(&server, "2026-10", &b.visa_payment),
        &credit_entry(&b.visa_payment, 25000, 0, 25000, 0, 0),
        "Visa's payment category",
    );
}

#[test]
fn spec_13_1_ready_to_assign_path_returns_404() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    b.txn(&server, &b.checking, "2026-10-01", 500000, RTA);
    let before = snapshot(&server, &b.plan);
    for query in ["".to_owned(), format!("?reassign_to={}", b.groceries)] {
        let path = format!("{}{query}", category_url(&b.plan, RTA));
        assert_error(&server.delete(&path), 404, &format!("DELETE {path}"));
    }
    assert_eq!(
        snapshot(&server, &b.plan),
        before,
        "DELETE ready_to_assign changed the plan"
    );
}

#[test]
fn spec_13_1_deleting_a_category_that_doesnt_exist_returns_404() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let txn = id_of(&b.txn(&server, &b.checking, "2026-10-04", -1000, &b.groceries));
    let internal = id_of(&server.groups(&b.plan)[0]);
    let before = snapshot(&server, &b.plan);
    for id in [
        "no-such-category",
        &b.group,
        &internal,
        &txn,
        &b.checking.id,
        &b.checking.payee,
        &b.plan,
    ] {
        assert_error(
            &delete_category(&server, &b.plan, id),
            404,
            &format!("DELETE categories/{id}"),
        );
    }
    assert_error(
        &server.delete(&category_url("no-such-plan", &b.groceries)),
        404,
        "DELETE in a missing plan",
    );
    assert_eq!(snapshot(&server, &b.plan), before, "a 404 changed the plan");
}

// ---- 13.2 ----

#[test]
fn spec_13_2_example_in_use_category_without_reassign_to_returns_409() {
    let server = Server::start();
    let ex = example(&server);
    let before = snapshot(&server, &ex.plan);
    assert_error(
        &delete_category(&server, &ex.plan, &ex.dining),
        409,
        "DELETE Dining",
    );
    assert_eq!(
        snapshot(&server, &ex.plan),
        before,
        "the 409 changed the plan"
    );
    assert_eq!(
        server.transaction(&ex.plan, &ex.dinner)["category_id"],
        json!(ex.dining)
    );
}

#[test]
fn spec_13_2_any_transaction_or_subtransaction_puts_a_category_in_use() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let p = &b.plan;
    let make = |name: &str| id_of(&server.create_category(p, &b.group, name));
    let in_split = make("In a split");
    let in_closed = make("In a closed account");
    let in_transfer = make("In a transfer");
    let long_ago = make("Long ago");
    let zero = make("Zero");
    let unapproved = make("Unapproved");

    server.create_transaction(
        p,
        &json!({"account_id": b.wallet.id, "date": "2026-10-06", "amount": -9000,
                "subtransactions": [{"amount": -6000, "category_id": b.groceries},
                                    {"amount": -3000, "category_id": in_split}]}),
    );
    let old = Acct::from(&server.add_account(p, "Old", "checking", 0));
    b.txn(&server, &old, "2026-10-02", 1000, &in_closed);
    b.txn(&server, &old, "2026-10-03", -1000, &b.groceries);
    server.patch_ok(
        &format!("/plans/{p}/accounts/{}", old.id),
        &json!({"closed": true}),
    );
    // Entered in the tracking account: the category is the on-budget half's (9.3).
    server.create_transaction(
        p,
        &json!({"account_id": b.house.id, "date": "2026-10-07", "amount": 50000,
                "payee_id": b.checking.payee, "category_id": in_transfer}),
    );
    b.txn(&server, &b.savings, "1900-01-01", 1000, &long_ago);
    b.txn(&server, &b.checking, "2999-12-31", 0, &zero);
    server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-08", "amount": -500, "category_id": unapproved,
                "approved": false, "cleared": "reconciled", "flag_color": "blue"}),
    );

    let before = snapshot(&server, p);
    for (what, id) in [
        ("only a subtransaction", &in_split),
        ("a transaction in a closed account", &in_closed),
        ("the on-budget half of a tracking transfer", &in_transfer),
        ("a transaction dated 1900-01-01", &long_ago),
        ("a transaction of 0", &zero),
        ("an unapproved, reconciled transaction", &unapproved),
    ] {
        assert_error(
            &delete_category(&server, p, id),
            409,
            &format!("DELETE a category used by {what}"),
        );
    }
    assert_eq!(snapshot(&server, p), before, "a 409 changed the plan");
}

#[test]
fn spec_13_2_categories_no_longer_in_use_need_no_reassign_to() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let p = &b.plan;
    let make = |name: &str| id_of(&server.create_category(p, &b.group, name));
    let deleted = make("Transaction deleted");
    let recategorized = make("Transaction recategorized");
    let resplit = make("Split replaced");
    let unsplit = make("Split undone");
    let transfer = make("Transfer deleted");

    let t1 = id_of(&b.txn(&server, &b.checking, "2026-10-04", -1000, &deleted));
    let t2 = id_of(&b.txn(&server, &b.checking, "2026-10-04", -1000, &recategorized));
    let split = |category: &str| {
        id_of(&server.create_transaction(
            p,
            &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -3000,
                    "subtransactions": [{"amount": -1000, "category_id": b.groceries},
                                        {"amount": -2000, "category_id": category}]}),
        ))
    };
    let t3 = split(&resplit);
    let t4 = split(&unsplit);
    let t5 = id_of(&server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-06", "amount": -5000,
                "payee_id": b.house.payee, "category_id": transfer}),
    ));
    let house_half = str_field(&server.transaction(p, &t5), "transfer_transaction_id");
    for id in [&deleted, &recategorized, &resplit, &unsplit, &transfer] {
        assert_error(&delete_category(&server, p, id), 409, "DELETE while in use");
    }

    assert_status(&server.delete_transaction(p, &t1), 204, "DELETE t1");
    server.patch_transaction_ok(p, &t2, &json!({"category_id": b.groceries}));
    server.patch_transaction_ok(
        p,
        &t3,
        &json!({"subtransactions": [{"amount": -1000, "category_id": b.groceries},
                                    {"amount": -2000, "category_id": b.household}]}),
    );
    server.patch_transaction_ok(
        p,
        &t4,
        &json!({"subtransactions": [], "category_id": b.household}),
    );
    // Deleting the tracking half deletes both (9.6).
    assert_status(
        &server.delete_transaction(p, &house_half),
        204,
        "DELETE the House half",
    );

    for (what, id) in [
        ("its transaction deleted", &deleted),
        ("its transaction recategorized", &recategorized),
        ("its subtransaction replaced", &resplit),
        ("its split undone", &unsplit),
        ("its transfer deleted", &transfer),
    ] {
        assert_deleted(
            &delete_category(&server, p, id),
            &format!("DELETE a category with {what}"),
        );
    }
}

#[test]
fn spec_13_2_assigned_amounts_alone_dont_put_a_category_in_use() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    b.assign(&server, "2026-10", &b.household, 300000);
    b.assign(&server, "2026-11", &b.household, -2000);
    b.assign(&server, "2999-12", &b.household, 1);
    assert_deleted(
        &delete_category(&server, &b.plan, &b.household),
        "DELETE assigned but unused Household",
    );
}

#[test]
fn spec_13_2_reassign_to_must_be_another_user_category_of_this_plan() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let other = CashBudget::new(&server);
    let dining = id_of(&server.create_category(&b.plan, &b.group, "Dining"));
    let txn = id_of(&b.txn(&server, &b.checking, "2026-10-04", -8000, &dining));
    b.assign(&server, "2026-10", &dining, 5000);
    b.assign(&server, "2026-10", &b.household, 7000);
    let internal = id_of(&server.groups(&b.plan)[0]);
    let invalid: [(&str, &str); 12] = [
        ("an unknown id", "nope"),
        ("an empty value", ""),
        ("ready_to_assign", RTA),
        ("a payment category", &b.visa_payment),
        ("another payment category", &b.line_payment),
        ("another plan's category", &other.groceries),
        ("a group", &b.group),
        ("the internal group", &internal),
        ("an account", &b.checking.id),
        ("a payee", &b.checking.payee),
        ("a transaction", &txn),
        ("the plan", &b.plan),
    ];
    let before = (snapshot(&server, &b.plan), snapshot(&server, &other.plan));
    for (category, state) in [(&dining, "in use"), (&b.household, "unused")] {
        for (what, to) in invalid {
            let res = delete_reassigning(&server, &b.plan, category, to);
            assert_error(
                &res,
                400,
                &format!("DELETE {state} category, reassign_to {what}"),
            );
        }
        let res = delete_reassigning(&server, &b.plan, category, category);
        assert_error(
            &res,
            400,
            &format!("DELETE {state} category, reassign_to itself"),
        );
    }
    assert_eq!(
        (snapshot(&server, &b.plan), snapshot(&server, &other.plan)),
        before,
        "a 400 changed something"
    );
}

#[test]
fn spec_13_2_reassign_to_may_name_a_category_in_another_group() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let fun = id_of(&server.create_group(&b.plan, "Fun"));
    let games = id_of(&server.create_category(&b.plan, &fun, "Games"));
    let txn = id_of(&b.txn(&server, &b.checking, "2026-10-04", -1000, &b.household));
    assert_deleted(
        &delete_reassigning(&server, &b.plan, &b.household, &games),
        "DELETE Household onto Games",
    );
    assert_eq!(
        server.transaction(&b.plan, &txn)["category_id"],
        json!(games)
    );
}

// ---- 13.3 ----

#[test]
fn spec_13_3_example_groceries_takes_dinings_assignments_and_spending() {
    let server = Server::start();
    let ex = example(&server);
    let res = delete_reassigning(&server, &ex.plan, &ex.dining, &ex.groceries);
    assert_deleted(&res, "DELETE Dining?reassign_to=Groceries");
    let got = server.month_entry(&ex.plan, "2026-10", &ex.groceries);
    assert_fields(&got, &MONTH_ENTRY_FIELDS, "Groceries in October");
    assert_matches(
        &got,
        &json!({"category_id": ex.groceries, "assigned": 450000, "activity": -200000, "available": 250000,
                "cash_overspending": 0, "credit_overspending": 0}),
        "13.3's Groceries in October",
    );
}

#[test]
fn spec_13_3_example_months_after_reassigning_dining() {
    let server = Server::start();
    let ex = example(&server);
    assert_deleted(
        &delete_reassigning(&server, &ex.plan, &ex.dining, &ex.groceries),
        "DELETE Dining",
    );
    let (g, r) = (&ex.groceries, &ex.rent);
    assert_matches(
        &server.month(&ex.plan, "2026-10"),
        &month_of(
            figures("2026-10", 3000000, 1650000, -200000, 0, 0, 1200000, 150000),
            vec![
                entry(g, 450000, -200000, 250000, 0),
                entry(r, 1200000, 0, 1200000, 0),
            ],
        ),
        "October",
    );
    // November's cash_overspending_last_month becomes 0 and its ready_to_assign 150000.
    assert_matches(
        &server.month(&ex.plan, "2026-11"),
        &month_of(
            figures("2026-11", 0, 1200000, 0, 0, 1350000, 0, 150000),
            vec![entry(g, 0, 0, 250000, 0), entry(r, 1200000, 0, 2400000, 0)],
        ),
        "November",
    );
}

#[test]
fn spec_13_3_reassigned_transactions_change_only_their_category() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let p = &b.plan;
    let dining = id_of(&server.create_category(p, &b.group, "Dining"));
    let post = |body: Value| server.create_transaction(p, &body);
    post(
        json!({"account_id": b.checking.id, "date": "2026-10-04", "amount": -12000, "payee_name": "Cafe",
                "category_id": dining, "memo": "lunch", "cleared": "cleared", "approved": false,
                "flag_color": "red"}),
    );
    post(
        json!({"account_id": b.wallet.id, "date": "2026-10-06", "amount": -9000, "payee_name": "Megastore",
                "memo": "split",
                "subtransactions": [{"amount": -6000, "category_id": dining, "memo": "snacks"},
                                    {"amount": -2000, "category_id": b.groceries},
                                    {"amount": -1000, "category_id": dining}]}),
    );
    post(
        json!({"account_id": b.checking.id, "date": "2026-10-07", "amount": -50000, "payee_id": b.house.payee,
                "category_id": dining, "memo": "deposit"}),
    );
    post(
        json!({"account_id": b.savings.id, "date": "2026-10-08", "amount": 3000, "category_id": dining,
                "cleared": "reconciled"}),
    );
    post(
        json!({"account_id": b.checking.id, "date": "2026-10-04", "amount": -1500, "category_id": b.groceries}),
    );
    let old = Acct::from(&server.add_account(p, "Old", "checking", 0));
    b.txn(&server, &old, "2026-10-02", 1000, &dining);
    b.txn(&server, &old, "2026-10-03", -1000, &b.household);
    server.patch_ok(
        &format!("/plans/{p}/accounts/{}", old.id),
        &json!({"closed": true}),
    );

    // Only the fields the spec names: responses may carry others (3.6).
    let lists = || {
        let s = server.plan_snapshot(p);
        json!({"transactions": spec_fields(&s["transactions"]), "accounts": spec_fields(&s["accounts"]),
               "payees": spec_fields(&s["payees"])})
    };
    let before = lists();
    let expected = recategorized(&before["transactions"], &dining, &b.household);
    assert_ne!(expected, before["transactions"], "the setup uses Dining");
    assert_deleted(
        &delete_reassigning(&server, p, &dining, &b.household),
        "DELETE Dining onto Household",
    );
    let after = lists();
    assert_eq!(
        after["transactions"], expected,
        "transactions other than their category changed"
    );
    assert_eq!(after["accounts"], before["accounts"], "accounts changed");
    assert_eq!(after["payees"], before["payees"], "payees changed");
}

#[test]
fn spec_13_3_reassigned_transactions_are_listed_under_the_new_category() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let p = &b.plan;
    let dining = id_of(&server.create_category(p, &b.group, "Dining"));
    let a = id_of(&b.txn(&server, &b.checking, "2026-10-04", -1000, &dining));
    let s = id_of(&server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -3000,
                "subtransactions": [{"amount": -1000, "category_id": b.groceries},
                                    {"amount": -2000, "category_id": dining}]}),
    ));
    let c = id_of(&b.txn(&server, &b.checking, "2026-10-06", -1000, &b.household));
    b.txn(&server, &b.checking, "2026-10-07", -1000, &b.groceries);
    assert_deleted(
        &delete_reassigning(&server, p, &dining, &b.household),
        "DELETE Dining onto Household",
    );
    let listed = server.transactions_where(p, &format!("category_id={}", b.household));
    assert_eq!(
        ids_of(&listed),
        vec![a, s, c],
        "transactions with Household"
    );
    assert!(
        server
            .transactions_where(p, &format!("category_id={dining}"))
            .is_empty(),
        "transactions with Dining"
    );
}

#[test]
fn spec_13_3_assigned_amounts_are_added_in_every_month() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let (g, h) = (&b.groceries, &b.household);
    for (month, amount) in [
        ("1900-01", 7000),
        ("2026-10", 300000),
        ("2026-11", -50000),
        ("2999-12", 9000),
    ] {
        b.assign(&server, month, h, amount);
    }
    b.assign(&server, "2026-10", g, 100000);
    b.assign(&server, "2026-12", g, 40000);
    let months = [
        "1900-01", "2026-09", "2026-10", "2026-11", "2026-12", "2999-12",
    ];
    let totals: Vec<Value> = months
        .iter()
        .map(|m| b.month(&server, m)["assigned"].clone())
        .collect();

    assert_deleted(
        &delete_reassigning(&server, &b.plan, h, g),
        "DELETE Household onto Groceries",
    );
    let expected = [
        entry(g, 7000, 0, 7000, 0),
        entry(g, 0, 0, 7000, 0),
        entry(g, 400000, 0, 407000, 0),
        entry(g, -50000, 0, 357000, 0),
        entry(g, 40000, 0, 397000, 0),
        entry(g, 9000, 0, 406000, 0),
    ];
    for ((month, total), want) in months.iter().zip(&totals).zip(&expected) {
        assert_matches(
            &b.entry(&server, month, g),
            want,
            &format!("Groceries in {month}"),
        );
        let got = b.month(&server, month);
        assert_eq!(
            &got["assigned"], total,
            "{month}'s assigned total changed: {got}"
        );
        assert_matches(
            &got,
            &json!({ "categories": [want] }),
            &format!("{month}'s categories"),
        );
    }
}

#[test]
fn spec_13_3_an_unused_categorys_assigned_amounts_move_too() {
    let server = Server::start();
    let ex = example(&server);
    let (g, d) = (&ex.groceries, &ex.dining);
    assert_deleted(
        &delete_reassigning(&server, &ex.plan, &ex.rent, g),
        "DELETE Rent onto Groceries",
    );
    assert_matches(
        &server.month(&ex.plan, "2026-10"),
        &month_of(
            figures("2026-10", 3000000, 1650000, -200000, 0, 0, 1200000, 150000),
            vec![
                entry(g, 1600000, -120000, 1480000, 0),
                entry(d, 50000, -80000, -30000, 30000),
            ],
        ),
        "October",
    );
    assert_matches(
        &server.month(&ex.plan, "2026-11"),
        &month_of(
            figures("2026-11", 0, 1200000, 0, 30000, 1350000, 0, 120000),
            vec![entry(g, 1200000, 0, 2680000, 0), entry(d, 0, 0, 0, 0)],
        ),
        "November",
    );
}

#[test]
fn spec_13_3_without_reassign_to_assigned_amounts_return_to_ready_to_assign() {
    let server = Server::start();
    let ex = example(&server);
    let (g, d) = (&ex.groceries, &ex.dining);
    assert_deleted(&delete_category(&server, &ex.plan, &ex.rent), "DELETE Rent");
    assert_matches(
        &server.month(&ex.plan, "2026-10"),
        &month_of(
            figures("2026-10", 3000000, 450000, -200000, 0, 0, 0, 2550000),
            vec![
                entry(g, 400000, -120000, 280000, 0),
                entry(d, 50000, -80000, -30000, 30000),
            ],
        ),
        "October",
    );
    assert_matches(
        &server.month(&ex.plan, "2026-11"),
        &month_of(
            figures("2026-11", 0, 0, 0, 30000, 2550000, 0, 2520000),
            vec![entry(g, 0, 0, 280000, 0), entry(d, 0, 0, 0, 0)],
        ),
        "November",
    );
}

#[test]
fn spec_13_3_reassigned_credit_spending_is_funded_by_the_new_category() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (g, h) = (&b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.assign(&server, "2026-10", g, 300000);
    b.txn(&server, &b.visa, "2026-10-05", -100000, h);
    b.check(
        &server,
        "2026-10",
        [
            zero_entry(&b.visa_payment),
            zero_entry(&b.line_payment),
            credit_entry(g, 300000, 0, 300000, 0, 0),
            credit_entry(h, 0, -100000, -100000, 0, 100000),
        ],
        "before the delete",
    );

    assert_deleted(
        &delete_reassigning(&server, &b.plan, h, g),
        "DELETE Household onto Groceries",
    );
    let october = [
        credit_entry(&b.visa_payment, 0, 100000, 100000, 0, 0),
        zero_entry(&b.line_payment),
        credit_entry(g, 300000, -100000, 200000, 0, 0),
    ];
    assert_matches(
        &b.month(&server, "2026-10"),
        &month_of(
            figures("2026-10", 1000000, 300000, -100000, 0, 0, 0, 700000),
            october.to_vec(),
        ),
        "October",
    );
    let november = [
        credit_entry(&b.visa_payment, 0, 0, 100000, 0, 0),
        zero_entry(&b.line_payment),
        credit_entry(g, 0, 0, 200000, 0, 0),
    ];
    assert_matches(
        &b.month(&server, "2026-11"),
        &month_of(
            figures("2026-11", 0, 0, 0, 0, 700000, 0, 700000),
            november.to_vec(),
        ),
        "November",
    );
    for e in &october {
        let id = e["category_id"].as_str().unwrap();
        assert_matches(&b.entry(&server, "2026-10", id), e, "October entry");
    }
}

#[test]
fn spec_13_3_reassigned_categories_can_be_reassigned_again() {
    let server = Server::start();
    let ex = example(&server);
    let r = &ex.rent;
    assert_deleted(
        &delete_reassigning(&server, &ex.plan, &ex.dining, &ex.groceries),
        "DELETE Dining onto Groceries",
    );
    assert_deleted(
        &delete_reassigning(&server, &ex.plan, &ex.groceries, r),
        "DELETE Groceries onto Rent",
    );
    for txn in [&ex.shop, &ex.dinner] {
        assert_eq!(
            server.transaction(&ex.plan, txn)["category_id"],
            json!(r),
            "transaction {txn}"
        );
    }
    assert_matches(
        &server.month(&ex.plan, "2026-10"),
        &month_of(
            figures("2026-10", 3000000, 1650000, -200000, 0, 0, 1200000, 150000),
            vec![entry(r, 1650000, -200000, 1450000, 0)],
        ),
        "October",
    );
    assert_matches(
        &server.month(&ex.plan, "2026-11"),
        &month_of(
            figures("2026-11", 0, 1200000, 0, 0, 1350000, 0, 150000),
            vec![entry(r, 1200000, 0, 2650000, 0)],
        ),
        "November",
    );
}

#[test]
fn spec_13_3_added_assigned_amounts_may_pass_the_request_limit() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    b.assign(&server, "2026-10", &b.household, 1000000000000);
    b.assign(&server, "2026-10", &b.groceries, 1000000000000);
    assert_deleted(
        &delete_reassigning(&server, &b.plan, &b.household, &b.groceries),
        "DELETE Household",
    );
    assert_matches(
        &b.entry(&server, "2026-10", &b.groceries),
        &entry(&b.groceries, 2000000000000, 0, 2000000000000, 0),
        "Groceries",
    );
    assert_eq!(
        b.month(&server, "2026-10")["assigned"],
        json!(2000000000000i64)
    );
}

// ---- 13.4 ----

#[test]
fn spec_13_4_a_deleted_categorys_paths_return_404() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    b.assign(&server, "2026-10", &b.household, 5000);
    assert_deleted(
        &delete_category(&server, &b.plan, &b.household),
        "DELETE Household",
    );
    let url = category_url(&b.plan, &b.household);
    assert_error(&server.get(&url), 404, "GET");
    let head = server.head(&url);
    assert_status(&head, 404, "HEAD");
    assert!(head.body.is_empty(), "HEAD returned a body");
    assert_error(
        &server.patch(&url, &json!({"name": "Back", "hidden": true})),
        404,
        "PATCH",
    );
    assert_error(&server.delete(&url), 404, "DELETE again");
    assert_error(
        &server.delete(&format!("{url}?reassign_to={}", b.groceries)),
        404,
        "DELETE again with reassign_to",
    );
    for month in ["1900-01", "2026-09", "2026-10", "2026-11", "2999-12"] {
        let path = entry_path(&b.plan, month, &b.household);
        assert_error(&server.get(&path), 404, &format!("GET {month} entry"));
        assert_status(&server.head(&path), 404, &format!("HEAD {month} entry"));
        assert_error(
            &server.patch(&path, &json!({"assigned": 1000})),
            404,
            &format!("PATCH {month} entry"),
        );
    }
    assert_eq!(
        b.month(&server, "2026-10")["assigned"],
        json!(0),
        "a 404 PATCH assigned something"
    );
}

#[test]
fn spec_13_4_body_fields_naming_a_deleted_category_return_400() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let p = &b.plan;
    let spend = id_of(&b.txn(&server, &b.checking, "2026-10-04", -1000, &b.groceries));
    let split = id_of(&server.create_transaction(
        p,
        &json!({"account_id": b.wallet.id, "date": "2026-10-05", "amount": -3000,
                "subtransactions": [{"amount": -1000, "category_id": b.groceries},
                                    {"amount": -2000, "category_id": b.groceries}]}),
    ));
    let gone = &b.household;
    assert_deleted(&delete_category(&server, p, gone), "DELETE Household");
    let before = snapshot(&server, p);
    let cases = [
        ("POST", server.post_transaction(p, &json!({"account_id": b.checking.id, "date": "2026-10-06",
                                                    "amount": -500, "category_id": gone}))),
        ("PATCH", server.patch_transaction(p, &spend, &json!({"category_id": gone}))),
        ("POST split", server.post_transaction(p, &json!({"account_id": b.checking.id, "date": "2026-10-06",
            "amount": -3000, "subtransactions": [{"amount": -1000, "category_id": b.groceries},
                                                 {"amount": -2000, "category_id": gone}]}))),
        ("PATCH split", server.patch_transaction(p, &split, &json!({"subtransactions": [
            {"amount": -1000, "category_id": b.groceries}, {"amount": -2000, "category_id": gone}]}))),
        ("POST tracking transfer", server.post_transaction(p, &json!({"account_id": b.house.id,
            "date": "2026-10-07", "amount": 5000, "payee_id": b.checking.payee, "category_id": gone}))),
    ];
    for (what, res) in cases {
        assert_error(&res, 400, what);
    }
    assert_eq!(snapshot(&server, p), before, "a 400 changed the plan");
}

#[test]
fn spec_13_4_reassign_to_naming_a_deleted_category_returns_400() {
    let server = Server::start();
    let ex = example(&server);
    assert_deleted(&delete_category(&server, &ex.plan, &ex.rent), "DELETE Rent");
    let group = str_field(
        &server.get_json(&category_url(&ex.plan, &ex.groceries)),
        "group_id",
    );
    let spare = id_of(&server.create_category(&ex.plan, &group, "Spare"));
    let before = snapshot(&server, &ex.plan);
    for (what, id) in [("in-use Dining", &ex.dining), ("unused Spare", &spare)] {
        let res = delete_reassigning(&server, &ex.plan, id, &ex.rent);
        assert_error(&res, 400, &format!("DELETE {what} onto deleted Rent"));
    }
    assert_eq!(
        snapshot(&server, &ex.plan),
        before,
        "a 400 changed the plan"
    );
}

#[test]
fn spec_13_4_deleted_categories_leave_every_list_and_the_rest_keep_their_order() {
    let server = Server::start();
    let plan = server.plan_id("Household");
    let visa = server.add_account(&plan, "Visa", "creditCard", 0);
    let visa_payment = str_field(&visa, "payment_category_id");
    let bills = id_of(&server.create_group(&plan, "Bills"));
    let fun = id_of(&server.create_group(&plan, "Fun"));
    let make = |group: &str, name: &str| id_of(&server.create_category(&plan, group, name));
    let rent = make(&bills, "Rent");
    let water = make(&bills, "Water");
    let power = make(&bills, "Power");
    let games = make(&fun, "Games");
    let books = make(&fun, "Books");
    // Games moves to the end of Bills (7.6).
    server.patch_ok(&category_url(&plan, &games), &json!({"group_id": bills}));
    server.assign(&plan, "2026-10", &water, 1000);
    server.assign(&plan, "2026-10", &power, 2000);

    let before = spec_fields(&Value::Array(server.groups(&plan)));
    assert_deleted(&delete_category(&server, &plan, &water), "DELETE Water");
    let without_water: Vec<Value> = before
        .as_array()
        .unwrap()
        .iter()
        .map(|g| {
            let kept: Vec<Value> = g["categories"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c["id"] != json!(water))
                .cloned()
                .collect();
            merged(g, &json!({ "categories": kept }))
        })
        .collect();
    assert_eq!(
        spec_fields(&Value::Array(server.groups(&plan))),
        Value::Array(without_water),
        "7.1's list"
    );
    let bills_group = server.get_json(&group_url(&plan, &bills));
    assert_eq!(
        ids_of(bills_group["categories"].as_array().unwrap()),
        vec![rent.clone(), power.clone(), games.clone()]
    );
    for month in ["1900-01", "2026-10", "2026-11"] {
        assert_eq!(
            month_category_ids(&server, &plan, month),
            vec![
                visa_payment.clone(),
                rent.clone(),
                power.clone(),
                games.clone(),
                books.clone()
            ],
            "{month}'s categories"
        );
    }

    assert_deleted(&delete_category(&server, &plan, &rent), "DELETE Rent");
    assert_eq!(
        listed_category_ids(&server, &plan),
        vec![
            vec![visa_payment.clone()],
            vec![power.clone(), games.clone()],
            vec![books.clone()]
        ],
        "7.1's list after deleting Rent"
    );
    assert_eq!(
        month_category_ids(&server, &plan, "2026-10"),
        vec![visa_payment, power.clone(), games, books],
        "October's categories after deleting Rent"
    );
    assert_matches(
        &server.month_entry(&plan, "2026-10", &power),
        &entry(&power, 2000, 0, 2000, 0),
        "Power",
    );
}

#[test]
fn spec_13_4_a_group_emptied_by_category_deletes_can_be_deleted() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let p = &b.plan;
    let bills = id_of(&server.create_group(p, "Bills"));
    let rent = id_of(&server.create_category(p, &bills, "Rent"));
    let water = id_of(&server.create_category(p, &bills, "Water"));
    b.txn(&server, &b.checking, "2026-10-04", -1000, &water);
    assert_error(
        &server.delete(&group_url(p, &bills)),
        409,
        "DELETE Bills with two categories",
    );
    assert_deleted(&delete_category(&server, p, &rent), "DELETE Rent");
    assert_error(
        &server.delete(&group_url(p, &bills)),
        409,
        "DELETE Bills with Water",
    );
    assert_deleted(
        &delete_reassigning(&server, p, &water, &b.groceries),
        "DELETE Water onto Groceries",
    );
    assert_matches(
        &server.get_json(&group_url(p, &bills)),
        &json!({"id": bills, "name": "Bills", "categories": []}),
        "emptied Bills",
    );
    assert_deleted(
        &server.delete(&group_url(p, &bills)),
        "DELETE emptied Bills",
    );
}
