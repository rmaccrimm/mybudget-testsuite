//! More of SPEC 14 (reconciliation): the conventions around its path (2.2, 3.1, 3.4,
//! 3.6), and the adjustment as an ordinary transaction once it's made: where it lists
//! (6.1, 8.5), and how it holds on to its account and payee (5.9, 6.4, 8.6, 8.7), also
//! across a restart (15.5).

use mybudget_testsuite::*;

/// The payee 14.2 gives every adjustment.
const ADJUSTMENT_PAYEE: &str = "Reconciliation Balance Adjustment";

/// An account id no server made.
const MISSING_ACCOUNT: &str = "00000000-0000-4000-8000-000000000001";

fn reconcile_path(plan: &str, account: &str) -> String {
    format!("/plans/{plan}/accounts/{account}/reconcile")
}

/// Reconciles and asserts `200`; returns the body.
fn reconcile_ok(server: &Server, plan: &str, account: &str, balance: i64, date: &str) -> Value {
    let body = json!({"balance": balance, "date": date});
    let res = server.post(&reconcile_path(plan, account), &body);
    assert_status(&res, 200, &format!("POST reconcile {body} on {account}"));
    res.json()
}

/// A cleared transaction of `amount` on `date`, categorized to Ready to Assign.
fn cleared_income(server: &Server, plan: &str, account: &str, date: &str, amount: i64) -> Value {
    server.create_transaction(
        plan,
        &json!({"account_id": account, "date": date, "amount": amount, "cleared": "cleared",
                "category_id": "ready_to_assign"}),
    )
}

/// The plan's payees named exactly `ADJUSTMENT_PAYEE`.
fn adjustment_payees(server: &Server, plan: &str) -> Vec<Value> {
    server
        .payees(plan)
        .into_iter()
        .filter(|p| p["name"] == json!(ADJUSTMENT_PAYEE))
        .collect()
}

// ---- 2.2, 3.4: the reconcile path and the methods on it ----

#[test]
fn spec_3_4_head_and_options_on_the_reconcile_path_return_405() {
    let server = Server::start();
    let b = Budget::new(&server);
    cleared_income(&server, &b.plan, &b.checking.id, "2026-10-02", 5000);
    let before = server.plan_snapshot(&b.plan);
    // The path takes only POST; HEAD is defined only where GET is, and GET isn't here.
    for path in [
        reconcile_path(&b.plan, &b.checking.id),
        reconcile_path(&b.plan, &b.house.id),
        // 405 comes before 404.
        reconcile_path(&b.plan, MISSING_ACCOUNT),
    ] {
        let head = server.head(&path);
        assert_status(&head, 405, &format!("HEAD {path}"));
        assert!(
            head.body.is_empty(),
            "HEAD {path} returned a body: {:?}",
            head.text()
        );
        let res = server.request_raw("OPTIONS", &path, "");
        assert_error(&res, 405, &format!("OPTIONS {path}"));
    }
    assert_eq!(
        server.plan_snapshot(&b.plan),
        before,
        "a 405 changed the plan"
    );
}

#[test]
fn spec_2_2_paths_near_the_reconcile_path_return_404() {
    let server = Server::start();
    let b = Budget::new(&server);
    cleared_income(&server, &b.plan, &b.checking.id, "2026-10-02", 5000);
    let before = server.plan_snapshot(&b.plan);
    let body = json!({"balance": 1000, "date": "2026-10-31"});
    for path in [
        b.path("/reconcile"),
        format!("{}/extra", reconcile_path(&b.plan, &b.checking.id)),
        format!("{}s", reconcile_path(&b.plan, &b.checking.id)),
        b.path(&format!("/accounts/{}/reconciliation", b.checking.id)),
        b.path(&format!("/transactions/{}/reconcile", b.checking.id)),
    ] {
        let res = server.post(&path, &body);
        assert_error(&res, 404, &format!("POST {path}"));
    }
    assert_eq!(
        server.plan_snapshot(&b.plan),
        before,
        "a 404 changed the plan"
    );
}

// ---- 3.1, 3.6: what the reconcile request may carry ----

#[test]
fn spec_3_1_reconcile_bodies_with_lone_surrogates_or_bad_utf8_return_400() {
    let server = Server::start();
    let b = Budget::new(&server);
    cleared_income(&server, &b.plan, &b.checking.id, "2026-10-02", 5000);
    let before = server.plan_snapshot(&b.plan);
    let path = reconcile_path(&b.plan, &b.checking.id);
    // Each would otherwise need an adjustment of 1000.
    for body in [
        r#"{"balance": 6000, "date": "2026-10-31", "note": "a\ud800b"}"#,
        r#"{"balance": 6000, "date": "2026-10-31", "\udc00": 1}"#,
        r#"{"balance": 6000, "date": "2026-10-31", "memo": ["x\udfff"]}"#,
    ] {
        let res = server.request_raw("POST", &path, body);
        assert_error(&res, 400, &format!("POST reconcile {body}"));
    }
    let mut bad = br#"{"balance": 6000, "date": "2026-10-31", "memo": "a"#.to_vec();
    bad.extend_from_slice(&[0xff, 0xfe]);
    bad.extend_from_slice(br#""}"#);
    let res = server.request_bytes("POST", &path, Some(bad));
    assert_error(
        &res,
        400,
        "POST reconcile with invalid UTF-8 in an ignored field",
    );
    assert_eq!(
        server.plan_snapshot(&b.plan),
        before,
        "a rejected reconcile changed the plan"
    );
}

#[test]
fn spec_3_6_reconcile_ignores_query_parameters() {
    let server = Server::start();
    let b = Budget::new(&server);
    cleared_income(&server, &b.plan, &b.checking.id, "2026-10-02", 5000);
    let query = "?balance=1&date=2026-02-30&account_id=nope&reassign_to=nope&approved=maybe";
    let path = format!("{}{query}", reconcile_path(&b.plan, &b.checking.id));
    let res = server.post(&path, &json!({"balance": 8000, "date": "2026-10-31"}));
    assert_status(&res, 200, &format!("POST {path}"));
    let got = res.json();
    assert_matches(
        &got,
        &json!({"account": {"id": b.checking.id, "balance": 8000, "cleared_balance": 8000},
                "adjustment": {"account_id": b.checking.id, "date": "2026-10-31", "amount": 3000}}),
        "a reconcile with query parameters",
    );
}

#[test]
fn spec_3_13_reconcile_ignored_fields_may_hold_any_json_value() {
    let server = Server::start();
    let b = Budget::new(&server);
    cleared_income(&server, &b.plan, &b.checking.id, "2026-10-02", 5000);
    let path = reconcile_path(&b.plan, &b.checking.id);
    // 30 levels of arrays and objects inside the body's own object: well within 64.
    let nested = format!("{}1{}", "[{\"a\":".repeat(15), "}]".repeat(15));
    let ignored = [
        nested,
        "1e300".to_owned(),
        "-1.7976931348623157e308".to_owned(),
        "123456789012345678901234567890".to_owned(),
        "null".to_owned(),
        "{\"balance\": \"x\", \"date\": null}".to_owned(),
        format!("\"{}\"", "z".repeat(100_000)),
    ];
    for (i, value) in ignored.iter().enumerate() {
        let balance = 6000 + i as i64;
        let body = format!(r#"{{"balance": {balance}, "x": {value}, "date": "2026-10-31"}}"#);
        let res = server.request_raw("POST", &path, &body);
        assert_status(&res, 200, &format!("POST reconcile with x = {:.60}", value));
        let want = if i == 0 { 1000 } else { 1 };
        assert_eq!(
            res.json()["adjustment"]["amount"],
            json!(want),
            "{}",
            res.text()
        );
    }
}

// ---- 6.1, 8.5: where the adjustment and its payee list ----

#[test]
fn spec_8_5_an_adjustment_lists_after_older_transactions_on_its_date() {
    let server = Server::start();
    let b = Budget::new(&server);
    let date = "2026-10-31";
    let first = cleared_income(&server, &b.plan, &b.checking.id, date, 5000);
    let second = cleared_income(&server, &b.plan, &b.savings.id, date, 7000);
    let earlier = cleared_income(&server, &b.plan, &b.checking.id, "2026-10-30", 100);
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 6000, date);
    let adjustment = id_of(&got["adjustment"]);
    let later = cleared_income(&server, &b.plan, &b.wallet.id, date, 300);
    let want = vec![
        id_of(&earlier),
        id_of(&first),
        id_of(&second),
        adjustment.clone(),
        id_of(&later),
    ];
    assert_eq!(
        ids_of(&server.transactions(&b.plan)),
        want,
        "the plan's transactions: by date, oldest first within a date"
    );
    let checking: Vec<String> =
        ids_of(&server.transactions_where(&b.plan, &format!("account_id={}", b.checking.id)));
    assert_eq!(
        checking,
        vec![id_of(&earlier), id_of(&first), adjustment],
        "Checking's transactions"
    );
}

#[test]
fn spec_6_1_the_adjustment_payee_lists_after_older_payees() {
    let server = Server::start();
    let b = Budget::new(&server);
    server.create_payee(&b.plan, "Zed's");
    let before = ids_of(&server.payees(&b.plan));
    let got = reconcile_ok(&server, &b.plan, &b.house.id, 1000, "2026-10-31");
    let payee = str_field(&got["adjustment"], "payee_id");
    let after = server.create_payee(&b.plan, "Aardvark");
    let mut want = before;
    want.push(payee);
    want.push(id_of(&after));
    assert_eq!(
        ids_of(&server.payees(&b.plan)),
        want,
        "payees, oldest first"
    );
}

#[test]
fn spec_8_5_adjustments_are_found_by_payee_and_approved() {
    let server = Server::start();
    let b = Budget::new(&server);
    let other = cleared_income(&server, &b.plan, &b.checking.id, "2026-10-02", 5000);
    let first =
        id_of(&reconcile_ok(&server, &b.plan, &b.checking.id, 4000, "2026-10-31")["adjustment"]);
    let second =
        id_of(&reconcile_ok(&server, &b.plan, &b.mortgage.id, -900, "2026-10-15")["adjustment"]);
    let payee = id_of(&adjustment_payees(&server, &b.plan)[0]);
    assert_eq!(
        ids_of(&server.transactions_where(&b.plan, &format!("payee_id={payee}"))),
        vec![second.clone(), first.clone()],
        "the adjustment payee's transactions"
    );
    assert_eq!(
        ids_of(&server.transactions_where(
            &b.plan,
            &format!(
                "payee_id={payee}&approved=true&account_id={}",
                b.checking.id
            )
        )),
        vec![first.clone()],
        "Checking's approved adjustments"
    );
    assert!(
        server
            .transactions_where(&b.plan, &format!("payee_id={payee}&approved=false"))
            .is_empty(),
        "adjustments listed as unapproved"
    );
    assert!(
        !ids_of(&server.transactions_where(&b.plan, &format!("payee_id={payee}")))
            .contains(&id_of(&other)),
        "a transaction without the payee was listed"
    );
}

// ---- 5.9, 6.4, 8.6, 8.7: the adjustment is an ordinary transaction ----

#[test]
fn spec_5_9_an_account_whose_only_transaction_is_an_adjustment_cannot_be_deleted() {
    let server = Server::start();
    let b = Budget::new(&server);
    for account in [&b.checking, &b.visa, &b.house] {
        let got = reconcile_ok(&server, &b.plan, &account.id, -2500, "2026-10-31");
        let adjustment = id_of(&got["adjustment"]);
        let path = b.path(&format!("/accounts/{}", account.id));
        let res = server.delete(&path);
        assert_error(&res, 409, &format!("DELETE {path} with an adjustment"));
        assert_status(
            &server.get(&path),
            200,
            &format!("GET {path} after the 409"),
        );
        assert_status(
            &server.delete_transaction(&b.plan, &adjustment),
            204,
            "DELETE the adjustment",
        );
        assert_status(
            &server.delete(&path),
            204,
            &format!("DELETE {path} once the adjustment is gone"),
        );
    }
}

#[test]
fn spec_6_4_the_adjustment_payee_cannot_be_deleted_while_in_use() {
    let server = Server::start();
    let b = Budget::new(&server);
    let first = reconcile_ok(&server, &b.plan, &b.checking.id, 1000, "2026-10-31");
    let second = reconcile_ok(&server, &b.plan, &b.house.id, 2000, "2026-10-31");
    let payee = str_field(&first["adjustment"], "payee_id");
    let path = b.path(&format!("/payees/{payee}"));
    assert_error(
        &server.delete(&path),
        409,
        "DELETE the adjustment payee in use",
    );
    assert_status(
        &server.delete_transaction(&b.plan, &id_of(&first["adjustment"])),
        204,
        "DELETE the first adjustment",
    );
    assert_error(
        &server.delete(&path),
        409,
        "DELETE the adjustment payee still used by one adjustment",
    );
    assert_status(
        &server.delete_transaction(&b.plan, &id_of(&second["adjustment"])),
        204,
        "DELETE the second adjustment",
    );
    assert_status(
        &server.delete(&path),
        204,
        "DELETE the unused adjustment payee",
    );
    assert!(adjustment_payees(&server, &b.plan).is_empty());
    // The next adjustment needs the payee again, so it's created anew.
    let third = reconcile_ok(&server, &b.plan, &b.checking.id, 500, "2026-11-30");
    let fresh = adjustment_payees(&server, &b.plan);
    assert_eq!(
        fresh.len(),
        1,
        "payees named {ADJUSTMENT_PAYEE:?}: {fresh:?}"
    );
    let fresh = id_of(&fresh[0]);
    assert_ne!(fresh, payee, "a deleted payee's id was reused");
    assert_eq!(third["adjustment"]["payee_id"], json!(fresh), "{third}");
    assert_eq!(third["adjustment"]["amount"], json!(500), "{third}");
}

#[test]
fn spec_8_6_an_adjustment_can_be_changed_like_any_transaction() {
    let server = Server::start();
    let b = Budget::new(&server);
    cleared_income(&server, &b.plan, &b.checking.id, "2026-10-02", 5000);
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 8000, "2026-10-31");
    let id = id_of(&got["adjustment"]);
    let changed = server.patch_transaction_ok(
        &b.plan,
        &id,
        &json!({"cleared": "uncleared", "category_id": b.groceries, "memo": "bank fee",
                "amount": -250, "flag_color": "red"}),
    );
    assert_matches(
        &changed,
        &json!({"id": id, "account_id": b.checking.id, "date": "2026-10-31", "amount": -250,
                "payee_id": got["adjustment"]["payee_id"], "category_id": b.groceries,
                "memo": "bank fee", "cleared": "uncleared", "approved": true,
                "flag_color": "red"}),
        "the changed adjustment",
    );
    assert_eq!(
        server.balances(&b.plan, &b.checking.id),
        (4750, 5000, -250),
        "Checking after changing the adjustment"
    );
    assert_matches(
        &server.month_entry(&b.plan, "2026-10", &b.groceries),
        &json!({"activity": -250}),
        "Groceries after the adjustment moved to it",
    );
    // Uncleared now, so the next reconcile neither counts nor reconciles it.
    let again = reconcile_ok(&server, &b.plan, &b.checking.id, 5000, "2026-11-30");
    assert_eq!(again["adjustment"], Value::Null, "{again}");
    assert_eq!(
        server.transaction(&b.plan, &id)["cleared"],
        json!("uncleared")
    );
}

#[test]
fn spec_8_7_deleting_an_adjustment_undoes_its_amount() {
    let server = Server::start();
    let b = Budget::new(&server);
    cleared_income(&server, &b.plan, &b.checking.id, "2026-10-02", 5000);
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 6500, "2026-10-31");
    assert_eq!(server.month(&b.plan, "2026-10")["income"], json!(6500));
    let id = id_of(&got["adjustment"]);
    assert_status(
        &server.delete_transaction(&b.plan, &id),
        204,
        "DELETE the adjustment",
    );
    assert_error(
        &server.get_transaction(&b.plan, &id),
        404,
        "GET the deleted adjustment",
    );
    assert_eq!(server.balances(&b.plan, &b.checking.id), (5000, 5000, 0));
    assert_eq!(server.month(&b.plan, "2026-10")["income"], json!(5000));
    // The transaction it reconciled stays reconciled.
    for t in server.transactions(&b.plan) {
        assert_eq!(t["cleared"], json!("reconciled"), "{t}");
    }
}

// ---- 3.11 ----

#[test]
fn spec_3_11_reconciles_and_new_cleared_transactions_interleave_one_at_a_time() {
    let server = Server::start();
    let b = Budget::new(&server);
    let remote = server.remote();
    let balance = 50_000i64;
    let reconcile = reconcile_path(&b.plan, &b.checking.id);
    let create = b.path("/transactions");
    let txn = json!({"account_id": b.checking.id, "date": "2026-10-10", "amount": 1000,
                     "cleared": "cleared", "category_id": "ready_to_assign"});
    let results: Vec<(bool, Result<Response, String>)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..24)
            .map(|i| {
                let remote = remote.clone();
                let (is_reconcile, path, body) = if i % 3 == 0 {
                    (
                        true,
                        reconcile.clone(),
                        json!({"balance": balance, "date": "2026-10-31"}),
                    )
                } else {
                    (false, create.clone(), txn.clone())
                };
                s.spawn(move || (is_reconcile, remote.try_request("POST", &path, Some(&body))))
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (is_reconcile, r) in results {
        let res = r.unwrap_or_else(|e| panic!("request failed: {e}"));
        if is_reconcile {
            assert_status(&res, 200, "a concurrent reconcile");
            assert_matches(
                &res.json()["account"],
                &json!({"balance": balance, "cleared_balance": balance, "uncleared_balance": 0}),
                "the account in a concurrent reconcile's response",
            );
        } else {
            assert_status(&res, 201, "a concurrent transaction");
        }
    }
    // Every transaction made before the last reconcile is reconciled; those made after it
    // are still cleared, and they alone add to the cleared balance it left.
    let listed = server.transactions_where(&b.plan, &format!("account_id={}", b.checking.id));
    let still_cleared = listed.iter().filter(|t| t["cleared"] == "cleared").count() as i64;
    for t in &listed {
        assert!(
            t["cleared"] == "cleared" || t["cleared"] == "reconciled",
            "a transaction after the concurrent requests: {t}"
        );
    }
    let total = balance + still_cleared * 1000;
    assert_eq!(
        server.balances(&b.plan, &b.checking.id),
        (total, total, 0),
        "Checking after the concurrent requests, with {still_cleared} still cleared"
    );
}

// ---- 15.5 ----

#[test]
fn spec_15_5_adjustments_keep_their_list_places_across_a_restart() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let b = Budget::new(&server);
    let date = "2026-10-31";
    cleared_income(&server, &b.plan, &b.checking.id, date, 5000);
    cleared_income(&server, &b.plan, &b.savings.id, date, 7000);
    reconcile_ok(&server, &b.plan, &b.checking.id, 6000, date);
    cleared_income(&server, &b.plan, &b.wallet.id, date, 300);
    reconcile_ok(&server, &b.plan, &b.house.id, 1200, date);
    cleared_income(&server, &b.plan, &b.checking.id, date, 40);
    server.create_payee(&b.plan, "Later");
    let transactions = server.transactions(&b.plan);
    let payees = server.payees(&b.plan);
    server.restart();
    assert_eq!(
        server.transactions(&b.plan),
        transactions,
        "transactions after a restart"
    );
    assert_eq!(server.payees(&b.plan), payees, "payees after a restart");
    // An adjustment made after the restart lists after everything on its date.
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 7000, date);
    let ids = ids_of(&server.transactions(&b.plan));
    assert_eq!(
        ids.last(),
        Some(&id_of(&got["adjustment"])),
        "the newest adjustment on the date: {ids:?}"
    );
    assert_eq!(
        got["adjustment"]["payee_id"],
        json!(id_of(&adjustment_payees(&server, &b.plan)[0])),
        "{got}"
    );
}

#[test]
fn spec_15_5_a_deleted_adjustment_payee_stays_deleted_across_a_restart() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let b = Budget::new(&server);
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 1000, "2026-10-31");
    let old = str_field(&got["adjustment"], "payee_id");
    assert_status(
        &server.delete_transaction(&b.plan, &id_of(&got["adjustment"])),
        204,
        "DELETE the adjustment",
    );
    assert_status(
        &server.delete(&b.path(&format!("/payees/{old}"))),
        204,
        "DELETE the adjustment payee",
    );
    server.restart();
    assert!(
        adjustment_payees(&server, &b.plan).is_empty(),
        "the deleted payee came back"
    );
    let got = reconcile_ok(&server, &b.plan, &b.checking.id, 2000, "2026-11-30");
    let fresh = str_field(&got["adjustment"], "payee_id");
    assert_ne!(fresh, old);
    server.restart();
    let found = adjustment_payees(&server, &b.plan);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(id_of(&found[0]), fresh);
    assert_eq!(
        server.transaction(&b.plan, &id_of(&got["adjustment"]))["payee_id"],
        json!(fresh)
    );
}
