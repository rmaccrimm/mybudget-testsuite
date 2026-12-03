//! SPEC 17.17 edge cases not covered by `imports_start.rs`: which accounts have a start (any
//! account with a `Starting Balance` transaction, tracking and closed ones included), what
//! does not count as one (a reconciliation adjustment), what a deleted earliest starting
//! balance leaves behind, the import ids of skipped transactions without a `FITID`, repeated
//! import ids around a skipped one, and that a skipped transaction takes no part in 17.9's
//! second check.

use mybudget_testsuite::*;

/// A checking account whose starting balance is `balance` (milliunits), dated `date`.
fn checking_from(s: &Server, plan: &str, balance: i64, date: &str) -> String {
    id_of(&s.create_account(
        plan,
        &json!({"name": "Checking", "type": "checking", "starting_balance": balance,
                "starting_date": date}),
    ))
}

/// The starting balance transaction (5.3) of a plan: the first transaction in list order
/// whose payee is `Starting Balance`.
fn start_txn(s: &Server, plan: &str) -> Value {
    let payee = payee_named(s, plan, "Starting Balance");
    s.transactions(plan)
        .into_iter()
        .find(|t| t["payee_id"] == json!(payee))
        .unwrap_or_else(|| panic!("the plan has no Starting Balance transaction"))
}

/// The `id`s of a list of bank transactions as `before_start` gives them (their import ids).
fn bank_ids(list: &[Value]) -> Vec<Value> {
    list.iter().map(|t| t["id"].clone()).collect()
}

/// The import ids of the transactions a statement created, in order.
fn created_import_ids(stmt: &Value) -> Vec<Value> {
    listed_in(stmt, "imported")
        .iter()
        .map(|t| t["import"]["id"].clone())
        .collect()
}

/// 17.17 applies to any account with a start, a tracking account included: its skipped
/// transaction is listed, and the later one is created.
#[test]
fn spec_17_17_a_tracking_account_skips_transactions_before_its_start() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let brokerage = id_of(&s.create_account(
        &plan,
        &json!({"name": "Brokerage", "type": "otherAsset", "starting_balance": 2500000,
                "starting_date": "2026-10-15"}),
    ));
    let file = bank_file(
        &(trn("SHOP", "20261005", "-120.00", "CORNER SHOP")
            + &trn("PAY", "20261015", "1800.00", "ACME PAYROLL")),
    );
    let stmt = s.import_into(&plan, &file, &brokerage);
    assert_eq!(
        bank_ids(&listed_in(&stmt, "before_start")),
        vec![json!("SHOP")],
        "{stmt}"
    );
    assert!(listed_in(&stmt, "duplicates").is_empty(), "{stmt}");
    assert!(listed_in(&stmt, "matched").is_empty(), "{stmt}");
    assert_eq!(created_import_ids(&stmt), vec![json!("PAY")], "{stmt}");
}

/// A closed account still takes transactions (5.8), and its start still skips the bank
/// transactions dated before it (17.7 allows a closed account).
#[test]
fn spec_17_17_a_closed_account_skips_transactions_before_its_start() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    // Bring the balance to 0, which closing requires (5.8).
    s.create_transaction(
        &plan,
        &json!({"account_id": checking, "date": "2026-10-16", "amount": -2500000,
                "payee_name": "Cash out"}),
    );
    s.patch_ok(
        &format!("/plans/{plan}/accounts/{checking}"),
        &json!({"closed": true}),
    );
    let file = bank_file(
        &(trn("SHOP", "20261005", "-120.00", "CORNER SHOP")
            + &trn("PAY", "20261020", "1800.00", "ACME PAYROLL")),
    );
    let stmt = s.import_into(&plan, &file, &checking);
    assert_eq!(
        bank_ids(&listed_in(&stmt, "before_start")),
        vec![json!("SHOP")],
        "{stmt}"
    );
    assert_eq!(created_import_ids(&stmt), vec![json!("PAY")], "{stmt}");
}

/// Only a `Starting Balance` transaction is a start: a reconciliation adjustment dated before
/// a bank transaction doesn't skip it (14.2 gives the adjustment its own payee).
#[test]
fn spec_17_17_a_reconciliation_adjustment_is_not_a_start() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 0, "2026-10-01");
    assert_status(
        &s.post(
            &format!("/plans/{plan}/accounts/{checking}/reconcile"),
            &json!({"balance": 1000000, "date": "2026-10-15"}),
        ),
        200,
        "reconciling Checking to 1000.00 on 2026-10-15",
    );
    let stmt = s.import_into(
        &plan,
        &bank_file(&trn("EARLY", "20261005", "-120.00", "CORNER SHOP")),
        &checking,
    );
    assert!(listed_in(&stmt, "before_start").is_empty(), "{stmt}");
    assert_eq!(created_import_ids(&stmt), vec![json!("EARLY")], "{stmt}");
}

/// When the earliest starting balance is deleted, the next one left is the start, so a bank
/// transaction dated before it is still skipped and one after it is created.
#[test]
fn spec_17_17_the_next_earliest_starting_balance_is_the_start_once_the_earliest_is_deleted() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-01");
    let earliest = id_of(&start_txn(&s, &plan));
    s.create_transaction(
        &plan,
        &json!({"account_id": checking, "date": "2026-10-20", "amount": 1000000,
                "payee_name": "Starting Balance"}),
    );
    assert_status(
        &s.delete_transaction(&plan, &earliest),
        204,
        "DELETE the earliest starting balance",
    );
    let stmt = s.import_into(
        &plan,
        &bank_file(
            &(trn("SHOP", "20261005", "-120.00", "CORNER SHOP")
                + &trn("LATE", "20261025", "-64.99", "CITY POWER")),
        ),
        &checking,
    );
    assert_eq!(
        bank_ids(&listed_in(&stmt, "before_start")),
        vec![json!("SHOP")],
        "{stmt}"
    );
    assert_eq!(created_import_ids(&stmt), vec![json!("LATE")], "{stmt}");
}

/// A skipped transaction without a `FITID` is listed with its computed import id (17.8), and
/// a created one gets the same kind of id; the count counts the transactions with no `FITID`
/// and the same amount and date earlier in the statement, skipped ones included.
#[test]
fn spec_17_17_skipped_transactions_without_a_fitid_get_their_computed_import_ids() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-05");
    let file = bank_file(
        &(trn("", "20261004", "-50.00", "CAFE")
            + &trn("", "20261004", "-50.00", "CAFE")
            + &trn("", "20261006", "-50.00", "CAFE")),
    );
    let stmt = s.import_into(&plan, &file, &checking);
    assert_eq!(
        bank_ids(&listed_in(&stmt, "before_start")),
        vec![json!("-50000:2026-10-04:1"), json!("-50000:2026-10-04:2")],
        "{stmt}"
    );
    assert_eq!(
        created_import_ids(&stmt),
        vec![json!("-50000:2026-10-06:1")],
        "{stmt}"
    );
}

/// A repeated import id is skipped before the checks when the later of the two is dated
/// before the start, so the earlier one, which was created, is not made a duplicate of it.
#[test]
fn spec_17_17_a_repeated_import_id_dated_before_the_start_is_skipped_not_a_duplicate() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    let file = bank_file(
        &(trn("X", "20261020", "-11.00", "SECOND") + &trn("X", "20261005", "-10.00", "FIRST")),
    );
    let stmt = s.import_into(&plan, &file, &checking);
    assert_eq!(created_import_ids(&stmt), vec![json!("X")], "{stmt}");
    assert_eq!(
        listed_in(&stmt, "imported")[0]["amount"],
        json!(-11000),
        "{stmt}"
    );
    assert_eq!(bank_ids(&listed_in(&stmt, "before_start")), vec![json!("X")], "{stmt}");
    assert!(listed_in(&stmt, "duplicates").is_empty(), "{stmt}");
}

/// Across two statements into the same account, a repeated import id counts as a duplicate
/// of an earlier one only when that one wasn't skipped: the first `X`, in the first
/// statement, is dated before the start, so the second `X` is created.
#[test]
fn spec_17_9_a_repeated_import_id_in_a_later_statement_is_created_after_one_skipped_before_the_start() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    let file = ofx1(&[
        bank_stmt("1234", &trn("X", "20261005", "-10.00", "FIRST")),
        bank_stmt("1234", &trn("X", "20261020", "-11.00", "SECOND")),
    ]);
    let body = s.import_ok(
        &plan,
        &file,
        json!([{"account_id": checking}, {"account_id": checking}]),
    );
    let first = &body["statements"][0];
    let second = &body["statements"][1];
    assert_eq!(bank_ids(&listed_in(first, "before_start")), vec![json!("X")], "{body}");
    assert!(listed_in(first, "imported").is_empty(), "{body}");
    assert!(listed_in(second, "before_start").is_empty(), "{body}");
    assert!(listed_in(second, "duplicates").is_empty(), "{body}");
    assert_eq!(created_import_ids(second), vec![json!("X")], "{body}");
    assert_eq!(listed_in(second, "imported")[0]["amount"], json!(-11000), "{body}");
}

/// A skipped transaction takes no part in 17.9's second check, so it doesn't claim an
/// account transaction that a later bank transaction in the same import is a duplicate of.
/// Here the start is 2026-10-13 and the account holds an imported transaction on 2026-10-12
/// of -50.00: `NEW0`, dated 2026-10-10 and skipped, is near it, but `NEW1`, dated on the
/// start, is the duplicate.
#[test]
fn spec_17_17_a_skipped_transaction_does_not_claim_an_account_transaction_as_a_duplicate() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-01");
    let first = s.import_into(
        &plan,
        &bank_file(&trn("OLD", "20261012", "-50.00", "CAFE")),
        &checking,
    );
    let made = listed_in(&first, "imported");
    assert_eq!(made.len(), 1, "test premise: {first}");
    let held = id_of(&made[0]);
    s.patch_transaction_ok(&plan, &id_of(&start_txn(&s, &plan)), &json!({"date": "2026-10-13"}));
    let stmt = s.import_into(
        &plan,
        &bank_file(
            &(trn("NEW0", "20261010", "-50.00", "CAFE") + &trn("NEW1", "20261013", "-50.00", "CAFE")),
        ),
        &checking,
    );
    assert_eq!(bank_ids(&listed_in(&stmt, "before_start")), vec![json!("NEW0")], "{stmt}");
    let dups: Vec<(Value, Value)> = listed_in(&stmt, "duplicates")
        .iter()
        .map(|d| (d["id"].clone(), d["transaction_id"].clone()))
        .collect();
    assert_eq!(dups, vec![(json!("NEW1"), json!(held))], "{stmt}");
    assert!(listed_in(&stmt, "imported").is_empty(), "{stmt}");
    assert!(listed_in(&stmt, "matched").is_empty(), "{stmt}");
}

/// The date written decides whether a bank transaction is before the start (17.5): a
/// transaction written as 23:59 on 2026-10-04 in its own zone is dated 2026-10-04, so it is
/// skipped, and one written as a minute past midnight on the start is kept.
#[test]
fn spec_17_17_the_date_written_decides_the_start_whatever_the_time_and_zone() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-05");
    let file = bank_file(
        &(trn("LATE", "20261004235959.000[-5:EST]", "-10.00", "CAFE")
            + &trn("ONSTART", "20261005000001.000[-5:EST]", "-11.00", "CAFE")),
    );
    let stmt = s.import_into(&plan, &file, &checking);
    assert_eq!(bank_ids(&listed_in(&stmt, "before_start")), vec![json!("LATE")], "{stmt}");
    assert_eq!(created_import_ids(&stmt), vec![json!("ONSTART")], "{stmt}");
    assert_eq!(listed_in(&stmt, "imported")[0]["date"], json!("2026-10-05"), "{stmt}");
}
