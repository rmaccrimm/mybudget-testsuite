//! SPEC 14 (reconciliation), with the conventions (3.1, 3.4, 3.11) and the persistence
//! (15.5, 15.10) its endpoint is under.

use std::fs;
use std::path::Path;

use mybudget_testsuite::*;

/// The payee 14.2 gives every adjustment.
const ADJUSTMENT_PAYEE: &str = "Reconciliation Balance Adjustment";

/// A plan id no server made.
const MISSING_PLAN: &str = "00000000-0000-4000-8000-000000000000";

/// An account id no server made.
const MISSING_ACCOUNT: &str = "00000000-0000-4000-8000-000000000001";

fn reconcile_path(plan: &str, account: &str) -> String {
    format!("/plans/{plan}/accounts/{account}/reconcile")
}

/// `POST .../reconcile body`, whatever the outcome.
fn reconcile(server: &Server, plan: &str, account: &str, body: &Value) -> Response {
    server.post(&reconcile_path(plan, account), body)
}

/// `POST .../reconcile` with a raw body, whatever the outcome.
fn reconcile_raw(server: &Server, plan: &str, account: &str, body: &str) -> Response {
    server.request_raw("POST", &reconcile_path(plan, account), body)
}

/// Reconciles `account` to `balance` on `date`, asserting `200` and a body holding
/// `account` and `adjustment`; returns the body.
fn reconcile_ok(server: &Server, plan: &str, account: &str, balance: i64, date: &str) -> Value {
    let body = json!({"balance": balance, "date": date});
    let res = reconcile(server, plan, account, &body);
    assert_status(&res, 200, &format!("POST reconcile {body}"));
    let got = res.json();
    assert_fields(
        &got,
        &["account", "adjustment"],
        &format!("POST reconcile {body}"),
    );
    got
}

/// Creates a transaction in `account` with the given `cleared` and category (`None` for
/// a tracking account); returns it.
fn txn(
    server: &Server,
    plan: &str,
    account: &Acct,
    date: &str,
    amount: i64,
    cleared: &str,
    category: Option<&str>,
) -> Value {
    let mut body =
        json!({"account_id": account.id, "date": date, "amount": amount, "cleared": cleared});
    if let Some(c) = category {
        body["category_id"] = json!(c);
    }
    server.create_transaction(plan, &body)
}

/// The plan's payees named exactly `name`.
fn payees_named(server: &Server, plan: &str, name: &str) -> Vec<Value> {
    server
        .payees(plan)
        .into_iter()
        .filter(|p| p["name"] == json!(name))
        .collect()
}

/// The one payee named `ADJUSTMENT_PAYEE`, asserting there is exactly one and that it
/// isn't a transfer payee; returns its id.
fn adjustment_payee(server: &Server, plan: &str, what: &str) -> String {
    let found = payees_named(server, plan, ADJUSTMENT_PAYEE);
    assert_eq!(
        found.len(),
        1,
        "{what}: expected one payee named {ADJUSTMENT_PAYEE:?}, got {found:?}"
    );
    assert_eq!(
        found[0]["transfer_account_id"],
        Value::Null,
        "{what}: the adjustment payee is a transfer payee: {}",
        found[0]
    );
    id_of(&found[0])
}

/// The transaction 14.2 describes.
fn expected_adjustment(
    account: &str,
    date: &str,
    amount: i64,
    payee: &str,
    category: Value,
) -> Value {
    json!({"account_id": account, "date": date, "amount": amount, "payee_id": payee,
           "category_id": category, "memo": null, "cleared": "reconciled", "approved": true,
           "flag_color": null, "transfer_account_id": null, "transfer_transaction_id": null,
           "subtransactions": []})
}

/// Checks a non-null adjustment from a reconcile response: 14.2's fields, every field of
/// a transaction, and that `GET` returns the same. Returns its id.
fn check_adjustment(
    server: &Server,
    plan: &str,
    got: &Value,
    account: &str,
    date: &str,
    amount: i64,
    category: Value,
    what: &str,
) -> String {
    let adj = &got["adjustment"];
    assert!(
        adj.is_object(),
        "{what}: adjustment is {adj}, expected an object"
    );
    assert_fields(adj, &TRANSACTION_FIELDS, what);
    let payee = adjustment_payee(server, plan, what);
    assert_matches(
        adj,
        &expected_adjustment(account, date, amount, &payee, category),
        what,
    );
    let id = id_of(adj);
    assert_eq!(
        spec_fields(&server.transaction(plan, &id)),
        spec_fields(adj),
        "{what}: GET on the adjustment differs from the response"
    );
    id
}

/// Every transaction in the plan, by id, with only the fields the spec names.
fn by_id(server: &Server, plan: &str) -> std::collections::BTreeMap<String, Value> {
    server
        .transactions(plan)
        .iter()
        .map(|t| (id_of(t), spec_fields(t)))
        .collect()
}

/// `t` (spec fields only) with `cleared` set to `cleared`.
fn with_cleared(t: &Value, cleared: &str) -> Value {
    let mut t = spec_fields(t);
    t["cleared"] = json!(cleared);
    t
}

fn make_read_only(dir: &Path) {
    chmod(dir, 0o555);
    let probe = dir.join("probe");
    if fs::write(&probe, b"x").is_ok() {
        let _ = fs::remove_file(&probe);
        chmod(dir, 0o755);
        panic!(
            "test premise: files can still be made in a directory with mode 555 (running as root?)"
        );
    }
}

fn make_writable(dir: &Path) {
    chmod(dir, 0o755);
}

// ---- 14.1 ----

#[test]
fn spec_14_1_returns_the_account_and_a_null_adjustment_when_none_is_needed() {
    let server = Server::start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        100000,
        "cleared",
        Some("ready_to_assign"),
    );
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-03",
        -2000,
        "uncleared",
        Some(&b.groceries),
    );
    let before = server.transactions(&b.plan).len();
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 100000, "2026-10-31");
    assert!(
        got.as_object().unwrap().get("adjustment") == Some(&Value::Null),
        "adjustment should be null when the balances agree: {got}"
    );
    assert_matches(
        &got["account"],
        &json!({"id": b.checking.id, "name": "Checking", "type": "checking", "on_budget": true,
                "closed": false, "note": null, "balance": 98000, "cleared_balance": 100000,
                "uncleared_balance": -2000, "transfer_payee_id": b.checking.payee,
                "payment_category_id": null}),
        "the account in the response",
    );
    assert_eq!(
        server.transactions(&b.plan).len(),
        before,
        "a reconcile that needs no adjustment added a transaction"
    );
}

#[test]
fn spec_14_1_the_response_account_is_the_account_after_the_changes() {
    let server = Server::start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.savings,
        "2026-10-02",
        50000,
        "cleared",
        Some("ready_to_assign"),
    );
    txn(
        &server,
        &b.plan,
        &b.savings,
        "2026-10-05",
        7000,
        "reconciled",
        Some("ready_to_assign"),
    );
    txn(
        &server,
        &b.plan,
        &b.savings,
        "2026-10-06",
        -3000,
        "uncleared",
        Some(&b.groceries),
    );
    let got = reconcile_ok(&server, &b.plan, &b.savings.id, 60000, "2026-10-31");
    let account = &got["account"];
    assert_fields(
        account,
        &[
            "id",
            "name",
            "type",
            "on_budget",
            "closed",
            "note",
            "balance",
            "cleared_balance",
            "uncleared_balance",
            "transfer_payee_id",
            "payment_category_id",
        ],
        "the account in the response",
    );
    assert_matches(
        account,
        &json!({"id": b.savings.id, "balance": 57000, "cleared_balance": 60000,
                "uncleared_balance": -3000}),
        "the account in the response",
    );
    assert_eq!(
        spec_fields(account),
        spec_fields(&server.account(&b.plan, &b.savings.id)),
        "the account in the response differs from GET on it"
    );
}

#[test]
fn spec_14_1_balance_and_date_are_required_and_not_nullable() {
    let server = Server::start();
    let b = Budget::new(&server);
    let cleared = txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        5000,
        "cleared",
        Some("ready_to_assign"),
    );
    let before = server.plan_snapshot(&b.plan);
    // 5000 is the cleared balance, so a valid request would need no adjustment.
    let bodies = [
        json!({}),
        json!({"balance": 5000}),
        json!({"balance": 6000}),
        json!({"date": "2026-10-31"}),
        json!({"balance": null, "date": "2026-10-31"}),
        json!({"balance": 5000, "date": null}),
        json!({"balance": 6000, "date": null}),
        json!({"balance": null, "date": null}),
    ];
    for body in &bodies {
        let res = reconcile(&server, &b.plan, &b.checking.id, body);
        assert_error(&res, 400, &format!("POST reconcile {body}"));
    }
    assert_eq!(
        server.plan_snapshot(&b.plan),
        before,
        "a rejected reconcile changed the plan"
    );
    assert_eq!(
        server.transaction(&b.plan, &id_of(&cleared))["cleared"],
        "cleared"
    );
}

#[test]
fn spec_14_1_balance_must_be_an_amount() {
    let server = Server::start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        5000,
        "cleared",
        Some("ready_to_assign"),
    );
    let before = server.plan_snapshot(&b.plan);
    let values = [
        "1.5",
        "5000.0",
        "6000.0",
        "5e3",
        "6E3",
        "-0.0",
        "1000000000001",
        "-1000000000001",
        "10000000000000000000",
        "\"6000\"",
        "true",
        "[6000]",
        "{\"amount\": 6000}",
    ];
    for v in values {
        let body = format!(r#"{{"balance": {v}, "date": "2026-10-31"}}"#);
        let res = reconcile_raw(&server, &b.plan, &b.checking.id, &body);
        assert_error(&res, 400, &format!("POST reconcile {body}"));
    }
    assert_eq!(
        server.plan_snapshot(&b.plan),
        before,
        "a rejected reconcile changed the plan"
    );
}

#[test]
fn spec_14_1_balance_accepts_the_whole_amount_range() {
    let server = Server::start();
    let b = Budget::new(&server);
    let max = 1_000_000_000_000i64;
    let got = reconcile_ok(&server, &b.plan, &b.wallet.id, max, "2026-10-31");
    assert_eq!(got["adjustment"]["amount"], json!(max), "{got}");
    assert_eq!(got["account"]["cleared_balance"], json!(max), "{got}");
    let got = reconcile_ok(&server, &b.plan, &b.savings.id, -max, "2026-10-31");
    assert_eq!(got["adjustment"]["amount"], json!(-max), "{got}");
    assert_eq!(got["account"]["cleared_balance"], json!(-max), "{got}");
    // -0 is 0 (3.7): no adjustment on an empty account, the whole cleared balance on another.
    let res = reconcile_raw(
        &server,
        &b.plan,
        &b.checking.id,
        r#"{"balance": -0, "date": "2026-10-31"}"#,
    );
    assert_status(&res, 200, "balance -0 on an empty account");
    assert_eq!(res.json()["adjustment"], Value::Null, "{}", res.text());
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        2500,
        "cleared",
        Some("ready_to_assign"),
    );
    let res = reconcile_raw(
        &server,
        &b.plan,
        &b.checking.id,
        r#"{"balance": -0, "date": "2026-10-31"}"#,
    );
    assert_status(&res, 200, "balance -0 on an account with 2.50 cleared");
    let got = res.json();
    assert_eq!(got["adjustment"]["amount"], json!(-2500), "{got}");
    assert_eq!(got["account"]["cleared_balance"], json!(0), "{got}");
}

#[test]
fn spec_14_1_date_must_be_a_date() {
    let server = Server::start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        5000,
        "cleared",
        Some("ready_to_assign"),
    );
    let before = server.plan_snapshot(&b.plan);
    let values = [
        "\"2026-02-30\"",
        "\"2025-02-29\"",
        "\"2026-13-01\"",
        "\"2026-00-10\"",
        "\"2026-10-00\"",
        "\"2026-10-32\"",
        "\"2026-1-01\"",
        "\"2026-10-1\"",
        "\"26-10-01\"",
        "\"1899-12-31\"",
        "\"3000-01-01\"",
        "\"2026-10\"",
        "\"2026/10/31\"",
        "\"2026-10-31T00:00:00\"",
        "\" 2026-10-31\"",
        "\"2026-10-31 \"",
        "\"\"",
        "20261031",
        "true",
        "[\"2026-10-31\"]",
    ];
    // With a balance equal to the cleared balance the date would go unused, and with
    // another it would date the adjustment: either way it must be a date.
    for balance in [5000, 6000] {
        for v in values {
            let body = format!(r#"{{"balance": {balance}, "date": {v}}}"#);
            let res = reconcile_raw(&server, &b.plan, &b.checking.id, &body);
            assert_error(&res, 400, &format!("POST reconcile {body}"));
        }
    }
    assert_eq!(
        server.plan_snapshot(&b.plan),
        before,
        "a rejected reconcile changed the plan"
    );
}

#[test]
fn spec_14_1_accepts_dates_across_the_whole_range() {
    let server = Server::start();
    let b = Budget::new(&server);
    let dates = ["1900-01-01", "2999-12-31", "2024-02-29", "2000-02-29"];
    for (i, date) in dates.iter().enumerate() {
        let balance = 1000 * (i as i64 + 1);
        let got = reconcile_ok(&server, &b.plan, &b.checking.id, balance, date);
        assert_eq!(got["adjustment"]["date"], json!(date), "{got}");
        assert_eq!(got["adjustment"]["amount"], json!(1000), "{got}");
    }
}

#[test]
fn spec_14_1_works_on_a_closed_account() {
    let server = Server::start();
    let b = Budget::new(&server);
    let path = b.path(&format!("/accounts/{}", b.savings.id));
    server.patch_ok(&path, &json!({"closed": true}));
    // A closed account still takes transactions (5.8).
    let t = txn(
        &server,
        &b.plan,
        &b.savings,
        "2026-10-02",
        4000,
        "cleared",
        Some("ready_to_assign"),
    );
    let got = reconcile_ok(&server, &b.plan, &b.savings.id, 4000, "2026-10-31");
    assert_eq!(got["adjustment"], Value::Null, "{got}");
    assert_eq!(
        server.transaction(&b.plan, &id_of(&t))["cleared"],
        "reconciled"
    );
    let got = reconcile_ok(&server, &b.plan, &b.savings.id, 9000, "2026-11-30");
    check_adjustment(
        &server,
        &b.plan,
        &got,
        &b.savings.id,
        "2026-11-30",
        5000,
        json!("ready_to_assign"),
        "reconciling a closed account",
    );
    assert_matches(
        &got["account"],
        &json!({"id": b.savings.id, "closed": true, "balance": 9000, "cleared_balance": 9000,
                "uncleared_balance": 0}),
        "the closed account after reconciling",
    );
    assert_eq!(
        server.account(&b.plan, &b.savings.id)["closed"],
        json!(true),
        "reconciling reopened the account"
    );
}

#[test]
fn spec_14_1_works_on_tracking_accounts() {
    let server = Server::start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.house,
        "2026-10-02",
        300_000_000,
        "cleared",
        None,
    );
    txn(
        &server,
        &b.plan,
        &b.mortgage,
        "2026-10-02",
        -250_000_000,
        "cleared",
        None,
    );
    let got = reconcile_ok(&server, &b.plan, &b.house.id, 310_000_000, "2026-10-31");
    check_adjustment(
        &server,
        &b.plan,
        &got,
        &b.house.id,
        "2026-10-31",
        10_000_000,
        Value::Null,
        "reconciling an otherAsset account",
    );
    assert_matches(
        &got["account"],
        &json!({"id": b.house.id, "on_budget": false, "balance": 310_000_000,
                "cleared_balance": 310_000_000}),
        "otherAsset after reconciling",
    );
    let got = reconcile_ok(&server, &b.plan, &b.mortgage.id, -249_000_000, "2026-10-31");
    check_adjustment(
        &server,
        &b.plan,
        &got,
        &b.mortgage.id,
        "2026-10-31",
        1_000_000,
        Value::Null,
        "reconciling an otherLiability account",
    );
    assert_matches(
        &got["account"],
        &json!({"id": b.mortgage.id, "on_budget": false, "balance": -249_000_000,
                "cleared_balance": -249_000_000}),
        "otherLiability after reconciling",
    );
}

#[test]
fn spec_14_1_works_on_every_account_type() {
    let server = Server::start();
    let b = Budget::new(&server);
    let accounts = [
        (&b.checking, true),
        (&b.savings, true),
        (&b.wallet, true),
        (&b.visa, true),
        (&b.loc, true),
        (&b.house, false),
        (&b.mortgage, false),
    ];
    for (i, (account, on_budget)) in accounts.iter().enumerate() {
        let amount = -(i as i64 + 1) * 1000;
        let got = reconcile_ok(&server, &b.plan, &account.id, amount, "2026-10-31");
        let category = if *on_budget {
            json!("ready_to_assign")
        } else {
            Value::Null
        };
        check_adjustment(
            &server,
            &b.plan,
            &got,
            &account.id,
            "2026-10-31",
            amount,
            category,
            &format!("reconciling account {i}"),
        );
        assert_matches(
            &got["account"],
            &json!({"id": account.id, "balance": amount, "cleared_balance": amount,
                    "uncleared_balance": 0}),
            &format!("account {i} after reconciling"),
        );
    }
}

#[test]
fn spec_14_1_a_path_naming_no_account_returns_404() {
    let server = Server::start();
    let b = Budget::new(&server);
    let other = server.plan_id("Other");
    let other_account = id_of(&server.add_account(&other, "Elsewhere", "checking", 0));
    let before = server.plan_snapshot(&b.plan);
    let good = json!({"balance": 1000, "date": "2026-10-31"});
    let paths = [
        reconcile_path(MISSING_PLAN, &b.checking.id),
        reconcile_path(&b.plan, MISSING_ACCOUNT),
        reconcile_path(&b.plan, &other_account),
        reconcile_path(&other, &b.checking.id),
        reconcile_path(&b.plan, &b.checking.payee),
        reconcile_path(&b.plan, &b.visa_payment),
        reconcile_path(&b.plan, &b.groceries),
        reconcile_path(&b.plan, "ready_to_assign"),
    ];
    for path in &paths {
        let res = server.post(path, &good);
        assert_error(&res, 404, &format!("POST {path}"));
        // 404 comes before 400 (3.4).
        let res = server.request_raw("POST", path, r#"{"balance": "x"}"#);
        assert_error(&res, 404, &format!("POST {path} with a bad body"));
        let res = server.request_raw("POST", path, "not json");
        assert_error(
            &res,
            404,
            &format!("POST {path} with a body that isn't JSON"),
        );
    }
    assert_eq!(
        server.plan_snapshot(&b.plan),
        before,
        "a 404 changed the plan"
    );
    assert!(
        server.transactions(&other).is_empty(),
        "a 404 added a transaction to the other plan"
    );
}

#[test]
fn spec_14_1_other_methods_on_the_reconcile_path_return_405() {
    let server = Server::start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        5000,
        "cleared",
        Some("ready_to_assign"),
    );
    let before = server.plan_snapshot(&b.plan);
    let body = Some(br#"{"balance": 1000, "date": "2026-10-31"}"#.to_vec());
    for path in [
        reconcile_path(&b.plan, &b.checking.id),
        // 405 comes before 404 (3.4).
        reconcile_path(&b.plan, MISSING_ACCOUNT),
        reconcile_path(MISSING_PLAN, MISSING_ACCOUNT),
    ] {
        for method in ["GET", "PUT", "PATCH", "DELETE"] {
            let res = server.request_bytes(method, &path, body.clone());
            assert_error(&res, 405, &format!("{method} {path}"));
            let res = server.request_bytes(method, &path, None);
            assert_error(&res, 405, &format!("{method} {path} without a body"));
        }
    }
    assert_eq!(
        server.plan_snapshot(&b.plan),
        before,
        "a 405 changed the plan"
    );
}

#[test]
fn spec_14_1_a_body_that_is_not_a_json_object_returns_400() {
    let server = Server::start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        5000,
        "cleared",
        Some("ready_to_assign"),
    );
    let before = server.plan_snapshot(&b.plan);
    let path = reconcile_path(&b.plan, &b.checking.id);
    let missing = server.request_bytes("POST", &path, None);
    assert_error(&missing, 400, "POST reconcile without a body");
    for body in [
        "",
        "not json",
        "{\"balance\": 1000, \"date\": \"2026-10-31\"",
        "[{\"balance\": 1000, \"date\": \"2026-10-31\"}]",
        "null",
        "1000",
        "\"2026-10-31\"",
    ] {
        let res = server.request_raw("POST", &path, body);
        assert_error(&res, 400, &format!("POST reconcile {body:?}"));
    }
    assert_eq!(
        server.plan_snapshot(&b.plan),
        before,
        "a 400 changed the plan"
    );
}

// ---- 14.2 ----

#[test]
fn spec_14_2_adds_an_adjustment_with_the_fields_the_clause_gives() {
    let server = Server::start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        100000,
        "cleared",
        Some("ready_to_assign"),
    );
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 112345, "2026-10-20");
    let id = check_adjustment(
        &server,
        &b.plan,
        &got,
        &b.checking.id,
        "2026-10-20",
        12345,
        json!("ready_to_assign"),
        "a positive adjustment",
    );
    assert!(is_lowercase_v4_uuid(&id), "adjustment id {id:?}");
    let listed: Vec<Value> = server
        .transactions(&b.plan)
        .into_iter()
        .filter(|t| t["id"] == json!(id))
        .collect();
    assert_eq!(listed.len(), 1, "the adjustment isn't listed once");
    assert_eq!(spec_fields(&listed[0]), spec_fields(&got["adjustment"]));
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 2345, "2026-10-21");
    check_adjustment(
        &server,
        &b.plan,
        &got,
        &b.checking.id,
        "2026-10-21",
        -110000,
        json!("ready_to_assign"),
        "a negative adjustment",
    );
}

#[test]
fn spec_14_2_the_adjustment_is_the_difference_from_the_cleared_balance() {
    let server = Server::start();
    let b = Budget::new(&server);
    // cleared_balance 100000 + 20000 = 120000; balance 120000 - 30000 = 90000.
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        100000,
        "cleared",
        Some("ready_to_assign"),
    );
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-03",
        20000,
        "reconciled",
        Some("ready_to_assign"),
    );
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-04",
        -30000,
        "uncleared",
        Some(&b.groceries),
    );
    // The bank's balance equals the account's whole balance but not its cleared one.
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 90000, "2026-10-31");
    check_adjustment(
        &server,
        &b.plan,
        &got,
        &b.checking.id,
        "2026-10-31",
        -30000,
        json!("ready_to_assign"),
        "reconciling to the whole balance",
    );
    assert_matches(
        &got["account"],
        &json!({"balance": 60000, "cleared_balance": 90000, "uncleared_balance": -30000}),
        "after the first reconcile",
    );
    // Now the cleared balance is 90000 and the whole balance 60000: reconciling to the
    // cleared balance needs no adjustment, though it differs from the whole balance.
    let count = server.transactions(&b.plan).len();
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 90000, "2026-11-30");
    assert_eq!(got["adjustment"], Value::Null, "{got}");
    assert_eq!(server.transactions(&b.plan).len(), count);
}

#[test]
fn spec_14_2_split_and_transfer_amounts_count_in_the_cleared_balance() {
    let server = Server::start();
    let b = Budget::new(&server);
    server.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-02", "amount": -9000, "cleared": "cleared",
                "subtransactions": [{"amount": -6000, "category_id": b.groceries},
                                    {"amount": -3000, "category_id": b.household}]}),
    );
    server.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-03", "amount": -1000, "cleared": "cleared",
                "payee_id": b.savings.payee}),
    );
    // Cleared balance: -9000 - 1000 = -10000.
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, -10500, "2026-10-31");
    check_adjustment(
        &server,
        &b.plan,
        &got,
        &b.checking.id,
        "2026-10-31",
        -500,
        json!("ready_to_assign"),
        "after a split and a transfer",
    );
}

#[test]
fn spec_14_2_an_equal_balance_adds_no_transaction_or_payee() {
    let server = Server::start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        5000,
        "cleared",
        Some("ready_to_assign"),
    );
    let payees = server.payees(&b.plan);
    let transactions = server.transactions(&b.plan).len();
    reconcile_ok(&server, &b.plan, &b.checking.id, 5000, "2026-10-31");
    reconcile_ok(&server, &b.plan, &b.house.id, 0, "2026-10-31");
    assert_eq!(server.transactions(&b.plan).len(), transactions);
    assert_eq!(
        server.payees(&b.plan),
        payees,
        "a reconcile without an adjustment changed the payees"
    );
}

#[test]
fn spec_14_2_the_payee_is_created_once_and_then_found() {
    let server = Server::start();
    let b = Budget::new(&server);
    let before = server.payees(&b.plan);
    let first = reconcile_ok(&server, &b.plan, &b.checking.id, 1000, "2026-10-31");
    let payee = adjustment_payee(&server, &b.plan, "after the first adjustment");
    assert_eq!(first["adjustment"]["payee_id"], json!(payee));
    let after = server.payees(&b.plan);
    assert_eq!(after.len(), before.len() + 1, "payees: {after:?}");
    assert_eq!(
        server.get_json(&b.path(&format!("/payees/{payee}"))),
        json!({"id": payee, "name": ADJUSTMENT_PAYEE, "transfer_account_id": null}),
        "GET on the adjustment payee"
    );
    let second = reconcile_ok(&server, &b.plan, &b.house.id, 2000, "2026-10-31");
    let third = reconcile_ok(&server, &b.plan, &b.checking.id, 3000, "2026-11-30");
    for got in [&second, &third] {
        assert_eq!(got["adjustment"]["payee_id"], json!(payee), "{got}");
    }
    assert_eq!(
        adjustment_payee(&server, &b.plan, "after three adjustments"),
        payee
    );
    assert_eq!(server.payees(&b.plan).len(), before.len() + 1);
}

#[test]
fn spec_14_2_an_existing_payee_of_that_name_is_used() {
    let server = Server::start();
    let b = Budget::new(&server);
    let existing = id_of(&server.create_payee(&b.plan, ADJUSTMENT_PAYEE));
    let count = server.payees(&b.plan).len();
    let got = reconcile_ok(&server, &b.plan, &b.visa.id, -4000, "2026-10-31");
    assert_eq!(got["adjustment"]["payee_id"], json!(existing), "{got}");
    assert_eq!(server.payees(&b.plan).len(), count, "a payee was created");
    // Renamed, it no longer has the name, so the next adjustment gets a new payee.
    server.patch_ok(
        &b.path(&format!("/payees/{existing}")),
        &json!({"name": "Old adjustments"}),
    );
    let got = reconcile_ok(&server, &b.plan, &b.visa.id, -5000, "2026-11-30");
    let fresh = adjustment_payee(&server, &b.plan, "after renaming the first payee");
    assert_ne!(fresh, existing);
    assert_eq!(got["adjustment"]["payee_id"], json!(fresh), "{got}");
}

#[test]
fn spec_14_2_the_payee_name_must_match_exactly() {
    let server = Server::start();
    let b = Budget::new(&server);
    let near: Vec<String> = [
        "reconciliation balance adjustment",
        "Reconciliation Balance Adjustment ",
        " Reconciliation Balance Adjustment",
        "Reconciliation  Balance Adjustment",
        "Reconciliation Balance Adjustments",
    ]
    .iter()
    .map(|n| id_of(&server.create_payee(&b.plan, n)))
    .collect();
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 1000, "2026-10-31");
    let payee = adjustment_payee(&server, &b.plan, "with near-miss names");
    assert!(!near.contains(&payee), "a payee with another name was used");
    assert_eq!(got["adjustment"]["payee_id"], json!(payee), "{got}");
}

#[test]
fn spec_14_2_on_budget_adjustments_are_ready_to_assign_and_tracking_ones_have_none() {
    let server = Server::start();
    let b = Budget::new(&server);
    for (account, category) in [
        (&b.checking, json!("ready_to_assign")),
        (&b.wallet, json!("ready_to_assign")),
        (&b.loc, json!("ready_to_assign")),
        (&b.house, Value::Null),
        (&b.mortgage, Value::Null),
    ] {
        for (balance, date) in [(7000, "2026-10-31"), (-3000, "2026-11-30")] {
            let got = reconcile_ok(&server, &b.plan, &account.id, balance, date);
            assert_eq!(got["adjustment"]["category_id"], category, "{got}");
            let id = id_of(&got["adjustment"]);
            assert_eq!(
                server.transaction(&b.plan, &id)["category_id"],
                category,
                "GET on the adjustment"
            );
        }
    }
}

#[test]
fn spec_14_2_cash_adjustments_are_income_and_others_leave_the_month_alone() {
    let server = Server::start();
    let b = Budget::new(&server);
    server.assign(&b.plan, "2026-10", &b.groceries, 1000);
    let month = |m: &str| server.month(&b.plan, m);
    assert_eq!(month("2026-10")["income"], json!(0));
    reconcile_ok(&server, &b.plan, &b.checking.id, 50000, "2026-10-15");
    let m = month("2026-10");
    assert_matches(
        &m,
        &json!({"income": 50000, "assigned": 1000, "ready_to_assign": 49000}),
        "after a positive adjustment in checking",
    );
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-16",
        -2000,
        "cleared",
        Some(&b.groceries),
    );
    reconcile_ok(&server, &b.plan, &b.checking.id, 45000, "2026-10-20");
    assert_matches(
        &month("2026-10"),
        &json!({"income": 47000, "ready_to_assign": 46000}),
        "after a negative adjustment in checking",
    );
    reconcile_ok(&server, &b.plan, &b.wallet.id, 700, "2026-11-02");
    assert_matches(
        &month("2026-11"),
        &json!({"income": 700}),
        "after an adjustment in a cash account",
    );
    let october = month("2026-10");
    let november = month("2026-11");
    reconcile_ok(&server, &b.plan, &b.visa.id, -8000, "2026-10-21");
    reconcile_ok(&server, &b.plan, &b.house.id, 900000, "2026-10-22");
    reconcile_ok(&server, &b.plan, &b.mortgage.id, -900000, "2026-11-22");
    assert_eq!(
        month("2026-10"),
        october,
        "credit and tracking adjustments changed October"
    );
    assert_eq!(
        month("2026-11"),
        november,
        "credit and tracking adjustments changed November"
    );
}

#[test]
fn spec_14_2_ignores_transaction_fields_in_the_request() {
    let server = Server::start();
    let b = Budget::new(&server);
    let shop = id_of(&server.create_payee(&b.plan, "Shop"));
    let body = json!({"balance": 4000, "date": "2026-10-31", "amount": 1, "memo": "note",
                      "payee_id": shop, "payee_name": "Other", "category_id": b.groceries,
                      "cleared": "uncleared", "approved": false, "flag_color": "red",
                      "account_id": b.savings.id, "subtransactions": [{"amount": 4000, "category_id": b.groceries}]});
    let res = reconcile(&server, &b.plan, &b.checking.id, &body);
    assert_status(&res, 200, "POST reconcile with extra fields");
    let got = res.json();
    check_adjustment(
        &server,
        &b.plan,
        &got,
        &b.checking.id,
        "2026-10-31",
        4000,
        json!("ready_to_assign"),
        "an adjustment from a request with transaction fields",
    );
    assert!(
        payees_named(&server, &b.plan, "Other").is_empty(),
        "payee_name in the request made a payee"
    );
    assert_eq!(server.balances(&b.plan, &b.savings.id), (0, 0, 0));
}

#[test]
fn spec_14_2_the_adjustment_may_be_dated_before_or_after_other_transactions() {
    let server = Server::start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-10",
        5000,
        "cleared",
        Some("ready_to_assign"),
    );
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 6000, "2026-09-01");
    check_adjustment(
        &server,
        &b.plan,
        &got,
        &b.checking.id,
        "2026-09-01",
        1000,
        json!("ready_to_assign"),
        "an adjustment dated before the account's transactions",
    );
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 7000, "2031-06-15");
    check_adjustment(
        &server,
        &b.plan,
        &got,
        &b.checking.id,
        "2031-06-15",
        1000,
        json!("ready_to_assign"),
        "an adjustment dated years ahead",
    );
    let dates: Vec<Value> = server
        .transactions_where(&b.plan, &format!("account_id={}", b.checking.id))
        .iter()
        .map(|t| t["date"].clone())
        .collect();
    assert_eq!(
        dates,
        vec![
            json!("2026-09-01"),
            json!("2026-10-10"),
            json!("2031-06-15")
        ],
        "the account's transactions by date"
    );
}

// ---- 14.3 ----

#[test]
fn spec_14_3_example_reconciles_checking() {
    let server = Server::start();
    let plan = server.plan_id("Household");
    let checking = server.create_account(
        &plan,
        &json!({"name": "Checking", "type": "checking", "starting_balance": 2500000, "starting_date": "2026-10-01"}),
    );
    let checking_id = id_of(&checking);
    let group = id_of(&server.create_group(&plan, "Everyday"));
    let groceries = id_of(&server.create_category(&plan, &group, "Groceries"));
    let start = server.transactions(&plan)[0].clone();
    let shop = server.create_transaction(
        &plan,
        &json!({"account_id": checking_id, "date": "2026-10-04", "amount": -120000,
                "payee_name": "Corner Shop", "category_id": groceries, "cleared": "cleared"}),
    );
    let pending = server.create_transaction(
        &plan,
        &json!({"account_id": checking_id, "date": "2026-10-12", "amount": -35000,
                "category_id": groceries}),
    );
    assert_eq!(
        pending["cleared"], "uncleared",
        "test premise: 8.1's default"
    );
    let res = reconcile(
        &server,
        &plan,
        &checking_id,
        &json!({"balance": 2375500, "date": "2026-10-31"}),
    );
    assert_status(&res, 200, "the example's reconcile");
    let got = res.json();
    let payee = adjustment_payee(&server, &plan, "the example");
    assert_matches(
        &got,
        &json!({"account": {"id": checking_id, "name": "Checking", "type": "checking", "on_budget": true,
                            "closed": false, "note": null, "balance": 2340500, "cleared_balance": 2375500,
                            "uncleared_balance": -35000, "transfer_payee_id": checking["transfer_payee_id"],
                            "payment_category_id": null},
                "adjustment": {"account_id": checking_id, "date": "2026-10-31",
                               "amount": -4500, "payee_id": payee, "category_id": "ready_to_assign",
                               "memo": null, "cleared": "reconciled", "approved": true, "flag_color": null,
                               "transfer_account_id": null, "transfer_transaction_id": null, "subtransactions": []}}),
        "the example's response",
    );
    assert_fields(
        &got["adjustment"],
        &TRANSACTION_FIELDS,
        "the example's adjustment",
    );
    for (t, cleared) in [
        (&start, "reconciled"),
        (&shop, "reconciled"),
        (&pending, "uncleared"),
    ] {
        assert_eq!(
            spec_fields(&server.transaction(&plan, &id_of(t))),
            with_cleared(t, cleared),
            "after the example's reconcile"
        );
    }
    assert_eq!(
        spec_fields(&server.account(&plan, &checking_id)),
        spec_fields(&got["account"]),
        "GET on Checking after the example"
    );
}

#[test]
fn spec_14_3_only_cleared_transactions_become_reconciled_and_nothing_else_changes() {
    let server = Server::start();
    let b = Budget::new(&server);
    let shop = id_of(&server.create_payee(&b.plan, "Shop"));
    let rich = server.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-03", "amount": -4200, "payee_id": shop,
                "category_id": b.groceries, "memo": "milk", "cleared": "cleared", "approved": false,
                "flag_color": "purple"}),
    );
    let cleared = [
        rich,
        txn(
            &server,
            &b.plan,
            &b.checking,
            "2026-10-01",
            90000,
            "cleared",
            Some("ready_to_assign"),
        ),
        // Dated after the reconcile's date: every cleared transaction counts.
        txn(
            &server,
            &b.plan,
            &b.checking,
            "2026-12-25",
            -1500,
            "cleared",
            Some(&b.household),
        ),
    ];
    let uncleared = [
        txn(
            &server,
            &b.plan,
            &b.checking,
            "2026-10-05",
            -700,
            "uncleared",
            Some(&b.groceries),
        ),
        txn(
            &server,
            &b.plan,
            &b.checking,
            "2026-09-05",
            300,
            "uncleared",
            Some("ready_to_assign"),
        ),
    ];
    let reconciled = [txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-09-30",
        1000,
        "reconciled",
        Some("ready_to_assign"),
    )];
    // Cleared balance 90000 - 4200 - 1500 + 1000 = 85300.
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 85300, "2026-10-31");
    assert_eq!(got["adjustment"], Value::Null, "{got}");
    for t in &cleared {
        assert_eq!(
            spec_fields(&server.transaction(&b.plan, &id_of(t))),
            with_cleared(t, "reconciled"),
            "a cleared transaction after reconciling"
        );
    }
    for t in uncleared.iter().chain(&reconciled) {
        assert_eq!(
            spec_fields(&server.transaction(&b.plan, &id_of(t))),
            spec_fields(t),
            "an uncleared or reconciled transaction after reconciling"
        );
    }
    assert_matches(
        &got["account"],
        &json!({"balance": 84900, "cleared_balance": 85300, "uncleared_balance": -400}),
        "the account after reconciling",
    );
}

#[test]
fn spec_14_3_transactions_in_other_accounts_and_plans_are_left_alone() {
    let server = Server::start();
    let b = Budget::new(&server);
    let other = Budget::new(&server);
    let mine = txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        1000,
        "cleared",
        Some("ready_to_assign"),
    );
    let others = [
        txn(
            &server,
            &b.plan,
            &b.savings,
            "2026-10-02",
            2000,
            "cleared",
            Some("ready_to_assign"),
        ),
        txn(
            &server,
            &b.plan,
            &b.visa,
            "2026-10-02",
            -3000,
            "cleared",
            Some(&b.groceries),
        ),
        txn(
            &server,
            &b.plan,
            &b.house,
            "2026-10-02",
            4000,
            "cleared",
            None,
        ),
    ];
    let elsewhere = txn(
        &server,
        &other.plan,
        &other.checking,
        "2026-10-02",
        1000,
        "cleared",
        Some("ready_to_assign"),
    );
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 1500, "2026-10-31");
    assert_eq!(got["adjustment"]["amount"], json!(500), "{got}");
    assert_eq!(
        server.transaction(&b.plan, &id_of(&mine))["cleared"],
        "reconciled"
    );
    for t in &others {
        assert_eq!(
            spec_fields(&server.transaction(&b.plan, &id_of(t))),
            spec_fields(t),
            "a transaction in another account"
        );
    }
    assert_eq!(
        spec_fields(&server.transaction(&other.plan, &id_of(&elsewhere))),
        spec_fields(&elsewhere),
        "a transaction in another plan"
    );
    assert_eq!(
        server.transactions(&other.plan).len(),
        1,
        "the other plan got an adjustment"
    );
    assert!(
        payees_named(&server, &other.plan, ADJUSTMENT_PAYEE).is_empty(),
        "the other plan got the adjustment payee"
    );
}

#[test]
fn spec_14_3_reconciles_only_this_accounts_half_of_a_transfer() {
    let server = Server::start();
    let b = Budget::new(&server);
    let out = server.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -5000,
                "payee_id": b.savings.payee, "cleared": "cleared"}),
    );
    let in_id = str_field(&out, "transfer_transaction_id");
    let inn = server.patch_transaction_ok(&b.plan, &in_id, &json!({"cleared": "cleared"}));
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, -5000, "2026-10-31");
    assert_eq!(got["adjustment"], Value::Null, "{got}");
    assert_eq!(
        spec_fields(&server.transaction(&b.plan, &id_of(&out))),
        with_cleared(&out, "reconciled"),
        "Checking's half"
    );
    assert_eq!(
        spec_fields(&server.transaction(&b.plan, &in_id)),
        spec_fields(&inn),
        "Savings' half after reconciling Checking"
    );
    let got = reconcile_ok(&server, &b.plan, &b.savings.id, 5000, "2026-10-31");
    assert_eq!(got["adjustment"], Value::Null, "{got}");
    assert_eq!(
        spec_fields(&server.transaction(&b.plan, &in_id)),
        with_cleared(&inn, "reconciled"),
        "Savings' half after reconciling Savings"
    );
    assert_eq!(
        server.transaction(&b.plan, &id_of(&out))["cleared"],
        "reconciled"
    );
}

#[test]
fn spec_14_3_a_cleared_split_is_reconciled_whole() {
    let server = Server::start();
    let b = Budget::new(&server);
    let split = server.create_transaction(
        &b.plan,
        &json!({"account_id": b.visa.id, "date": "2026-10-06", "amount": -9000, "cleared": "cleared",
                "payee_name": "Megastore",
                "subtransactions": [{"amount": -6000, "category_id": b.groceries},
                                    {"amount": -3000, "category_id": b.household, "memo": "bulbs"}]}),
    );
    let got = reconcile_ok(&server, &b.plan, &b.visa.id, -9000, "2026-10-31");
    assert_eq!(got["adjustment"], Value::Null, "{got}");
    assert_eq!(
        spec_fields(&server.transaction(&b.plan, &id_of(&split))),
        with_cleared(&split, "reconciled"),
        "the split after reconciling"
    );
}

#[test]
fn spec_14_3_the_adjustment_and_cleared_transactions_end_up_reconciled() {
    let server = Server::start();
    let b = Budget::new(&server);
    let t = txn(
        &server,
        &b.plan,
        &b.wallet,
        "2026-10-02",
        3000,
        "cleared",
        Some("ready_to_assign"),
    );
    let u = txn(
        &server,
        &b.plan,
        &b.wallet,
        "2026-10-03",
        -500,
        "uncleared",
        Some(&b.groceries),
    );
    let got = reconcile_ok(&server, &b.plan, &b.wallet.id, 2000, "2026-10-31");
    let adj = id_of(&got["adjustment"]);
    let listed = by_id(&server, &b.plan);
    assert_eq!(listed.len(), 3, "{listed:?}");
    assert_eq!(listed[&id_of(&t)]["cleared"], "reconciled");
    assert_eq!(listed[&id_of(&u)]["cleared"], "uncleared");
    assert_eq!(listed[&adj]["cleared"], "reconciled");
    assert_matches(
        &got["account"],
        &json!({"balance": 1500, "cleared_balance": 2000, "uncleared_balance": -500}),
        "Wallet after reconciling",
    );
}

#[test]
fn spec_14_3_reconciling_again_changes_nothing_more() {
    let server = Server::start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        3000,
        "cleared",
        Some("ready_to_assign"),
    );
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-03",
        -500,
        "uncleared",
        Some(&b.groceries),
    );
    let first = reconcile_ok(&server, &b.plan, &b.checking.id, 4000, "2026-10-31");
    assert!(first["adjustment"].is_object(), "{first}");
    let before = server.plan_snapshot(&b.plan);
    let second = reconcile_ok(&server, &b.plan, &b.checking.id, 4000, "2026-11-30");
    assert_eq!(second["adjustment"], Value::Null, "{second}");
    assert_eq!(
        spec_fields(&second["account"]),
        spec_fields(&first["account"])
    );
    assert_eq!(
        server.plan_snapshot(&b.plan),
        before,
        "the second reconcile changed the plan"
    );
}

#[test]
fn spec_14_3_later_cleared_transactions_are_reconciled_by_the_next_reconcile() {
    let server = Server::start();
    let b = Budget::new(&server);
    let a = txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        3000,
        "cleared",
        Some("ready_to_assign"),
    );
    reconcile_ok(&server, &b.plan, &b.checking.id, 3000, "2026-10-31");
    let c = txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-11-02",
        -1000,
        "cleared",
        Some(&b.groceries),
    );
    let u = txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-11-03",
        -200,
        "uncleared",
        Some(&b.groceries),
    );
    // A reconciled transaction set back to cleared is reconciled again.
    server.patch_transaction_ok(&b.plan, &id_of(&a), &json!({"cleared": "cleared"}));
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 2000, "2026-11-30");
    assert_eq!(got["adjustment"], Value::Null, "{got}");
    let listed = by_id(&server, &b.plan);
    assert_eq!(listed[&id_of(&a)]["cleared"], "reconciled");
    assert_eq!(listed[&id_of(&c)]["cleared"], "reconciled");
    assert_eq!(listed[&id_of(&u)]["cleared"], "uncleared");
}

// ---- 3.1, 3.11 ----

#[test]
fn spec_3_1_reconcile_responses_have_json_content_type() {
    let server = Server::start();
    let b = Budget::new(&server);
    let path = reconcile_path(&b.plan, &b.checking.id);
    for (body, status) in [
        (r#"{"balance": 1000, "date": "2026-10-31"}"#, 200),
        (r#"{"balance": 1000, "date": "2026-10-31"}"#, 200),
        (r#"{"balance": 1000}"#, 400),
    ] {
        let res = server.request_raw("POST", &path, body);
        assert_status(&res, status, &format!("POST reconcile {body}"));
        assert!(
            res.is_json_content_type(),
            "POST reconcile {body}: Content-Type {:?}",
            res.content_type
        );
    }
}

#[test]
fn spec_3_11_concurrent_reconciles_to_one_balance_add_one_adjustment() {
    let server = Server::start();
    let b = Budget::new(&server);
    let remote = server.remote();
    let path = reconcile_path(&b.plan, &b.checking.id);
    for round in 1..=6i64 {
        let balance = round * 1000;
        let body = json!({"balance": balance, "date": "2026-10-31"});
        let results: Vec<Result<Response, String>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    let remote = remote.clone();
                    let path = path.clone();
                    let body = body.clone();
                    s.spawn(move || remote.try_request("POST", &path, Some(&body)))
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let mut made = 0;
        for r in results {
            let res = r.unwrap_or_else(|e| panic!("round {round}: request failed: {e}"));
            assert_status(&res, 200, &format!("round {round}"));
            let got = res.json();
            if got["adjustment"].is_object() {
                assert_eq!(
                    got["adjustment"]["amount"],
                    json!(1000),
                    "round {round}: {got}"
                );
                made += 1;
            } else {
                assert_eq!(got["adjustment"], Value::Null, "round {round}: {got}");
            }
            assert_eq!(
                got["account"]["cleared_balance"],
                json!(balance),
                "round {round}: {got}"
            );
        }
        assert_eq!(
            made, 1,
            "round {round}: {made} responses carried an adjustment"
        );
        assert_eq!(
            server.transactions(&b.plan).len(),
            round as usize,
            "round {round}: transactions"
        );
        assert_eq!(
            server.balances(&b.plan, &b.checking.id),
            (balance, balance, 0)
        );
    }
    adjustment_payee(&server, &b.plan, "after concurrent reconciles");
}

#[test]
fn spec_3_11_concurrent_reconciles_of_new_accounts_make_one_payee() {
    let server = Server::start();
    for round in 0..4 {
        let plan = server.plan_id(&format!("Plan {round}"));
        let accounts: Vec<String> = (0..6)
            .map(|i| id_of(&server.add_account(&plan, &format!("A{i}"), "checking", 0)))
            .collect();
        let remote = server.remote();
        let results: Vec<Result<Response, String>> = std::thread::scope(|s| {
            let handles: Vec<_> = accounts
                .iter()
                .map(|a| {
                    let remote = remote.clone();
                    let path = reconcile_path(&plan, a);
                    s.spawn(move || {
                        remote.try_request(
                            "POST",
                            &path,
                            Some(&json!({"balance": 1000, "date": "2026-10-31"})),
                        )
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let mut payees = std::collections::BTreeSet::new();
        for r in results {
            let res = r.unwrap_or_else(|e| panic!("round {round}: request failed: {e}"));
            assert_status(&res, 200, &format!("round {round}"));
            payees.insert(res.json()["adjustment"]["payee_id"].to_string());
        }
        assert_eq!(
            payees.len(),
            1,
            "round {round}: adjustments used payees {payees:?}"
        );
        adjustment_payee(&server, &plan, &format!("round {round}"));
    }
}

// ---- 15.5, 15.10, and 3.4 with a failed save ----

#[test]
fn spec_15_5_reconciliations_survive_a_kill() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        100000,
        "cleared",
        Some("ready_to_assign"),
    );
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-03",
        -2500,
        "uncleared",
        Some(&b.groceries),
    );
    txn(
        &server,
        &b.plan,
        &b.savings,
        "2026-10-02",
        7000,
        "cleared",
        Some("ready_to_assign"),
    );
    txn(
        &server,
        &b.plan,
        &b.visa,
        "2026-10-04",
        -9000,
        "cleared",
        Some(&b.groceries),
    );
    txn(
        &server,
        &b.plan,
        &b.house,
        "2026-10-02",
        500000,
        "cleared",
        None,
    );
    reconcile_ok(&server, &b.plan, &b.checking.id, 98000, "2026-10-31");
    reconcile_ok(&server, &b.plan, &b.savings.id, 7000, "2026-10-31");
    server.restart();
    reconcile_ok(&server, &b.plan, &b.house.id, 510000, "2026-10-31");
    let payee = adjustment_payee(&server, &b.plan, "after the first restart");
    let months = months_between("2026-09", "2026-12");
    let before = server.everything(&months);
    server.restart();
    assert_same_data(&server.everything(&months), &before, "after a restart");
    // The adjustment payee is still found by name, and the cleared Visa purchase is still
    // there to reconcile.
    let got = reconcile_ok(&server, &b.plan, &b.visa.id, -10000, "2026-11-30");
    assert_eq!(got["adjustment"]["payee_id"], json!(payee), "{got}");
    let before = server.everything(&months);
    server.restart();
    assert_same_data(
        &server.everything(&months),
        &before,
        "after another restart",
    );
    let statuses: Vec<(String, String)> = server
        .transactions(&b.plan)
        .iter()
        .map(|t| (str_field(t, "account_id"), str_field(t, "cleared")))
        .collect();
    for (account, cleared) in &statuses {
        if *account == b.checking.id && cleared == "uncleared" {
            continue;
        }
        assert_eq!(
            cleared, "reconciled",
            "transactions after restarts: {statuses:?}"
        );
    }
}

#[test]
fn spec_15_10_a_reconcile_that_cannot_be_saved_changes_nothing() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        100000,
        "cleared",
        Some("ready_to_assign"),
    );
    txn(
        &server,
        &b.plan,
        &b.savings,
        "2026-10-02",
        7000,
        "cleared",
        Some("ready_to_assign"),
    );
    txn(
        &server,
        &b.plan,
        &b.house,
        "2026-10-02",
        500000,
        "cleared",
        None,
    );
    let months = months_between("2026-09", "2026-12");
    let requests = [
        (b.checking.id.clone(), 95000),
        (b.savings.id.clone(), 7000),
        (b.house.id.clone(), 400000),
        (b.wallet.id.clone(), 1200),
    ];
    make_read_only(dir.path());
    let mut statuses = Vec::new();
    for (account, balance) in &requests {
        let what = format!("reconciling {account} to {balance} with the data directory read-only");
        let before = server.everything(&months);
        let res = reconcile(
            &server,
            &b.plan,
            account,
            &json!({"balance": balance, "date": "2026-10-31"}),
        );
        // (If this panics, dropping `dir` gives the permission back.)
        match res.status {
            500 => {
                assert_error(&res, 500, &what);
                assert_same_data(&server.everything(&months), &before, &what);
            }
            200 => {}
            other => panic!("{what}: status {other}: {}", res.text()),
        }
        statuses.push(res.status);
    }
    let last = server.everything(&months);
    make_writable(dir.path());
    eprintln!("statuses with the data directory read-only: {statuses:?}");
    server.restart();
    assert_same_data(
        &server.everything(&months),
        &last,
        "after a restart: what was acknowledged, and nothing else",
    );
    // Once the directory is writable again, each reconcile can be made.
    for (account, balance) in &requests {
        let got = reconcile_ok(&server, &b.plan, account, *balance, "2026-10-31");
        assert_eq!(got["account"]["cleared_balance"], json!(balance), "{got}");
    }
    let last = server.everything(&months);
    server.restart();
    assert_same_data(
        &server.everything(&months),
        &last,
        "after the later reconciles",
    );
}

#[test]
fn spec_3_4_reconcile_errors_come_before_a_failed_save() {
    let dir = DataDir::new();
    let server = dir.start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking,
        "2026-10-02",
        100000,
        "cleared",
        Some("ready_to_assign"),
    );
    let months = months_between("2026-09", "2026-11");
    let before = server.everything(&months);
    let good = Some(r#"{"balance": 1000, "date": "2026-10-31"}"#);
    let cases: Vec<(&str, String, Option<&str>, u16)> = vec![
        (
            "POST",
            reconcile_path(&b.plan, &b.checking.id),
            Some(r#"{"balance": 1000}"#),
            400,
        ),
        (
            "POST",
            reconcile_path(&b.plan, &b.checking.id),
            Some(r#"{"balance": 1.5, "date": "2026-10-31"}"#),
            400,
        ),
        (
            "POST",
            reconcile_path(&b.plan, &b.checking.id),
            Some("not json"),
            400,
        ),
        ("POST", reconcile_path(&b.plan, MISSING_ACCOUNT), good, 404),
        (
            "POST",
            reconcile_path(MISSING_PLAN, &b.checking.id),
            good,
            404,
        ),
        ("GET", reconcile_path(&b.plan, &b.checking.id), None, 405),
        ("PATCH", reconcile_path(&b.plan, &b.checking.id), good, 405),
    ];
    make_read_only(dir.path());
    let got: Vec<Response> = cases
        .iter()
        .map(|(method, path, body, _)| {
            server.request_bytes(method, path, body.map(|b| b.as_bytes().to_vec()))
        })
        .collect();
    let after = server.everything(&months);
    make_writable(dir.path());
    for ((method, path, body, want), res) in cases.iter().zip(&got) {
        assert_error(
            res,
            *want,
            &format!("{method} {path} {body:?} with the data directory read-only"),
        );
    }
    assert_same_data(&after, &before, "after the refused requests");
}
