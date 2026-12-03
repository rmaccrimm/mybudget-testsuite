//! SPEC 17.14: undoing a match.

use mybudget_testsuite::*;

const RTA: &str = "ready_to_assign";

/// The path of `id`'s unmatch.
fn unmatch_path(plan: &str, id: &str) -> String {
    format!("/plans/{plan}/transactions/{id}/unmatch")
}

#[test]
fn spec_17_14_example() {
    let s = Server::start();
    let e = ExamplePlan::new(&s);
    e.import_example(&s);
    let res = s.unmatch(&e.plan, &e.shop_txn);
    assert_status(&res, 200, "unmatch SHOP_TXN_ID");
    assert!(res.is_json_content_type(), "the unmatch's Content-Type");
    let body = res.json();
    let new_payee = payee_named(&s, &e.plan, "CORNER SHOP #42");
    assert_ne!(new_payee, e.corner_shop);
    assert_matches(
        &body,
        &json!({
          "transaction": {"id": e.shop_txn, "account_id": e.checking, "date": "2026-10-04",
                          "amount": -120000, "payee_id": e.corner_shop, "category_id": e.groceries,
                          "memo": "weekly shop", "cleared": "cleared", "approved": true, "flag_color": null,
                          "transfer_account_id": null, "transfer_transaction_id": null,
                          "subtransactions": [], "import": null},
          "imported": {"account_id": e.checking, "date": "2026-10-05",
                       "amount": -120000, "payee_id": new_payee, "category_id": null,
                       "memo": "POS PURCHASE", "cleared": "cleared", "approved": false, "flag_color": null,
                       "transfer_account_id": null, "transfer_transaction_id": null, "subtransactions": [],
                       "import": {"id": "202610050001", "date": "2026-10-05", "amount": -120000,
                                  "payee_name": "CORNER SHOP #42", "memo": "POS PURCHASE", "matched": false}}}),
        "17.14's example",
    );
    let new_id = id_of(&body["imported"]);
    assert_ne!(new_id, e.shop_txn);
    assert!(is_lowercase_v4_uuid(&new_id), "{new_id}");
    assert_eq!(
        s.transaction(&e.plan, &e.shop_txn),
        body["transaction"],
        "GET SHOP_TXN_ID"
    );
    assert_eq!(
        s.transaction(&e.plan, &new_id),
        body["imported"],
        "GET SHOP_IMPORT_ID"
    );
    assert_eq!(
        s.account(&e.plan, &e.checking)["balance"],
        4115010 - 120000,
        "Checking's balance with the new transaction"
    );
    assert_eq!(
        s.transactions(&e.plan).len(),
        5,
        "transactions after the unmatch"
    );
}

#[test]
fn spec_17_14_returns_409_unless_the_transaction_was_matched() {
    let s = Server::start();
    let e = ExamplePlan::new(&s);
    let stmt = e.import_example(&s);
    let imported = listed_in(&stmt, "imported");
    let start =
        id_of(&s.transactions_where(&e.plan, "since_date=2026-10-01&until_date=2026-10-01")[0]);
    let hand = s.create_transaction(
        &e.plan,
        &json!({"account_id": e.checking, "date": "2026-11-04", "amount": -1000}),
    );
    let before = s.plan_snapshot(&e.plan);
    for (what, id) in [
        ("a transaction entered by hand", id_of(&hand)),
        ("a starting balance", start),
        ("an imported transaction", id_of(&imported[0])),
        ("another imported transaction", id_of(&imported[1])),
    ] {
        assert_error(&s.unmatch(&e.plan, &id), 409, &format!("unmatch {what}"));
    }
    assert_eq!(
        s.plan_snapshot(&e.plan),
        before,
        "after the refused unmatches"
    );
    let res = s.unmatch(&e.plan, &e.shop_txn);
    assert_status(&res, 200, "unmatch the matched transaction");
    let new_id = id_of(&res.json()["imported"]);
    let before = s.plan_snapshot(&e.plan);
    assert_error(&s.unmatch(&e.plan, &e.shop_txn), 409, "unmatch it again");
    assert_error(
        &s.unmatch(&e.plan, &new_id),
        409,
        "unmatch the transaction it made",
    );
    assert_eq!(s.plan_snapshot(&e.plan), before, "after unmatching twice");
}

#[test]
fn spec_17_14_takes_an_object_and_ignores_its_fields() {
    let s = Server::start();
    let e = ExamplePlan::new(&s);
    e.import_example(&s);
    let path = unmatch_path(&e.plan, &e.shop_txn);
    let before = s.plan_snapshot(&e.plan);
    for body in ["", "[]", "null", "\"x\"", "{", "{\"a\": 1,}"] {
        let res = s.request_raw("POST", &path, body);
        assert_error(&res, 400, &format!("unmatch with the body {body:?}"));
    }
    assert_eq!(
        s.plan_snapshot(&e.plan),
        before,
        "after the invalid requests"
    );
    // 400 comes before 409.
    let hand = s.create_transaction(
        &e.plan,
        &json!({"account_id": e.checking, "date": "2026-11-04", "amount": -1000}),
    );
    let res = s.request_raw("POST", &unmatch_path(&e.plan, &id_of(&hand)), "[]");
    assert_error(
        &res,
        400,
        "an invalid body to unmatch a transaction that isn't matched",
    );
    let res = s.post(
        &path,
        &json!({"import": null, "cleared": "uncleared", "transaction_id": "x"}),
    );
    assert_status(&res, 200, "unmatch with fields it doesn't define");
    assert_matches(
        &res.json(),
        &json!({"transaction": {"id": e.shop_txn, "cleared": "cleared", "import": null},
                "imported": {"import": {"id": "202610050001"}}}),
        "the unmatch",
    );
}

#[test]
fn spec_17_14_the_new_transaction_is_made_as_17_11_and_17_12_say() {
    let s = Server::start();
    let b = Budget::new(&s);
    s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-01", "amount": -1000,
                "payee_name": "SHOP", "category_id": b.groceries}),
    );
    let hand = s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -5000,
                "payee_name": "Hand", "category_id": b.household, "memo": "mine",
                "flag_color": "blue", "cleared": "reconciled", "approved": false}),
    );
    let income = s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": 3000,
                "category_id": b.groceries}),
    );
    // Swapped and inverted: the bank data keeps the options' effect.
    let file = bank_file(
        &(trn_memo("F1", "20261007", "5.00", "BANK MEMO TEXT", "SHOP")
            + &trn("F2", "20261006", "-3.00", "")),
    );
    let stmt = s.import_with(
        &b.plan,
        &file,
        json!({"account_id": b.checking.id, "swap_payee_memo": true, "invert_amounts": true}),
    );
    assert_eq!(
        ids_of(&listed_in(&stmt, "matched")),
        vec![id_of(&hand), id_of(&income)],
        "test premise: {stmt}"
    );
    let res = s.unmatch(&b.plan, &id_of(&hand));
    assert_status(&res, 200, "unmatch");
    let body = res.json();
    let mut want = hand.clone();
    want["approved"] = json!(true);
    assert_matches(
        &body["transaction"],
        &want,
        "the transaction after unmatching",
    );
    assert_matches(
        &body["imported"],
        &json!({"account_id": b.checking.id, "date": "2026-10-07", "amount": -5000,
                "payee_id": payee_named(&s, &b.plan, "SHOP"), "category_id": b.groceries,
                "memo": "BANK MEMO TEXT", "cleared": "cleared", "approved": false,
                "flag_color": null, "subtransactions": [],
                "import": {"id": "F1", "date": "2026-10-07", "amount": -5000, "payee_name": "SHOP",
                           "memo": "BANK MEMO TEXT", "matched": false}}),
        "the transaction made from the bank's",
    );
    let res = s.unmatch(&b.plan, &id_of(&income));
    assert_status(&res, 200, "unmatch the inflow");
    assert_matches(
        &res.json()["imported"],
        &json!({"date": "2026-10-06", "amount": 3000, "payee_id": null, "category_id": RTA,
                "memo": null, "cleared": "cleared", "approved": false,
                "import": {"id": "F2", "amount": 3000, "payee_name": null, "memo": null,
                           "matched": false}}),
        "an inflow without a payee",
    );
}

#[test]
fn spec_17_14_the_import_id_stays_had() {
    let s = Server::start();
    let e = ExamplePlan::new(&s);
    let stmt = e.import_example(&s);
    let imported = listed_in(&stmt, "imported");
    let res = s.unmatch(&e.plan, &e.shop_txn);
    assert_status(&res, 200, "unmatch");
    let new_id = res.json()["imported"]["id"].clone();
    let dups = |stmt: &Value| -> Vec<(Value, Value)> {
        let mut pairs: Vec<(Value, Value)> = listed_in(stmt, "duplicates")
            .iter()
            .map(|d| (d["id"].clone(), d["transaction_id"].clone()))
            .collect();
        pairs.sort_by_key(|(id, _)| id.to_string());
        pairs
    };
    let again = e.import_example(&s);
    assert_eq!(
        dups(&again),
        vec![
            (json!("202610050001"), new_id.clone()),
            (json!("202610150001"), imported[0]["id"].clone()),
            (json!("202610200001"), imported[1]["id"].clone()),
        ],
        "importing again after the unmatch: {again}"
    );
    assert!(listed_in(&again, "matched").is_empty(), "{again}");
    assert_status(
        &s.delete_transaction(&e.plan, new_id.as_str().unwrap()),
        204,
        "DELETE the new transaction",
    );
    // Deleting the transaction that held the id forgets it (17.9), so the bank transaction is
    // no duplicate and is matched to the hand-entered one again (17.10).
    let again = e.import_example(&s);
    assert_eq!(
        dups(&again),
        vec![
            (json!("202610150001"), imported[0]["id"].clone()),
            (json!("202610200001"), imported[1]["id"].clone()),
        ],
        "importing again after deleting it: {again}"
    );
    assert_eq!(
        ids_of(&listed_in(&again, "matched")),
        vec![e.shop_txn.clone()],
        "{again}"
    );
    assert!(listed_in(&again, "imported").is_empty(), "{again}");
    assert_eq!(
        s.transaction(&e.plan, &e.shop_txn)["import"]["matched"],
        json!(true),
        "SHOP_TXN_ID was matched again"
    );
}

#[test]
fn spec_17_14_unmatching_a_transfer_half_leaves_the_other_half_alone() {
    let s = Server::start();
    let b = Budget::new(&s);
    let out = s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-06", "amount": -5000,
                "payee_id": b.savings.payee}),
    );
    let in_id = str_field(&out, "transfer_transaction_id");
    s.import_into(
        &b.plan,
        &bank_file(&trn("T", "20261006", "-5.00", "XFER")),
        &b.checking.id,
    );
    let in_before = s.transaction(&b.plan, &in_id);
    let res = s.unmatch(&b.plan, &id_of(&out));
    assert_status(&res, 200, "unmatch a transfer's half");
    assert_matches(
        &res.json(),
        &json!({"transaction": {"id": out["id"], "transfer_account_id": b.savings.id,
                                "transfer_transaction_id": in_id, "cleared": "cleared",
                                "import": null},
                "imported": {"account_id": b.checking.id, "amount": -5000,
                             "transfer_account_id": null, "import": {"id": "T"}}}),
        "the unmatch",
    );
    assert_eq!(s.transaction(&b.plan, &in_id), in_before, "the other half");
}

#[test]
fn spec_17_14_an_unmatched_transaction_can_be_matched_again() {
    let s = Server::start();
    let b = Budget::new(&s);
    let hand = s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -5000}),
    );
    let stmt = s.import_into(
        &b.plan,
        &bank_file(&trn("F1", "20261001", "-5.00", "")),
        &b.checking.id,
    );
    assert_eq!(
        ids_of(&listed_in(&stmt, "matched")),
        vec![id_of(&hand)],
        "test premise"
    );
    assert_status(&s.unmatch(&b.plan, &id_of(&hand)), 200, "unmatch");
    // Seven days from the transaction the unmatch made, so not a duplicate of it.
    let stmt = s.import_into(
        &b.plan,
        &bank_file(&trn("F9", "20261008", "-5.00", "")),
        &b.checking.id,
    );
    assert_matches(
        &stmt,
        &json!({"duplicates": [], "imported": [],
                "matched": [{"id": hand["id"], "import": {"id": "F9", "matched": true}}], "before_start": []}),
        "a later import",
    );
}
