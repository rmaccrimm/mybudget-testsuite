//! More of SPEC 13: concurrent category deletes (3.11), what a reassignment does to splits,
//! credit funding and transfers, and how the rest of the API treats a deleted category.

use mybudget_testsuite::*;

const RTA: &str = "ready_to_assign";

fn category_url(plan: &str, id: &str) -> String {
    format!("/plans/{plan}/categories/{id}")
}

fn group_url(plan: &str, id: &str) -> String {
    format!("/plans/{plan}/category_groups/{id}")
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

/// The object `value` with only `fields`.
fn only(value: &Value, fields: &[&str]) -> Value {
    let map = value
        .as_object()
        .unwrap_or_else(|| panic!("not an object: {value}"));
    Value::Object(
        map.iter()
            .filter(|(k, _)| fields.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}

/// A month's figures other than `categories` (11.6).
fn month_figures(month: &Value) -> Value {
    let fields: Vec<&str> = MONTH_FIELDS
        .iter()
        .copied()
        .filter(|f| *f != "categories")
        .collect();
    only(month, &fields)
}

/// The ids of a month's category entries, in order.
fn month_category_ids(month: &Value) -> Vec<String> {
    let entries = month["categories"]
        .as_array()
        .unwrap_or_else(|| panic!("`categories` isn't an array: {month}"));
    entries
        .iter()
        .map(|e| str_field(e, "category_id"))
        .collect()
}

/// A month's figures other than `categories`, for a plan whose months have no cash advances.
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

/// Everything the plan's list endpoints return, and its months for October and November.
fn snapshot(server: &Server, plan: &str) -> Value {
    json!({
        "lists": server.plan_snapshot(plan),
        "october": server.month(plan, "2026-10"),
        "november": server.month(plan, "2026-11"),
    })
}

// ---- 3.4 ----

#[test]
fn spec_3_4_a_deleted_categorys_paths_return_404_over_400() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    b.assign(&server, "2026-10", &b.household, 5000);
    assert_deleted(
        &server.delete(&category_url(&b.plan, &b.household)),
        "DELETE Household",
    );
    let before = snapshot(&server, &b.plan);
    let url = category_url(&b.plan, &b.household);
    let bad_month = entry_path(&b.plan, "2026-13", &b.household);
    let entry = entry_path(&b.plan, "2026-10", &b.household);
    for (what, res) in [
        (
            "PATCH with invalid JSON",
            server.request_raw("PATCH", &url, "not json"),
        ),
        (
            "PATCH with a JSON array",
            server.request_raw("PATCH", &url, "[]"),
        ),
        (
            "PATCH with an empty name",
            server.patch(&url, &json!({"name": ""})),
        ),
        (
            "PATCH with an unknown group",
            server.patch(&url, &json!({"group_id": "nope"})),
        ),
        (
            "PATCH with a non-boolean hidden",
            server.patch(&url, &json!({"hidden": "yes"})),
        ),
        ("GET entry in a malformed month", server.get(&bad_month)),
        (
            "PATCH entry in a malformed month",
            server.patch(&bad_month, &json!({"assigned": 1000})),
        ),
        (
            "PATCH entry in a malformed month with a bad body",
            server.request_raw("PATCH", &bad_month, "not json"),
        ),
        (
            "PATCH entry with invalid JSON",
            server.request_raw("PATCH", &entry, "not json"),
        ),
        (
            "PATCH entry with a fractional amount",
            server.patch(&entry, &json!({"assigned": 1.5})),
        ),
        (
            "PATCH entry with a null amount",
            server.patch(&entry, &json!({"assigned": null})),
        ),
    ] {
        assert_error(&res, 404, what);
    }
    let head = server.head(&bad_month);
    assert_status(&head, 404, "HEAD entry in a malformed month");
    assert!(head.body.is_empty(), "HEAD returned a body");
    assert_eq!(snapshot(&server, &b.plan), before, "a 404 changed the plan");
}

// ---- 3.6 ----

#[test]
fn spec_3_6_other_category_requests_ignore_reassign_to() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let txn = id_of(&b.txn(&server, &b.checking, "2026-10-04", -1000, &b.household));
    let query = format!("?reassign_to=nope&reassign_to={}", b.groceries);
    let url = category_url(&b.plan, &b.household);
    let plain = spec_fields(&server.get_json(&url));

    let res = server.get(&format!("{url}{query}"));
    assert_status(&res, 200, "GET Household with reassign_to");
    assert_eq!(
        spec_fields(&res.json()),
        plain,
        "GET Household with reassign_to"
    );
    let res = server.head(&format!("{url}{query}"));
    assert_status(&res, 200, "HEAD Household with reassign_to");
    assert!(res.body.is_empty(), "HEAD returned a body");
    let res = server.get(&format!("/plans/{}/categories{query}", b.plan));
    assert_status(&res, 200, "GET the category list with reassign_to");
    let res = server.patch(&format!("{url}{query}"), &json!({"note": "kept"}));
    assert_status(&res, 200, "PATCH Household with reassign_to");
    assert_matches(
        &res.json(),
        &json!({"id": b.household, "name": "Household", "note": "kept"}),
        "PATCH response",
    );
    let res = server.post(
        &format!("/plans/{}/categories{query}", b.plan),
        &json!({"group_id": b.group, "name": "New"}),
    );
    assert_status(&res, 201, "POST a category with reassign_to");

    // Household is still there, and still has its transaction.
    assert_matches(
        &server.get_json(&url),
        &json!({"id": b.household, "note": "kept"}),
        "Household",
    );
    assert_eq!(
        server.transaction(&b.plan, &txn)["category_id"],
        json!(b.household)
    );
    assert_matches(
        &b.entry(&server, "2026-10", &b.household),
        &entry(&b.household, 0, -1000, -1000, 1000),
        "Household",
    );
}

// ---- 3.11 ----

#[test]
fn spec_3_11_concurrent_deletes_of_one_category_succeed_once() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    for round in 0..4 {
        let dining = id_of(&server.create_category(&b.plan, &b.group, &format!("Dining {round}")));
        b.txn(&server, &b.checking, "2026-10-04", -1000, &dining);
        b.assign(&server, "2026-10", &dining, 5000);
        let statuses: Vec<u16> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..6)
                .map(|_| {
                    let (server, b, dining) = (&server, &b, &dining);
                    s.spawn(move || {
                        delete_reassigning(server, &b.plan, dining, &b.groceries).status
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let mut sorted = statuses.clone();
        sorted.sort();
        assert_eq!(
            sorted,
            vec![204, 404, 404, 404, 404, 404],
            "round {round}: statuses {statuses:?}"
        );
    }
    // Each Dining's assignment and spending went to Groceries exactly once.
    assert_matches(
        &b.entry(&server, "2026-10", &b.groceries),
        &entry(&b.groceries, 20000, -4000, 16000, 0),
        "Groceries",
    );
    assert_eq!(
        b.month(&server, "2026-10")["assigned"],
        json!(20000),
        "October's assigned total"
    );
    for t in server.transactions(&b.plan) {
        assert_eq!(t["category_id"], json!(b.groceries), "transaction {t}");
    }
    assert_eq!(
        month_category_ids(&b.month(&server, "2026-10")),
        vec![b.groceries.clone(), b.household.clone()]
    );
}

#[test]
fn spec_3_11_concurrent_deletes_reassigning_to_each_other_leave_one_category() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    for round in 0..6 {
        let x = id_of(&server.create_category(&b.plan, &b.group, &format!("X {round}")));
        let y = id_of(&server.create_category(&b.plan, &b.group, &format!("Y {round}")));
        let tx = id_of(&b.txn(&server, &b.checking, "2026-10-04", -1000, &x));
        let ty = id_of(&b.txn(&server, &b.checking, "2026-10-05", -2000, &y));
        b.assign(&server, "2026-10", &x, 3000);
        b.assign(&server, "2026-10", &y, 4000);
        let statuses: Vec<u16> = std::thread::scope(|s| {
            let handles: Vec<_> = [(&x, &y), (&y, &x)]
                .into_iter()
                .map(|(from, to)| {
                    let (server, b) = (&server, &b);
                    s.spawn(move || delete_reassigning(server, &b.plan, from, to).status)
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        // The second request names a category the first deleted, in its reassign_to.
        let (kept, gone) = match statuses.as_slice() {
            [204, 400] => (&y, &x),
            [400, 204] => (&x, &y),
            other => panic!("round {round}: statuses {other:?}, expected one 204 and one 400"),
        };
        assert_error(
            &server.get(&category_url(&b.plan, gone)),
            404,
            "GET the deleted category",
        );
        server.get_json(&category_url(&b.plan, kept));
        for t in [&tx, &ty] {
            assert_eq!(
                server.transaction(&b.plan, t)["category_id"],
                json!(kept),
                "round {round}: transaction {t}"
            );
        }
        assert_matches(
            &b.entry(&server, "2026-10", kept),
            &entry(kept, 7000, -3000, 4000, 0),
            "the kept category",
        );
    }
}

#[test]
fn spec_3_11_transactions_posted_during_a_reassigning_delete_all_end_up_reassigned() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let dining = id_of(&server.create_category(&b.plan, &b.group, "Dining"));
    b.txn(&server, &b.checking, "2026-10-01", -100, &dining);
    let statuses: Vec<u16> = std::thread::scope(|s| {
        let posters: Vec<_> = (0..6)
            .map(|_| {
                let (server, b, dining) = (&server, &b, &dining);
                s.spawn(move || {
                    (0..8)
                        .map(|_| {
                            let body = json!({"account_id": b.checking.id, "date": "2026-10-04", "amount": -100,
                                              "category_id": dining});
                            server.post_transaction(&b.plan, &body).status
                        })
                        .collect::<Vec<u16>>()
                })
            })
            .collect();
        let deleter = {
            let (server, b, dining) = (&server, &b, &dining);
            s.spawn(move || {
                // Let some of the POSTs land first.
                for _ in 0..500 {
                    if server.transactions(&b.plan).len() >= 10 {
                        break;
                    }
                }
                delete_reassigning(server, &b.plan, dining, &b.groceries).status
            })
        };
        assert_eq!(deleter.join().unwrap(), 204, "DELETE Dining onto Groceries");
        posters
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    for status in &statuses {
        assert!(
            *status == 201 || *status == 400,
            "a POST got {status}: statuses {statuses:?}"
        );
    }
    let created = statuses.iter().filter(|s| **s == 201).count();
    let transactions = server.transactions(&b.plan);
    assert_eq!(transactions.len(), created + 1, "statuses {statuses:?}");
    for t in &transactions {
        assert_eq!(
            t["category_id"],
            json!(b.groceries),
            "a transaction kept the deleted category: {t}"
        );
    }
    let spent = -100 * (created as i64 + 1);
    assert_matches(
        &b.entry(&server, "2026-10", &b.groceries),
        &entry(&b.groceries, 0, spent, spent, -spent),
        "Groceries",
    );
    assert_error(
        &server.get(&category_url(&b.plan, &dining)),
        404,
        "GET Dining",
    );
}

// ---- 5.9 ----

#[test]
fn spec_5_9_a_deleted_accounts_payment_category_cant_be_deleted_or_reassigned_to() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let visa = server.add_account(&b.plan, "Visa", "creditCard", 0);
    let payment = str_field(&visa, "payment_category_id");
    b.txn(&server, &b.checking, "2026-10-04", -1000, &b.household);
    assert_deleted(
        &server.delete(&format!("/plans/{}/accounts/{}", b.plan, id_of(&visa))),
        "DELETE Visa",
    );
    let before = snapshot(&server, &b.plan);
    let url = category_url(&b.plan, &payment);
    assert_error(
        &server.delete(&url),
        404,
        "DELETE the deleted payment category",
    );
    assert_error(
        &server.delete(&format!("{url}?reassign_to={}", b.groceries)),
        404,
        "DELETE it with reassign_to",
    );
    for (what, category) in [
        ("in-use Household", &b.household),
        ("unused Groceries", &b.groceries),
    ] {
        let res = delete_reassigning(&server, &b.plan, category, &payment);
        assert_error(
            &res,
            400,
            &format!("DELETE {what} onto the deleted payment category"),
        );
    }
    assert_eq!(
        snapshot(&server, &b.plan),
        before,
        "a rejected DELETE changed the plan"
    );
}

// ---- 13.2 ----

#[test]
fn spec_13_2_a_reassign_to_without_a_value_returns_400() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    b.txn(&server, &b.checking, "2026-10-04", -1000, &b.household);
    b.assign(&server, "2026-10", &b.household, 5000);
    let before = snapshot(&server, &b.plan);
    for (what, category) in [
        ("in-use Household", &b.household),
        ("unused Groceries", &b.groceries),
    ] {
        let url = category_url(&b.plan, category);
        for query in ["reassign_to".to_owned(), "x=1&reassign_to".to_owned()] {
            assert_error(
                &server.delete(&format!("{url}?{query}")),
                400,
                &format!("DELETE {what}?{query}"),
            );
        }
    }
    let url = category_url(&b.plan, &b.household);
    let res = server.delete(&format!("{url}?reassign_to&reassign_to={}", b.groceries));
    assert_error(
        &res,
        400,
        "DELETE Household with a bare reassign_to before a valid one",
    );
    assert_eq!(snapshot(&server, &b.plan), before, "a 400 changed the plan");
}

#[test]
fn spec_13_2_lines_in_credit_accounts_put_a_category_in_use() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    let in_credit_split = id_of(&server.create_category(p, &b.group, "In a credit card split"));
    let in_credit_transfer =
        id_of(&server.create_category(p, &b.group, "In a credit card's tracking transfer"));
    let refunded = id_of(&server.create_category(p, &b.group, "Refunded"));
    let split = id_of(&server.create_transaction(
        p,
        &json!({"account_id": b.visa.id, "date": "2026-10-06", "amount": -9000,
                "subtransactions": [{"amount": -6000, "category_id": b.groceries},
                                    {"amount": -3000, "category_id": in_credit_split}]}),
    ));
    // Entered in the tracking account: Credit Line's half carries the category (9.3).
    let mortgage_half = server.create_transaction(
        p,
        &json!({"account_id": b.mortgage.id, "date": "2026-10-07", "amount": -40000,
                "payee_id": b.line.payee, "category_id": in_credit_transfer}),
    );
    let line_half = str_field(&mortgage_half, "transfer_transaction_id");
    let refund = id_of(&b.txn(&server, &b.visa, "2026-10-08", 2500, &refunded));

    let before = snapshot(&server, p);
    for id in [&in_credit_split, &in_credit_transfer, &refunded] {
        assert_error(
            &server.delete(&category_url(p, id)),
            409,
            "DELETE a category used in a credit account",
        );
    }
    assert_eq!(snapshot(&server, p), before, "a 409 changed the plan");

    for id in [&in_credit_split, &in_credit_transfer, &refunded] {
        assert_deleted(
            &delete_reassigning(&server, p, id, &b.household),
            "DELETE onto Household",
        );
    }
    let subs = &server.transaction(p, &split)["subtransactions"];
    assert_eq!(
        subs[1]["category_id"],
        json!(b.household),
        "the split's second line: {subs}"
    );
    assert_eq!(
        server.transaction(p, &line_half)["category_id"],
        json!(b.household),
        "Credit Line's half"
    );
    assert_eq!(
        server.transaction(p, &refund)["category_id"],
        json!(b.household),
        "the refund"
    );
}

// ---- 13.3 ----

#[test]
fn spec_13_3_reassigning_into_a_category_already_in_the_split_keeps_every_subtransaction() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let p = &b.plan;
    let dining = id_of(&server.create_category(p, &b.group, "Dining"));
    let split = id_of(&server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-06", "amount": -10000, "payee_name": "Megastore",
                "memo": "big shop",
                "subtransactions": [{"amount": -6000, "category_id": dining, "memo": "snacks"},
                                    {"amount": -3000, "category_id": b.groceries},
                                    {"amount": -1000, "category_id": dining, "memo": "tip"}]}),
    ));
    let before = spec_fields(&server.transaction(p, &split));
    assert_deleted(
        &delete_reassigning(&server, p, &dining, &b.groceries),
        "DELETE Dining onto Groceries",
    );
    let after = spec_fields(&server.transaction(p, &split));
    assert_eq!(
        after,
        recategorized(&before, &dining, &b.groceries),
        "the split changed beyond its categories"
    );
    assert_eq!(
        after["subtransactions"],
        json!([{"amount": -6000, "category_id": b.groceries, "memo": "snacks"},
               {"amount": -3000, "category_id": b.groceries, "memo": null},
               {"amount": -1000, "category_id": b.groceries, "memo": "tip"}]),
        "the split's lines"
    );
    assert_matches(
        &b.entry(&server, "2026-10", &b.groceries),
        &entry(&b.groceries, 0, -10000, -10000, 10000),
        "Groceries",
    );
}

#[test]
fn spec_13_3_reassigned_credit_lines_are_funded_with_the_new_categorys() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (g, h) = (&b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.assign(&server, "2026-10", g, 100000);
    b.assign(&server, "2026-10", h, 10000);
    b.txn(&server, &b.checking, "2026-10-03", -80000, g);
    b.txn(&server, &b.visa, "2026-10-05", -50000, g);
    b.txn(&server, &b.visa, "2026-10-06", 20000, h);
    b.txn(&server, &b.line, "2026-10-07", -40000, h);
    // Groceries funds 20.00 of its 50.00 on Visa; Household's 20.00 Visa refund and 10.00
    // assigned fund 30.00 of its 40.00 on Credit Line.
    b.check(
        &server,
        "2026-10",
        [
            credit_entry(&b.visa_payment, 0, 0, 0, 0, 0),
            credit_entry(&b.line_payment, 0, 30000, 30000, 0, 0),
            credit_entry(g, 100000, -130000, -30000, 0, 30000),
            credit_entry(h, 10000, -20000, -10000, 0, 10000),
        ],
        "before the delete",
    );

    assert_deleted(
        &delete_reassigning(&server, &b.plan, h, g),
        "DELETE Household onto Groceries",
    );
    // Now Groceries has 30.00 net spending on Visa and 40.00 on Credit Line, and 30.00 of
    // funds after its cash spending: Visa, created first, takes all of it.
    let october = [
        credit_entry(&b.visa_payment, 0, 30000, 30000, 0, 0),
        zero_entry(&b.line_payment),
        credit_entry(g, 110000, -150000, -40000, 0, 40000),
    ];
    let got = b.month(&server, "2026-10");
    assert_matches(
        &got,
        &merged(
            &figures("2026-10", 1000000, 110000, -150000, 0, 0, 0, 890000),
            &json!({ "categories": october }),
        ),
        "October",
    );
    assert_month_identity(&got);
    for e in &october {
        let id = e["category_id"].as_str().unwrap();
        assert_matches(&b.entry(&server, "2026-10", id), e, "October entry");
    }
    let november = [
        credit_entry(&b.visa_payment, 0, 0, 30000, 0, 0),
        zero_entry(&b.line_payment),
        zero_entry(g),
    ];
    assert_matches(
        &b.month(&server, "2026-11"),
        &merged(
            &figures("2026-11", 0, 0, 0, 0, 890000, 0, 890000),
            &json!({ "categories": november }),
        ),
        "November",
    );
}

#[test]
fn spec_13_3_a_new_category_takes_over_the_deleted_categorys_months() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let p = &b.plan;
    let dining = id_of(&server.create_category(p, &b.group, "Dining"));
    b.txn(&server, &b.checking, "2026-09-01", 500000, RTA);
    for (month, amount) in [
        ("2026-09", 20000),
        ("2026-10", 5000),
        ("2026-12", 10000),
        ("2027-03", -2000),
    ] {
        b.assign(&server, month, &dining, amount);
    }
    b.assign(&server, "2026-10", &b.groceries, 30000);
    b.txn(&server, &b.checking, "2026-09-10", -15000, &dining);
    b.txn(&server, &b.checking, "2026-10-12", -12000, &dining);
    b.txn(&server, &b.savings, "2026-10-13", 1000, &dining);
    server.create_transaction(
        p,
        &json!({"account_id": b.wallet.id, "date": "2026-11-02", "amount": -3000,
                "subtransactions": [{"amount": -2000, "category_id": dining},
                                    {"amount": -1000, "category_id": b.groceries}]}),
    );
    b.txn(&server, &b.checking, "2027-01-05", -3000, &dining);

    let months = [
        "2026-08", "2026-09", "2026-10", "2026-11", "2026-12", "2027-01", "2027-02", "2027-03",
        "2027-04",
    ];
    let entries: Vec<Value> = months
        .iter()
        .map(|m| only(&b.entry(&server, m, &dining), &MONTH_ENTRY_FIELDS))
        .collect();
    let figures: Vec<Value> = months
        .iter()
        .map(|m| month_figures(&b.month(&server, m)))
        .collect();
    // Dining overspends in cash in October, so something carries into the next month.
    assert_eq!(
        entries[2]["cash_overspending"],
        json!(1000),
        "Dining in October: {}",
        entries[2]
    );

    let fresh = id_of(&server.create_category(p, &b.group, "Fresh"));
    assert_deleted(
        &delete_reassigning(&server, p, &dining, &fresh),
        "DELETE Dining onto Fresh",
    );
    for ((month, old), figures) in months.iter().zip(&entries).zip(&figures) {
        let want = recategorized(old, &dining, &fresh);
        assert_matches(
            &b.entry(&server, month, &fresh),
            &want,
            &format!("Fresh in {month}"),
        );
        let got = b.month(&server, month);
        assert_matches(&got, figures, &format!("{month}'s figures"));
        assert_eq!(
            month_category_ids(&got),
            vec![b.groceries.clone(), b.household.clone(), fresh.clone()]
        );
        assert_matches(
            &got["categories"][2],
            &want,
            &format!("Fresh in {month}'s categories"),
        );
    }
}

#[test]
fn spec_13_3_reassigned_tracking_transfers_keep_the_new_category_through_later_patches() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let p = &b.plan;
    let dining = id_of(&server.create_category(p, &b.group, "Dining"));
    // Entered in the tracking account: the category is Checking's half's (9.3).
    let house_half = id_of(&server.create_transaction(
        p,
        &json!({"account_id": b.house.id, "date": "2026-10-07", "amount": 50000,
                "payee_id": b.checking.payee, "category_id": dining}),
    ));
    let checking_half = str_field(
        &server.transaction(p, &house_half),
        "transfer_transaction_id",
    );
    assert_deleted(
        &delete_reassigning(&server, p, &dining, &b.groceries),
        "DELETE Dining onto Groceries",
    );
    assert_eq!(
        server.transaction(p, &checking_half)["category_id"],
        json!(b.groceries),
        "Checking's half"
    );
    assert_eq!(
        server.transaction(p, &house_half)["category_id"],
        json!(null),
        "House's half"
    );

    // A PATCH to the tracking half that leaves category_id out keeps the on-budget half's (9.3).
    server.patch_transaction_ok(p, &house_half, &json!({"memo": "sold", "amount": 60000}));
    assert_matches(
        &server.transaction(p, &checking_half),
        &json!({"amount": -60000, "category_id": b.groceries}),
        "Checking's half after the PATCH",
    );
    let moved = server.patch_transaction_ok(p, &house_half, &json!({"payee_id": b.savings.payee}));
    let savings_half = str_field(&moved, "transfer_transaction_id");
    assert_matches(
        &server.transaction(p, &savings_half),
        &json!({"account_id": b.savings.id, "amount": -60000, "category_id": b.groceries}),
        "Savings' new half",
    );
    assert_matches(
        &b.entry(&server, "2026-10", &b.groceries),
        &entry(&b.groceries, 0, -60000, -60000, 60000),
        "Groceries",
    );
}

// ---- 13.4 ----

#[test]
fn spec_13_4_patches_naming_a_deleted_category_return_400() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let p = &b.plan;
    let spend = id_of(&b.txn(&server, &b.checking, "2026-10-04", -1000, &b.groceries));
    let split = id_of(&server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -3000,
                "subtransactions": [{"amount": -1000, "category_id": b.groceries},
                                    {"amount": -2000, "category_id": b.groceries}]}),
    ));
    let house_half = id_of(&server.create_transaction(
        p,
        &json!({"account_id": b.house.id, "date": "2026-10-07", "amount": 5000,
                "payee_id": b.checking.payee, "category_id": b.groceries}),
    ));
    let gone = &b.household;
    assert_deleted(&server.delete(&category_url(p, gone)), "DELETE Household");
    let before = snapshot(&server, p);
    for (what, id, body) in [
        (
            "the tracking half of a transfer",
            &house_half,
            json!({"category_id": gone}),
        ),
        (
            "an ordinary transaction becoming a tracking transfer",
            &spend,
            json!({"payee_id": b.house.payee, "category_id": gone}),
        ),
        (
            "a split becoming ordinary",
            &split,
            json!({"subtransactions": [], "category_id": gone}),
        ),
        (
            "a split's lines and amount",
            &split,
            json!({"amount": -4000, "subtransactions": [{"amount": -4000, "category_id": gone}]}),
        ),
    ] {
        assert_error(
            &server.patch_transaction(p, id, &body),
            400,
            &format!("PATCH {what}"),
        );
    }
    assert_eq!(snapshot(&server, p), before, "a 400 changed the plan");
}

#[test]
fn spec_13_4_group_responses_leave_out_deleted_categories() {
    let server = Server::start();
    let b = CashBudget::new(&server);
    let p = &b.plan;
    let bills = id_of(&server.create_group(p, "Bills"));
    let rent = id_of(&server.create_category(p, &bills, "Rent"));
    let water = id_of(&server.create_category(p, &bills, "Water"));
    // Water moves to the end of Everyday (7.6).
    server.patch_ok(&category_url(p, &water), &json!({"group_id": b.group}));
    b.txn(&server, &b.checking, "2026-10-04", -1000, &water);
    assert_deleted(
        &delete_reassigning(&server, p, &water, &rent),
        "DELETE Water onto Rent",
    );

    let everyday = server.patch_ok(&group_url(p, &b.group), &json!({"hidden": true}));
    assert_eq!(
        ids_of(everyday["categories"].as_array().unwrap()),
        vec![b.groceries.clone(), b.household.clone()],
        "PATCH Everyday's response"
    );
    let bills_group = server.patch_ok(&group_url(p, &bills), &json!({"name": "Utilities"}));
    assert_eq!(
        ids_of(bills_group["categories"].as_array().unwrap()),
        vec![rent.clone()],
        "PATCH Bills' response"
    );
    let listed: Vec<Vec<String>> = server
        .groups(p)
        .iter()
        .map(|g| ids_of(g["categories"].as_array().unwrap()))
        .collect();
    assert_eq!(
        listed,
        vec![
            vec![],
            vec![b.groceries.clone(), b.household.clone()],
            vec![rent]
        ],
        "7.1's list"
    );
}
