//! SPEC 14.2's range rule: an adjustment whose amount would fall outside 3.7's range
//! returns 409 and changes nothing. Also the order of errors around it (3.4) and what a
//! restart serves afterwards (15.5).

use std::fs;
use std::path::Path;

use mybudget_testsuite::*;

/// The largest amount 3.7 allows.
const MAX: i64 = 1_000_000_000_000;

/// The payee 14.2 gives every adjustment.
const ADJUSTMENT_PAYEE: &str = "Reconciliation Balance Adjustment";

fn reconcile_path(plan: &str, account: &str) -> String {
    format!("/plans/{plan}/accounts/{account}/reconcile")
}

/// `POST .../reconcile {"balance": balance, "date": date}`, whatever the outcome.
fn reconcile(server: &Server, plan: &str, account: &str, balance: i64, date: &str) -> Response {
    server.post(
        &reconcile_path(plan, account),
        &json!({"balance": balance, "date": date}),
    )
}

/// Reconciles and asserts `200`; returns the body.
fn reconcile_ok(server: &Server, plan: &str, account: &str, balance: i64, date: &str) -> Value {
    let res = reconcile(server, plan, account, balance, date);
    assert_status(
        &res,
        200,
        &format!("reconciling {account} to {balance} on {date}"),
    );
    let got = res.json();
    assert_fields(&got, &["account", "adjustment"], "a reconcile response");
    got
}

/// Adds a transaction of `amount` with the given `cleared` to `account`; `category` is
/// `None` for a tracking account. Returns it.
fn txn(
    server: &Server,
    plan: &str,
    account: &str,
    amount: i64,
    cleared: &str,
    category: Option<&str>,
) -> Value {
    let mut body = json!({"account_id": account, "date": "2026-10-02", "amount": amount,
                          "cleared": cleared});
    if let Some(c) = category {
        body["category_id"] = json!(c);
    }
    server.create_transaction(plan, &body)
}

/// The plan's payees named exactly `ADJUSTMENT_PAYEE`.
fn adjustment_payees(server: &Server, plan: &str) -> Vec<Value> {
    server
        .payees(plan)
        .into_iter()
        .filter(|p| p["name"] == json!(ADJUSTMENT_PAYEE))
        .collect()
}

/// The months the tests' transactions touch, and one on each side.
fn months() -> Vec<String> {
    months_between("2026-09", "2026-12")
}

/// Sends a reconcile that 14.2 refuses and asserts `409`, with nothing changed.
fn assert_refused(server: &Server, plan: &str, account: &str, balance: i64, what: &str) {
    let before = server.everything(&months());
    let res = reconcile(server, plan, account, balance, "2026-10-31");
    assert_error(
        &res,
        409,
        &format!("{what}: reconciling to {balance}, an adjustment outside 3.7's range"),
    );
    assert_same_data(
        &server.everything(&months()),
        &before,
        &format!("{what}: after the 409 for reconciling to {balance}"),
    );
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

// ---- 14.2 ----

#[test]
fn spec_14_2_an_adjustment_beyond_the_amount_range_returns_409() {
    let server = Server::start();
    let b = Budget::new(&server);
    let rta = Some("ready_to_assign");
    // Cleared balances: Checking MAX, Savings -MAX, Wallet 2 * MAX, Visa -MAX,
    // House MAX, Mortgage -MAX.
    txn(&server, &b.plan, &b.checking.id, MAX, "cleared", rta);
    txn(&server, &b.plan, &b.savings.id, -MAX, "cleared", rta);
    txn(&server, &b.plan, &b.wallet.id, MAX, "cleared", rta);
    txn(&server, &b.plan, &b.wallet.id, MAX, "reconciled", rta);
    txn(
        &server,
        &b.plan,
        &b.visa.id,
        -MAX,
        "cleared",
        Some(&b.groceries),
    );
    txn(&server, &b.plan, &b.house.id, MAX, "cleared", None);
    txn(&server, &b.plan, &b.mortgage.id, -MAX, "cleared", None);
    let cases: [(&Acct, &str, &[i64]); 6] = [
        // Adjustments of -MAX - 1 and -2 * MAX.
        (&b.checking, "checking", &[-1, -MAX]),
        // MAX + 1 and 2 * MAX.
        (&b.savings, "savings", &[1, MAX]),
        // -MAX - 1, -2 * MAX and -3 * MAX.
        (&b.wallet, "cash", &[MAX - 1, 0, -MAX]),
        // MAX + 1 and 2 * MAX.
        (&b.visa, "creditCard", &[1, MAX]),
        // -MAX - 1 and -2 * MAX.
        (&b.house, "otherAsset", &[-1, -MAX]),
        // MAX + 1 and 2 * MAX.
        (&b.mortgage, "otherLiability", &[1, MAX]),
    ];
    for (account, what, balances) in cases {
        for &balance in balances {
            assert_refused(&server, &b.plan, &account.id, balance, what);
        }
    }
}

#[test]
fn spec_14_2_adjustments_at_the_ends_of_the_range_are_made() {
    let server = Server::start();
    let b = Budget::new(&server);
    let rta = Some("ready_to_assign");
    txn(&server, &b.plan, &b.wallet.id, MAX, "cleared", rta);
    txn(&server, &b.plan, &b.wallet.id, MAX, "cleared", rta);
    txn(&server, &b.plan, &b.savings.id, -MAX, "cleared", rta);
    txn(&server, &b.plan, &b.savings.id, -MAX, "reconciled", rta);
    txn(&server, &b.plan, &b.house.id, MAX, "cleared", None);
    txn(&server, &b.plan, &b.mortgage.id, -MAX, "cleared", None);
    // (account, cleared balance, bank balance): each adjustment is exactly -MAX or MAX.
    for (account, cleared, balance) in [
        (&b.wallet, 2 * MAX, MAX),
        (&b.savings, -2 * MAX, -MAX),
        (&b.house, MAX, 0),
        (&b.mortgage, -MAX, 0),
    ] {
        let want = balance - cleared;
        let got = reconcile_ok(&server, &b.plan, &account.id, balance, "2026-10-31");
        assert_eq!(
            got["adjustment"]["amount"],
            json!(want),
            "reconciling a cleared balance of {cleared} to {balance}: {got}"
        );
        assert_eq!(
            got["account"]["cleared_balance"],
            json!(balance),
            "reconciling a cleared balance of {cleared} to {balance}: {got}"
        );
        let id = id_of(&got["adjustment"]);
        assert_eq!(
            server.transaction(&b.plan, &id)["amount"],
            json!(want),
            "GET on the adjustment of {want}"
        );
    }
}

#[test]
fn spec_14_2_the_range_applies_to_the_difference_from_the_cleared_balance() {
    let server = Server::start();
    let b = Budget::new(&server);
    let rta = Some("ready_to_assign");
    // Cleared MAX, uncleared -MAX: the balance is 0, so a reconcile to -1 would need an
    // adjustment of -1 against the whole balance, but -MAX - 1 against the cleared one.
    txn(&server, &b.plan, &b.checking.id, MAX, "cleared", rta);
    txn(
        &server,
        &b.plan,
        &b.checking.id,
        -MAX,
        "uncleared",
        Some(&b.groceries),
    );
    assert_eq!(server.balances(&b.plan, &b.checking.id), (0, MAX, -MAX));
    assert_refused(&server, &b.plan, &b.checking.id, -1, "checking");
    // Uncleared MAX, cleared 0: an adjustment of -MAX against the cleared balance is fine,
    // though it is -2 * MAX against the whole one.
    txn(&server, &b.plan, &b.house.id, MAX, "uncleared", None);
    let got = reconcile_ok(&server, &b.plan, &b.house.id, -MAX, "2026-10-31");
    assert_eq!(got["adjustment"]["amount"], json!(-MAX), "{got}");
    assert_matches(
        &got["account"],
        &json!({"balance": 0, "cleared_balance": -MAX, "uncleared_balance": MAX}),
        "the house after reconciling to -MAX",
    );
}

#[test]
fn spec_14_2_a_refused_adjustment_leaves_cleared_transactions_cleared() {
    let server = Server::start();
    let b = Budget::new(&server);
    let rta = Some("ready_to_assign");
    let cleared = [
        txn(&server, &b.plan, &b.checking.id, MAX, "cleared", rta),
        txn(
            &server,
            &b.plan,
            &b.checking.id,
            -5000,
            "cleared",
            Some(&b.groceries),
        ),
        txn(&server, &b.plan, &b.house.id, MAX, "cleared", None),
        txn(&server, &b.plan, &b.house.id, 2000, "cleared", None),
    ];
    // Checking's cleared balance is MAX - 5000; -MAX needs -2 * MAX + 5000.
    for (account, balance) in [(&b.checking, -MAX), (&b.house, -2000)] {
        let res = reconcile(&server, &b.plan, &account.id, balance, "2026-10-31");
        assert_error(
            &res,
            409,
            &format!("reconciling {} to {balance}", account.id),
        );
    }
    for t in &cleared {
        assert_eq!(
            server.transaction(&b.plan, &id_of(t))["cleared"],
            json!("cleared"),
            "a cleared transaction after the refused reconciles: {t}"
        );
    }
    assert!(
        adjustment_payees(&server, &b.plan).is_empty(),
        "a refused reconcile created {ADJUSTMENT_PAYEE:?}"
    );
}

#[test]
fn spec_14_2_a_refused_adjustment_creates_no_payee_and_changes_no_month() {
    let server = Server::start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking.id,
        MAX,
        "cleared",
        Some("ready_to_assign"),
    );
    server.assign(&b.plan, "2026-10", &b.groceries, 1000);
    let payees = server.payees(&b.plan);
    let october = server.month(&b.plan, "2026-10");
    let november = server.month(&b.plan, "2026-11");
    for (balance, date) in [(-1, "2026-10-31"), (-1, "2026-11-15"), (-MAX, "2026-10-01")] {
        let res = reconcile(&server, &b.plan, &b.checking.id, balance, date);
        assert_error(&res, 409, &format!("reconciling to {balance} on {date}"));
    }
    assert_eq!(server.payees(&b.plan), payees, "the payees changed");
    assert_eq!(server.month(&b.plan, "2026-10"), october, "October changed");
    assert_eq!(
        server.month(&b.plan, "2026-11"),
        november,
        "November changed"
    );
    // Once the adjustment is in range, the payee is created and Ready to Assign moves.
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 0, "2026-10-31");
    assert_eq!(got["adjustment"]["amount"], json!(-MAX), "{got}");
    assert_eq!(adjustment_payees(&server, &b.plan).len(), 1);
    assert_eq!(
        server.payees(&b.plan).len(),
        payees.len() + 1,
        "payees after the reconcile that was made"
    );
}

#[test]
fn spec_14_2_a_refused_adjustment_leaves_an_existing_payee_and_other_accounts_alone() {
    let server = Server::start();
    let b = Budget::new(&server);
    let rta = Some("ready_to_assign");
    txn(&server, &b.plan, &b.savings.id, 3000, "cleared", rta);
    reconcile_ok(&server, &b.plan, &b.savings.id, 4000, "2026-10-15");
    let payee = adjustment_payees(&server, &b.plan);
    assert_eq!(payee.len(), 1, "after the first reconcile");
    let later = txn(&server, &b.plan, &b.savings.id, 5000, "cleared", rta);
    txn(&server, &b.plan, &b.checking.id, -MAX, "cleared", rta);
    txn(&server, &b.plan, &b.checking.id, 1000, "cleared", rta);
    let other = server.plan_id("Other");
    let other_acct = id_of(&server.add_account(&other, "Checking", "checking", MAX));
    // Checking's cleared balance is -MAX + 1000; MAX needs 2 * MAX - 1000.
    assert_refused(&server, &b.plan, &b.checking.id, MAX, "checking");
    assert_refused(
        &server,
        &other,
        &other_acct,
        -1,
        "the other plan's checking",
    );
    assert_eq!(adjustment_payees(&server, &b.plan), payee);
    assert!(adjustment_payees(&server, &other).is_empty());
    for t in server.transactions_where(&b.plan, &format!("account_id={}", b.savings.id)) {
        let want = if t["id"] == later["id"] {
            "cleared"
        } else {
            "reconciled"
        };
        assert_eq!(
            t["cleared"],
            json!(want),
            "a Savings transaction after refused reconciles of other accounts: {t}"
        );
    }
    assert_eq!(
        server.balances(&b.plan, &b.savings.id),
        (9000, 9000, 0),
        "Savings after refused reconciles of other accounts"
    );
}

#[test]
fn spec_14_2_a_closed_account_refuses_an_adjustment_beyond_the_range() {
    let server = Server::start();
    let b = Budget::new(&server);
    // Cleared MAX and uncleared -MAX: the balance is 0, so the account can close (5.8).
    txn(
        &server,
        &b.plan,
        &b.checking.id,
        MAX,
        "cleared",
        Some("ready_to_assign"),
    );
    txn(
        &server,
        &b.plan,
        &b.checking.id,
        -MAX,
        "uncleared",
        Some(&b.groceries),
    );
    txn(&server, &b.plan, &b.house.id, -MAX, "cleared", None);
    txn(&server, &b.plan, &b.house.id, MAX, "uncleared", None);
    for account in [&b.checking, &b.house] {
        server.patch_ok(
            &b.path(&format!("/accounts/{}", account.id)),
            &json!({"closed": true}),
        );
    }
    assert_refused(&server, &b.plan, &b.checking.id, -1, "closed checking");
    assert_refused(&server, &b.plan, &b.house.id, 1, "closed house");
    assert_eq!(
        server.account(&b.plan, &b.checking.id)["closed"],
        json!(true)
    );
    // In range, the closed account reconciles.
    let got = reconcile_ok(&server, &b.plan, &b.house.id, 0, "2026-10-31");
    assert_eq!(got["adjustment"]["amount"], json!(MAX), "{got}");
}

#[test]
fn spec_14_2_a_refused_reconcile_can_be_made_once_the_cleared_balance_moves() {
    let server = Server::start();
    let b = Budget::new(&server);
    let big = txn(
        &server,
        &b.plan,
        &b.checking.id,
        MAX,
        "cleared",
        Some("ready_to_assign"),
    );
    assert_refused(&server, &b.plan, &b.checking.id, -1000, "checking");
    // With the transaction uncleared, the cleared balance is 0 and -1000 is in range.
    server.patch_transaction_ok(&b.plan, &id_of(&big), &json!({"cleared": "uncleared"}));
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, -1000, "2026-10-31");
    assert_eq!(got["adjustment"]["amount"], json!(-1000), "{got}");
    assert_matches(
        &got["account"],
        &json!({"balance": MAX - 1000, "cleared_balance": -1000, "uncleared_balance": MAX}),
        "checking after the reconcile",
    );
    // Cleared again, the cleared balance is MAX - 1000, and -1001 would need -MAX - 1.
    server.patch_transaction_ok(&b.plan, &id_of(&big), &json!({"cleared": "cleared"}));
    assert_refused(&server, &b.plan, &b.checking.id, -1001, "checking");
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, -1000, "2026-10-31");
    assert_eq!(got["adjustment"]["amount"], json!(-MAX), "{got}");
}

// ---- 3.4: the order of errors ----

#[test]
fn spec_3_4_reconcile_400s_come_before_the_409_for_the_range() {
    let server = Server::start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking.id,
        MAX,
        "cleared",
        Some("ready_to_assign"),
    );
    let before = server.everything(&months());
    // With a valid date, each balance would need an adjustment outside the range.
    let bodies = [
        r#"{"balance": -1}"#,
        r#"{"balance": -1, "date": null}"#,
        r#"{"balance": -1, "date": "2026-02-30"}"#,
        r#"{"balance": -1, "date": "3000-01-01"}"#,
        r#"{"balance": -1, "date": "2026-10"}"#,
        r#"{"balance": -1, "date": 20261031}"#,
        r#"{"balance": -1.5, "date": "2026-10-31"}"#,
        r#"{"balance": -1e3, "date": "2026-10-31"}"#,
        r#"{"balance": -1000000000001, "date": "2026-10-31"}"#,
        r#"{"balance": "-1", "date": "2026-10-31"}"#,
    ];
    let path = reconcile_path(&b.plan, &b.checking.id);
    for body in bodies {
        let res = server.request_raw("POST", &path, body);
        assert_error(&res, 400, &format!("POST reconcile {body}"));
    }
    assert_same_data(&server.everything(&months()), &before, "after the 400s");
    // The account under another plan's path doesn't exist there: 404, not 409.
    let other = server.plan_id("Other");
    let res = reconcile(&server, &other, &b.checking.id, -1, "2026-10-31");
    assert_error(
        &res,
        404,
        "reconciling an account under another plan's path",
    );
    assert_refused(&server, &b.plan, &b.checking.id, -1, "checking");
}

#[test]
fn spec_3_4_the_reconcile_409_comes_before_a_failed_save() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let b = Budget::new(&server);
    txn(
        &server,
        &b.plan,
        &b.checking.id,
        MAX,
        "cleared",
        Some("ready_to_assign"),
    );
    txn(&server, &b.plan, &b.house.id, -MAX, "cleared", None);
    let before = server.everything(&months());
    make_read_only(dir.path());
    let got: Vec<Response> = [(&b.checking, -1), (&b.checking, -MAX), (&b.house, MAX)]
        .iter()
        .map(|(account, balance)| reconcile(&server, &b.plan, &account.id, *balance, "2026-10-31"))
        .collect();
    let after = server.everything(&months());
    make_writable(dir.path());
    for res in &got {
        assert_error(
            res,
            409,
            "a reconcile needing an adjustment outside the range, with the data directory read-only",
        );
    }
    assert_same_data(&after, &before, "after the refused reconciles");
    server.restart();
    assert_same_data(
        &server.everything(&months()),
        &before,
        "after a restart following the refused reconciles",
    );
}

// ---- 15.5 ----

#[test]
fn spec_15_5_a_refused_reconcile_leaves_the_saved_plan_as_it_was() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let b = Budget::new(&server);
    let rta = Some("ready_to_assign");
    txn(&server, &b.plan, &b.checking.id, MAX, "cleared", rta);
    txn(&server, &b.plan, &b.savings.id, 2500, "cleared", rta);
    txn(&server, &b.plan, &b.mortgage.id, -MAX, "cleared", None);
    let before = server.everything(&months());
    for (account, balance) in [(&b.checking, -1), (&b.mortgage, 1)] {
        let res = reconcile(&server, &b.plan, &account.id, balance, "2026-10-31");
        assert_error(
            &res,
            409,
            &format!("reconciling {} to {balance}", account.id),
        );
    }
    server.restart();
    assert_same_data(
        &server.everything(&months()),
        &before,
        "after a restart following the refused reconciles",
    );
    // The plan still reconciles once the adjustment is in range, and that is kept.
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 0, "2026-10-31");
    assert_eq!(got["adjustment"]["amount"], json!(-MAX), "{got}");
    assert_refused(&server, &b.plan, &b.savings.id, -MAX, "savings");
    let after = server.everything(&months());
    server.restart();
    assert_same_data(
        &server.everything(&months()),
        &after,
        "after a restart following the reconcile that was made",
    );
}
