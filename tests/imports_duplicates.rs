//! SPEC 17.9 (`import`, and which bank transactions are duplicates) and 17.10 (matching a
//! bank transaction to a transaction entered by hand).

use mybudget_testsuite::*;

/// A plan with an empty checking account made fresh for each case, so that cases don't see
/// each other's imports.
struct Ctx {
    s: Server,
    plan: String,
    accounts: std::cell::Cell<usize>,
}

impl Ctx {
    fn new() -> Ctx {
        let s = Server::start();
        let plan = s.plan_id("Household");
        Ctx {
            s,
            plan,
            accounts: std::cell::Cell::new(0),
        }
    }

    /// A new empty checking account; returns its id.
    fn account(&self) -> String {
        let n = self.accounts.get() + 1;
        self.accounts.set(n);
        id_of(
            &self
                .s
                .add_account(&self.plan, &format!("Account {n}"), "checking", 0),
        )
    }

    /// Imports `trns` as one bank statement into `account`, with `extra` options; returns
    /// the statement's entry.
    fn import(&self, account: &str, trns: &str, extra: Value) -> Value {
        self.s.import_with(
            &self.plan,
            &bank_file(trns),
            merged(&json!({ "account_id": account }), &extra),
        )
    }

    /// Imports one transaction, which must be created; returns it.
    fn seed(&self, account: &str, fitid: &str, date: &str, amount: &str) -> Value {
        let stmt = self.import(account, &trn(fitid, date, amount, "SEED"), json!({}));
        let imported = listed_in(&stmt, "imported");
        assert_eq!(imported.len(), 1, "test premise: seeding {fitid}: {stmt}");
        imported[0].clone()
    }

    /// Creates a transaction by hand in `account`; returns it.
    fn hand(&self, account: &str, date: &str, amount: i64) -> Value {
        self.s.create_transaction(
            &self.plan,
            &json!({"account_id": account, "date": date, "amount": amount}),
        )
    }
}

/// The ids of a statement's `imported` or `matched` transactions.
fn ids_in(stmt: &Value, field: &str) -> Vec<String> {
    ids_of(&listed_in(stmt, field))
}

/// A statement's duplicates as (bank import id, transaction id) pairs, sorted.
fn dup_pairs(stmt: &Value) -> Vec<(Value, Value)> {
    let mut pairs: Vec<(Value, Value)> = listed_in(stmt, "duplicates")
        .iter()
        .map(|d| (d["id"].clone(), d["transaction_id"].clone()))
        .collect();
    pairs.sort_by_key(|(id, _)| id.to_string());
    pairs
}

/// A duplicate pair.
fn dup(id: &str, txn: &Value) -> (Value, Value) {
    (json!(id), txn["id"].clone())
}

// ---- 17.9: `import` ----

/// Asserts that `txn` has `"import": null`.
fn assert_no_import(txn: &Value, what: &str) {
    assert_eq!(
        txn.get("import"),
        Some(&Value::Null),
        "{what}: `import` isn't null: {txn}"
    );
}

#[test]
fn spec_17_9_transactions_entered_through_the_api_have_a_null_import() {
    let s = Server::start();
    let b = Budget::new(&s);
    let opening = s.create_account(
        &b.plan,
        &json!({"name": "Opening", "type": "checking", "starting_balance": 5000,
                "starting_date": "2026-10-01"}),
    );
    let opening = id_of(&opening);
    let list = s.transactions(&b.plan);
    assert_no_import(&list[0], "a starting balance in the list");
    assert_no_import(
        &s.transaction(&b.plan, &id_of(&list[0])),
        "GET a starting balance",
    );
    let t = s.create_transaction(&b.plan, &b.spend(-1000));
    assert_no_import(&t, "POST");
    assert_no_import(&s.transaction(&b.plan, &id_of(&t)), "GET");
    let t = s.patch_transaction_ok(&b.plan, &id_of(&t), &json!({"memo": "edited"}));
    assert_no_import(&t, "PATCH");
    let out = s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -500, "payee_id": b.savings.payee}),
    );
    assert_no_import(&out, "a transfer's half");
    assert_no_import(
        &s.transaction(&b.plan, &str_field(&out, "transfer_transaction_id")),
        "a transfer's other half",
    );
    let split = s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-06", "amount": -900,
                "subtransactions": [{"amount": -900, "category_id": b.groceries}]}),
    );
    assert_no_import(&split, "a split");
    let rec = s.post(
        &b.path(&format!("/accounts/{opening}/reconcile")),
        &json!({"balance": 4000, "date": "2026-10-10"}),
    );
    assert_status(&rec, 200, "reconcile");
    assert_no_import(&rec.json()["adjustment"], "a reconciliation adjustment");
    for txn in s.transactions(&b.plan) {
        assert_no_import(&txn, "the list");
    }
    for txn in s.transactions_where(&b.plan, "uncategorized=false") {
        assert_no_import(&txn, "a filtered list");
    }
}

#[test]
fn spec_17_9_requests_cannot_set_or_change_import() {
    let s = Server::start();
    let b = Budget::new(&s);
    let fake = json!({"id": "FAKE", "date": "2026-10-05", "amount": -1000,
                      "payee_name": "X", "memo": null, "matched": true});
    let t = s.create_transaction(&b.plan, &merged(&b.spend(-1000), &json!({"import": fake})));
    assert_no_import(&t, "POST with an import");
    let t = s.patch_transaction_ok(&b.plan, &id_of(&t), &json!({"import": fake}));
    assert_no_import(&t, "PATCH with an import");
    // The bank data stays as it was, whatever a PATCH changes.
    let stmt = s.import_into(
        &b.plan,
        &bank_file(&trn_memo("F1", "20261005", "-12.00", "BANK", "BANK MEMO")),
        &b.checking.id,
    );
    let imported = listed_in(&stmt, "imported")[0].clone();
    let id = id_of(&imported);
    let bank = imported["import"].clone();
    assert_matches(
        &bank,
        &json!({"id": "F1", "matched": false}),
        "test premise",
    );
    for body in [
        json!({"import": null}),
        json!({"import": fake}),
        json!({"import": "garbage"}),
        json!({"amount": -13000, "date": "2026-10-09", "memo": "mine", "payee_name": "Mine",
               "category_id": b.household, "cleared": "uncleared", "approved": true,
               "flag_color": "red"}),
        json!({"subtransactions": [{"amount": -6500, "category_id": b.groceries},
                                   {"amount": -6500, "category_id": b.household}]}),
        json!({"subtransactions": [], "payee_id": b.savings.payee}),
        json!({"payee_id": null}),
    ] {
        let t = s.patch_transaction_ok(&b.plan, &id, &body);
        assert_eq!(t["import"], bank, "after PATCH {body}");
        assert_eq!(
            s.transaction(&b.plan, &id)["import"],
            bank,
            "GET after PATCH {body}"
        );
    }
}

// ---- 17.9: the first check ----

#[test]
fn spec_17_9_deleting_the_transaction_holding_an_import_id_forgets_it() {
    let c = Ctx::new();
    let a = c.account();
    let trns = trn("F1", "20261005", "-1.00", "ONE") + &trn("F2", "20261020", "-2.00", "TWO");
    let stmt = c.import(&a, &trns, json!({}));
    let made = listed_in(&stmt, "imported");
    assert_eq!(made.len(), 2, "{stmt}");
    assert_status(
        &c.s.delete_transaction(&c.plan, &id_of(&made[0])),
        204,
        "DELETE",
    );
    // F1's transaction was its only holder, so F1 is created again. F2 is still held.
    let stmt = c.import(&a, &trns, json!({}));
    assert_matches(
        &stmt,
        &json!({"imported": [{"import": {"id": "F1", "matched": false}}]}),
        "importing again after deleting F1's transaction",
    );
    assert_eq!(dup_pairs(&stmt), vec![dup("F2", &made[1])], "{stmt}");
    assert!(ids_in(&stmt, "matched").is_empty(), "{stmt}");
    let new_f1 = listed_in(&stmt, "imported")[0].clone();
    let before = c.s.transactions(&c.plan);
    for extra in [json!({}), json!({"not_duplicates": ["F1", "F2"]})] {
        let stmt = c.import(&a, &trns, extra.clone());
        assert_eq!(
            dup_pairs(&stmt),
            vec![dup("F1", &new_f1), dup("F2", &made[1])],
            "importing again with {extra}: {stmt}"
        );
        assert!(ids_in(&stmt, "imported").is_empty(), "{stmt}");
        assert!(ids_in(&stmt, "matched").is_empty(), "{stmt}");
    }
    assert_eq!(
        c.s.transactions(&c.plan),
        before,
        "transactions after the imports"
    );
    // The duplicates show their bank data.
    let stmt = c.import(
        &a,
        &trns,
        json!({"invert_amounts": true, "swap_payee_memo": true}),
    );
    let mut dups = listed_in(&stmt, "duplicates");
    dups.sort_by_key(|d| d["id"].to_string());
    assert_matches(
        &Value::Array(dups),
        &json!([{"id": "F1", "date": "2026-10-05", "amount": 1000, "payee_name": null,
                 "memo": "ONE", "transaction_id": new_f1["id"]},
                {"id": "F2", "date": "2026-10-20", "amount": 2000, "payee_name": null,
                 "memo": "TWO", "transaction_id": made[1]["id"]}]),
        "the duplicates' bank data",
    );
}

#[test]
fn spec_17_9_deleting_a_matched_transaction_forgets_its_import_id() {
    let c = Ctx::new();
    let a = c.account();
    let hand = c.hand(&a, "2026-10-05", -7000);
    let stmt = c.import(&a, &trn("M", "20261005", "-7.00", ""), json!({}));
    assert_eq!(ids_in(&stmt, "matched"), vec![id_of(&hand)], "{stmt}");
    assert_status(
        &c.s.delete_transaction(&c.plan, &id_of(&hand)),
        204,
        "DELETE the matched transaction",
    );
    // The matched transaction held M's import id, so M is created again rather than skipped.
    let stmt = c.import(&a, &trn("M", "20261005", "-7.00", ""), json!({}));
    assert!(dup_pairs(&stmt).is_empty(), "{stmt}");
    assert!(ids_in(&stmt, "matched").is_empty(), "{stmt}");
    assert_matches(
        &stmt,
        &json!({"imported": [{"import": {"id": "M", "matched": false}}]}),
        "M once its matched transaction is gone",
    );
}

#[test]
fn spec_17_9_import_ids_belong_to_their_account() {
    let c = Ctx::new();
    let (a, b) = (c.account(), c.account());
    let trns = trn("F1", "20261005", "-1.00", "ONE") + &trn("F2", "20261020", "-2.00", "TWO");
    c.import(&a, &trns, json!({}));
    let stmt = c.import(&b, &trns, json!({}));
    assert_eq!(
        ids_in(&stmt, "imported").len(),
        2,
        "into another account: {stmt}"
    );
    assert!(dup_pairs(&stmt).is_empty(), "{stmt}");
}

#[test]
fn spec_17_9_an_import_id_seen_earlier_in_the_same_import_is_a_duplicate() {
    let c = Ctx::new();
    let a = c.account();
    let trns = trn("F1", "20261005", "-1.00", "ONE") + &trn("F1", "20261025", "-9.00", "AGAIN");
    let stmt = c.import(&a, &trns, json!({}));
    let made = listed_in(&stmt, "imported");
    assert_eq!(made.len(), 1, "{stmt}");
    assert_matches(
        &stmt,
        &json!({"duplicates": [{"id": "F1", "date": "2026-10-25", "amount": -9000,
                                "payee_name": "AGAIN", "transaction_id": made[0]["id"]}]}),
        "a FITID repeated in one statement",
    );
    // Generated ids repeat across statements: each statement counts its own.
    let b = c.account();
    let file = ofx1(&[
        bank_stmt("1111", &trn("", "20261005", "-5.00", "X")),
        bank_stmt("2222", &trn("", "20261005", "-5.00", "Y")),
    ]);
    let body = c.s.import_ok(
        &c.plan,
        &file,
        json!([{"account_id": b}, {"account_id": b}]),
    );
    let first = listed_in(&body["statements"][0], "imported");
    assert_eq!(first.len(), 1, "{body}");
    assert_eq!(
        dup_pairs(&body["statements"][1]),
        vec![dup("-5000:2026-10-05:1", &first[0])],
        "{body}"
    );
}

#[test]
fn spec_17_9_earlier_bank_transactions_count_only_when_they_go_into_the_same_account() {
    let c = Ctx::new();
    let (a, b) = (c.account(), c.account());
    // One FITID in five statements: a skipped one, then into b, a, b and a in turn.
    let file = ofx1(&[
        bank_stmt("0000", &trn("X", "20261001", "-1.00", "SKIPPED")),
        bank_stmt("1111", &trn("X", "20261006", "-2.00", "B FIRST")),
        bank_stmt("2222", &trn("X", "20261012", "-3.00", "A FIRST")),
        card_stmt("3333", &trn("X", "20261018", "-4.00", "B AGAIN")),
        bank_stmt("4444", &trn("X", "20261024", "-5.00", "A AGAIN")),
    ]);
    let body = c.s.import_ok(
        &c.plan,
        &file,
        json!([null, {"account_id": b}, {"account_id": a}, {"account_id": b}, {"account_id": a}]),
    );
    let statements = &body["statements"];
    assert!(statements[0].is_null(), "{body}");
    let b_first = listed_in(&statements[1], "imported");
    let a_first = listed_in(&statements[2], "imported");
    assert_matches(
        &Value::Array(b_first.clone()),
        &json!([{"account_id": b, "amount": -2000, "import": {"id": "X"}}]),
        &format!("into b, after a skipped statement with X: {body}"),
    );
    assert!(dup_pairs(&statements[1]).is_empty(), "{body}");
    assert_matches(
        &Value::Array(a_first.clone()),
        &json!([{"account_id": a, "amount": -3000, "import": {"id": "X"}}]),
        &format!("into a, after X went into b: {body}"),
    );
    assert!(dup_pairs(&statements[2]).is_empty(), "{body}");
    assert_matches(
        &statements[3],
        &json!({"account_id": b, "imported": [], "matched": [], "before_start": [],
                "duplicates": [{"id": "X", "amount": -4000, "payee_name": "B AGAIN",
                                "transaction_id": b_first[0]["id"]}]}),
        "into b again",
    );
    assert_matches(
        &statements[4],
        &json!({"account_id": a, "imported": [], "matched": [], "before_start": [],
                "duplicates": [{"id": "X", "amount": -5000, "payee_name": "A AGAIN",
                                "transaction_id": a_first[0]["id"]}]}),
        "into a again",
    );
    // Generated import ids too.
    let (d, e) = (c.account(), c.account());
    let file = ofx1(&[
        bank_stmt("1111", &trn("", "20261005", "-5.00", "D")),
        bank_stmt("2222", &trn("", "20261005", "-5.00", "E")),
        bank_stmt("3333", &trn("", "20261005", "-5.00", "D AGAIN")),
    ]);
    let body = c.s.import_ok(
        &c.plan,
        &file,
        json!([{"account_id": d}, {"account_id": e}, {"account_id": d}]),
    );
    let d_first = listed_in(&body["statements"][0], "imported");
    assert_eq!(d_first.len(), 1, "into d: {body}");
    assert_matches(
        &body["statements"][1],
        &json!({"account_id": e, "matched": [], "duplicates": [], "before_start": [],
                "imported": [{"account_id": e, "import": {"id": "-5000:2026-10-05:1"}}]}),
        "into e, after the same generated id went into d",
    );
    assert_eq!(
        dup_pairs(&body["statements"][2]),
        vec![dup("-5000:2026-10-05:1", &d_first[0])],
        "into d again: {body}"
    );
}

#[test]
fn spec_17_9_a_repeated_import_id_is_a_duplicate_whatever_became_of_the_first() {
    let c = Ctx::new();
    // The first X is skipped by the second check; the second X is still a duplicate, of
    // nothing, since no transaction in the account has X once the import is done.
    let a = c.account();
    let seed = c.seed(&a, "OLD", "20261005", "-5.00");
    let before = c.s.transactions(&c.plan);
    let stmt = c.import(
        &a,
        &(trn("X", "20261006", "-5.00", "FIRST") + &trn("X", "20261020", "-9.00", "SECOND")),
        json!({}),
    );
    assert_matches(
        &stmt,
        &json!({"imported": [], "matched": [],
                "before_start": [],
                "duplicates": [
                    {"id": "X", "date": "2026-10-06", "amount": -5000, "payee_name": "FIRST",
                     "transaction_id": seed["id"]},
                    {"id": "X", "date": "2026-10-20", "amount": -9000, "payee_name": "SECOND",
                     "transaction_id": null}]}),
        "X twice, the first paired with OLD",
    );
    assert_eq!(
        c.s.transactions(&c.plan),
        before,
        "the import created nothing"
    );
    // The same across two statements of one import into the same account.
    let b = c.account();
    let seed = c.seed(&b, "OLD", "20261005", "-5.00");
    let file = ofx1(&[
        bank_stmt("1111", &trn("X", "20261006", "-5.00", "FIRST")),
        bank_stmt("2222", &trn("X", "20261020", "-9.00", "SECOND")),
    ]);
    let body = c.s.import_ok(
        &c.plan,
        &file,
        json!([{"account_id": b}, {"account_id": b}]),
    );
    assert_matches(
        &body,
        &json!({"statements": [
            {"imported": [], "matched": [],
             "duplicates": [{"id": "X", "transaction_id": seed["id"]}], "before_start": []},
            {"imported": [], "matched": [],
             "duplicates": [{"id": "X", "amount": -9000, "transaction_id": null}], "before_start": []}]}),
        "X in two statements, the first paired with OLD",
    );
    // When the first X is matched instead, the second is a duplicate of the match.
    let d = c.account();
    let hand = c.hand(&d, "2026-10-05", -5000);
    let stmt = c.import(
        &d,
        &(trn("X", "20261005", "-5.00", "FIRST") + &trn("X", "20261020", "-9.00", "SECOND")),
        json!({}),
    );
    assert_eq!(ids_in(&stmt, "matched"), vec![id_of(&hand)], "{stmt}");
    assert!(ids_in(&stmt, "imported").is_empty(), "{stmt}");
    assert_eq!(dup_pairs(&stmt), vec![dup("X", &hand)], "{stmt}");
}

// ---- 17.9: the second check ----

#[test]
fn spec_17_9_a_changed_fitid_with_the_same_amount_within_2_days_is_a_duplicate() {
    let c = Ctx::new();
    for (date, is_dup) in [
        ("20261013", true),
        ("20261014", true),
        ("20261015", true),
        ("20261016", true),
        ("20261017", true),
        ("20261012", false),
        ("20261018", false),
        ("20261031", false),
    ] {
        let a = c.account();
        let seed = c.seed(&a, "OLD", "20261015", "-5.00");
        let stmt = c.import(&a, &trn("NEW", date, "-5.00", "PENDING POSTED"), json!({}));
        if is_dup {
            assert_eq!(
                dup_pairs(&stmt),
                vec![dup("NEW", &seed)],
                "dated {date}: {stmt}"
            );
            assert!(ids_in(&stmt, "imported").is_empty(), "dated {date}: {stmt}");
        } else {
            assert!(dup_pairs(&stmt).is_empty(), "dated {date}: {stmt}");
            assert_eq!(ids_in(&stmt, "imported").len(), 1, "dated {date}: {stmt}");
        }
    }
    // Only the same amount.
    let a = c.account();
    c.seed(&a, "OLD", "20261015", "-5.00");
    let stmt = c.import(
        &a,
        &(trn("N1", "20261015", "-5.001", "") + &trn("N2", "20261015", "5.00", "")),
        json!({}),
    );
    assert!(dup_pairs(&stmt).is_empty(), "other amounts: {stmt}");
    assert_eq!(ids_in(&stmt, "imported").len(), 2, "{stmt}");
}

#[test]
fn spec_17_9_transactions_made_or_matched_by_the_same_import_are_not_candidates() {
    let c = Ctx::new();
    let a = c.account();
    let stmt = c.import(
        &a,
        &(trn("A", "20261005", "-5.00", "") + &trn("B", "20261006", "-5.00", "")),
        json!({}),
    );
    assert_eq!(ids_in(&stmt, "imported").len(), 2, "{stmt}");
    let b = c.account();
    let hand = c.hand(&b, "2026-10-05", -5000);
    let stmt = c.import(
        &b,
        &(trn("A", "20261005", "-5.00", "") + &trn("B", "20261006", "-5.00", "")),
        json!({}),
    );
    assert_eq!(ids_in(&stmt, "matched"), vec![id_of(&hand)], "{stmt}");
    assert_eq!(ids_in(&stmt, "imported").len(), 1, "{stmt}");
    assert!(dup_pairs(&stmt).is_empty(), "{stmt}");
}

#[test]
fn spec_17_9_each_earlier_transaction_is_the_duplicate_of_one_bank_transaction() {
    let c = Ctx::new();
    let a = c.account();
    let seed = c.seed(&a, "OLD", "20261005", "-5.00");
    let stmt = c.import(
        &a,
        &(trn("B1", "20261005", "-5.00", "") + &trn("B2", "20261006", "-5.00", "")),
        json!({}),
    );
    assert_eq!(dup_pairs(&stmt), vec![dup("B1", &seed)], "{stmt}");
    assert_matches(
        &stmt,
        &json!({"imported": [{"import": {"id": "B2"}}], "matched": []}),
        "the second bank transaction",
    );
}

#[test]
fn spec_17_9_the_first_check_runs_over_the_statement_before_the_second() {
    let c = Ctx::new();
    let a = c.account();
    let seed = c.seed(&a, "F1", "20261005", "-5.00");
    // F2 comes first and would pair with the seed, but F1 is already its duplicate.
    let stmt = c.import(
        &a,
        &(trn("F2", "20261006", "-5.00", "") + &trn("F1", "20261005", "-5.00", "")),
        json!({}),
    );
    assert_eq!(dup_pairs(&stmt), vec![dup("F1", &seed)], "{stmt}");
    assert_matches(
        &stmt,
        &json!({"imported": [{"import": {"id": "F2"}}]}),
        "F2",
    );
}

#[test]
fn spec_17_9_a_transaction_an_earlier_statement_duplicated_is_not_paired_again() {
    let c = Ctx::new();
    let a = c.account();
    let seed = c.seed(&a, "F1", "20261005", "-5.00");
    // The first statement's F1 is a duplicate of the seed, so the second statement's F2,
    // in the same import, can't be.
    let file = ofx1(&[
        bank_stmt("1111", &trn("F1", "20261005", "-5.00", "")),
        bank_stmt("2222", &trn("F2", "20261006", "-5.00", "")),
    ]);
    let body = c.s.import_ok(
        &c.plan,
        &file,
        json!([{"account_id": a}, {"account_id": a}]),
    );
    assert_eq!(
        dup_pairs(&body["statements"][0]),
        vec![dup("F1", &seed)],
        "{body}"
    );
    assert!(dup_pairs(&body["statements"][1]).is_empty(), "{body}");
    assert_matches(
        &body["statements"][1],
        &json!({"imported": [{"import": {"id": "F2"}}], "matched": []}),
        "F2",
    );
}

#[test]
fn spec_17_9_duplicates_are_listed_in_file_order_whichever_check_found_them() {
    let c = Ctx::new();
    let a = c.account();
    let seeds = c.import(
        &a,
        &(trn("OLD", "20261005", "-5.00", "OLD")
            + &trn("KEEP", "20261020", "-7.00", "KEEP")
            + &trn("THREE", "20261010", "-3.00", "THREE")),
        json!({}),
    );
    let made = listed_in(&seeds, "imported");
    assert_eq!(made.len(), 3, "test premise: {seeds}");
    let stmt = c.import(
        &a,
        &(trn("ZETA", "20261006", "-5.00", "ZETA") // the second check: OLD
            + &trn("KEEP", "20261020", "-7.00", "KEEP") // the first check
            + &trn("NEWONE", "20261025", "-9.00", "NEWONE") // created
            + &trn("ALPHA", "20261011", "-3.00", "ALPHA") // the second check: THREE
            + &trn("NEWONE", "20261026", "-8.00", "AGAIN")), // the first check: made just now
        json!({}),
    );
    let created = listed_in(&stmt, "imported");
    assert_eq!(created.len(), 1, "{stmt}");
    let got: Vec<(Value, Value)> = listed_in(&stmt, "duplicates")
        .iter()
        .map(|d| (d["id"].clone(), d["transaction_id"].clone()))
        .collect();
    assert_eq!(
        got,
        vec![
            dup("ZETA", &made[0]),
            dup("KEEP", &made[1]),
            dup("ALPHA", &made[2]),
            dup("NEWONE", &created[0]),
        ],
        "duplicates in file order: {stmt}"
    );
    assert_matches(
        &stmt,
        &json!({"duplicates": [
            {"id": "ZETA", "date": "2026-10-06", "amount": -5000, "payee_name": "ZETA"},
            {"id": "KEEP", "date": "2026-10-20", "amount": -7000, "payee_name": "KEEP"},
            {"id": "ALPHA", "date": "2026-10-11", "amount": -3000, "payee_name": "ALPHA"},
            {"id": "NEWONE", "date": "2026-10-26", "amount": -8000, "payee_name": "AGAIN"}]}),
        "each duplicate's bank data",
    );
}

#[test]
fn spec_17_9_the_closest_date_wins_then_the_one_created_first() {
    let c = Ctx::new();
    // The closest, though created second.
    let a = c.account();
    let stmt = c.import(
        &a,
        &(trn("EARLY", "20261003", "-5.00", "") + &trn("NEAR", "20261006", "-5.00", "")),
        json!({}),
    );
    let made = listed_in(&stmt, "imported");
    assert_eq!(made.len(), 2, "test premise: {stmt}");
    let stmt = c.import(&a, &trn("PROBE", "20261005", "-5.00", ""), json!({}));
    assert_eq!(
        dup_pairs(&stmt),
        vec![dup("PROBE", &made[1])],
        "the closest: {stmt}"
    );
    // As close as each other: the one created first, though it's the later date.
    let b = c.account();
    let stmt = c.import(
        &b,
        &(trn("LATER", "20261006", "-5.00", "") + &trn("SOONER", "20261004", "-5.00", "")),
        json!({}),
    );
    let made = listed_in(&stmt, "imported");
    assert_eq!(made.len(), 2, "test premise: {stmt}");
    let stmt = c.import(&b, &trn("PROBE", "20261005", "-5.00", ""), json!({}));
    assert_eq!(
        dup_pairs(&stmt),
        vec![dup("PROBE", &made[0])],
        "a tie: {stmt}"
    );
    // Bank transactions are taken in order, each pairing with the closest left.
    let d = c.account();
    let stmt = c.import(
        &d,
        &(trn("T1", "20261005", "-5.00", "") + &trn("T2", "20261007", "-5.00", "")),
        json!({}),
    );
    let made = listed_in(&stmt, "imported");
    let stmt = c.import(
        &d,
        &(trn("P1", "20261006", "-5.00", "") + &trn("P2", "20261005", "-5.00", "")),
        json!({}),
    );
    assert_eq!(
        dup_pairs(&stmt),
        vec![dup("P1", &made[0]), dup("P2", &made[1])],
        "two in order: {stmt}"
    );
}

#[test]
fn spec_17_9_not_duplicates_skips_only_the_second_check() {
    let c = Ctx::new();
    let a = c.account();
    let seed = c.seed(&a, "F1", "20261005", "-5.00");
    let stmt = c.import(
        &a,
        &trn("F2", "20261006", "-5.00", ""),
        json!({"not_duplicates": ["F2"]}),
    );
    assert!(
        dup_pairs(&stmt).is_empty(),
        "F2 listed in not_duplicates: {stmt}"
    );
    assert_eq!(ids_in(&stmt, "imported").len(), 1, "{stmt}");
    let stmt = c.import(
        &a,
        &trn("F1", "20261005", "-5.00", ""),
        json!({"not_duplicates": ["F1"]}),
    );
    assert_eq!(
        dup_pairs(&stmt),
        vec![dup("F1", &seed)],
        "F1 is had: {stmt}"
    );
    // Generated import ids too.
    let b = c.account();
    let seed = c.seed(&b, "S", "20261005", "-5.00");
    let stmt = c.import(
        &b,
        &(trn("", "20261006", "-5.00", "") + &trn("", "20261005", "-5.00", "")),
        json!({"not_duplicates": ["-5000:2026-10-06:1"]}),
    );
    assert_eq!(
        dup_pairs(&stmt),
        vec![dup("-5000:2026-10-05:1", &seed)],
        "{stmt}"
    );
    assert_matches(
        &stmt,
        &json!({"imported": [{"import": {"id": "-5000:2026-10-06:1"}}]}),
        "the one in not_duplicates",
    );
    // A bank transaction in not_duplicates can still be matched.
    let d = c.account();
    c.seed(&d, "S", "20261004", "-7.00");
    let hand = c.hand(&d, "2026-10-05", -7000);
    let stmt = c.import(
        &d,
        &trn("M", "20261005", "-7.00", ""),
        json!({"not_duplicates": ["M"]}),
    );
    assert_eq!(ids_in(&stmt, "matched"), vec![id_of(&hand)], "{stmt}");
}

#[test]
fn spec_17_9_a_bank_transaction_the_second_check_skipped_is_checked_again_later() {
    let c = Ctx::new();
    let a = c.account();
    let seed = c.seed(&a, "F1", "20261005", "-5.00");
    let stmt = c.import(&a, &trn("F2", "20261006", "-5.00", ""), json!({}));
    assert_eq!(dup_pairs(&stmt), vec![dup("F2", &seed)], "{stmt}");
    let stmt = c.import(&a, &trn("F2", "20261006", "-5.00", ""), json!({}));
    assert_eq!(dup_pairs(&stmt), vec![dup("F2", &seed)], "again: {stmt}");
    assert_status(
        &c.s.delete_transaction(&c.plan, &id_of(&seed)),
        204,
        "DELETE",
    );
    // Deleting F1's transaction forgot F1, and F2 was never had, so F2 is created.
    let stmt = c.import(&a, &trn("F2", "20261006", "-5.00", ""), json!({}));
    assert!(dup_pairs(&stmt).is_empty(), "{stmt}");
    assert_matches(
        &stmt,
        &json!({"imported": [{"import": {"id": "F2"}}]}),
        "F2 once its pair is gone",
    );
}

#[test]
fn spec_17_9_the_second_check_compares_the_transactions_current_amount_and_date() {
    let c = Ctx::new();
    let a = c.account();
    let seed = c.seed(&a, "F1", "20261005", "-5.00");
    c.s.patch_transaction_ok(
        &c.plan,
        &id_of(&seed),
        &json!({"amount": -7000, "date": "2026-10-20"}),
    );
    let stmt = c.import(&a, &trn("F2", "20261021", "-7.00", ""), json!({}));
    assert_eq!(dup_pairs(&stmt), vec![dup("F2", &seed)], "{stmt}");
    let stmt = c.import(&a, &trn("F3", "20261005", "-5.00", ""), json!({}));
    assert!(
        dup_pairs(&stmt).is_empty(),
        "the old amount and date: {stmt}"
    );
    assert_eq!(ids_in(&stmt, "imported").len(), 1, "{stmt}");
}

#[test]
fn spec_17_9_the_second_check_uses_the_amount_after_invert_amounts() {
    let c = Ctx::new();
    let a = c.account();
    let seed = c.seed(&a, "F1", "20261005", "-5.00");
    let stmt = c.import(
        &a,
        &trn_memo("F2", "20261006", "5.00", "N", "M"),
        json!({"invert_amounts": true, "swap_payee_memo": true}),
    );
    assert_matches(
        &stmt,
        &json!({"imported": [], "matched": [],
                "duplicates": [{"id": "F2", "date": "2026-10-06", "amount": -5000,
                                "payee_name": "M", "memo": "N", "transaction_id": seed["id"]}], "before_start": []}),
        "an inverted amount",
    );
}

#[test]
fn spec_17_9_matched_transactions_count_for_the_second_check() {
    let c = Ctx::new();
    let a = c.account();
    let hand = c.hand(&a, "2026-10-05", -5000);
    let stmt = c.import(&a, &trn("F1", "20261005", "-5.00", ""), json!({}));
    assert_eq!(
        ids_in(&stmt, "matched"),
        vec![id_of(&hand)],
        "test premise: {stmt}"
    );
    let stmt = c.import(&a, &trn("F2", "20261007", "-5.00", ""), json!({}));
    assert_eq!(dup_pairs(&stmt), vec![dup("F2", &hand)], "{stmt}");
}

// ---- 17.10 ----

#[test]
fn spec_17_10_a_match_changes_only_import_cleared_and_approved() {
    let s = Server::start();
    let b = Budget::new(&s);
    let hand = s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-01", "amount": -12340,
                "payee_name": "Hand Payee", "category_id": b.household, "memo": "mine",
                "approved": false, "flag_color": "purple"}),
    );
    assert_eq!(hand["cleared"], "uncleared", "test premise");
    let balances = s.balances(&b.plan, &b.checking.id);
    let stmt = s.import_into(
        &b.plan,
        &bank_file(&trn_memo(
            "F1",
            "20261011",
            "-12.34",
            "BANK NAME",
            "BANK MEMO",
        )),
        &b.checking.id,
    );
    let mut want = hand.clone();
    want["cleared"] = json!("cleared");
    want["approved"] = json!(true);
    want["import"] = json!({"id": "F1", "date": "2026-10-11", "amount": -12340,
                            "payee_name": "BANK NAME", "memo": "BANK MEMO", "matched": true});
    assert_matches(
        &stmt,
        &json!({"account_id": b.checking.id, "imported": [], "duplicates": [], "matched": [want], "before_start": []}),
        "the match",
    );
    let got = s.transaction(&b.plan, &id_of(&hand));
    assert_eq!(&got, &stmt["matched"][0], "GET after the match");
    assert_eq!(
        s.balances(&b.plan, &b.checking.id),
        (balances.0, -12340, 0),
        "balances after the match"
    );
}

#[test]
fn spec_17_10_dates_up_to_10_days_away_match() {
    let c = Ctx::new();
    for (date, matches) in [
        ("20261005", true),
        ("20261015", true),
        ("20261025", true),
        ("20261004", false),
        ("20261026", false),
    ] {
        let a = c.account();
        let hand = c.hand(&a, "2026-10-15", -5000);
        let stmt = c.import(&a, &trn("F", date, "-5.00", ""), json!({}));
        if matches {
            assert_eq!(
                ids_in(&stmt, "matched"),
                vec![id_of(&hand)],
                "dated {date}: {stmt}"
            );
            assert!(ids_in(&stmt, "imported").is_empty(), "dated {date}: {stmt}");
        } else {
            assert!(ids_in(&stmt, "matched").is_empty(), "dated {date}: {stmt}");
            assert_eq!(ids_in(&stmt, "imported").len(), 1, "dated {date}: {stmt}");
            assert!(
                c.s.transaction(&c.plan, &id_of(&hand))["import"].is_null(),
                "dated {date}"
            );
        }
    }
}

#[test]
fn spec_17_10_any_cleared_state_matches_and_only_uncleared_changes() {
    let c = Ctx::new();
    let a = c.account();
    let mut hands = Vec::new();
    for (i, cleared) in ["uncleared", "cleared", "reconciled"].iter().enumerate() {
        hands.push(c.s.create_transaction(
            &c.plan,
            &json!({"account_id": a, "date": "2026-10-05", "amount": -1000 * (i as i64 + 1),
                    "cleared": cleared}),
        ));
    }
    let stmt = c.import(
        &a,
        &(trn("A", "20261005", "-1.00", "")
            + &trn("B", "20261005", "-2.00", "")
            + &trn("C", "20261005", "-3.00", "")),
        json!({}),
    );
    assert_matches(
        &stmt,
        &json!({"imported": [], "matched": [
            {"id": hands[0]["id"], "cleared": "cleared"},
            {"id": hands[1]["id"], "cleared": "cleared"},
            {"id": hands[2]["id"], "cleared": "reconciled"}]}),
        "matches in each cleared state",
    );
}

#[test]
fn spec_17_10_starting_balances_and_reconciliation_adjustments_never_match() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let account = id_of(&s.create_account(
        &plan,
        &json!({"name": "Opening", "type": "checking", "starting_balance": 5000,
                "starting_date": "2026-10-01"}),
    ));
    let rec = s.post(
        &format!("/plans/{plan}/accounts/{account}/reconcile"),
        &json!({"balance": 3766, "date": "2026-10-10"}),
    );
    assert_status(&rec, 200, "reconcile");
    assert_eq!(rec.json()["adjustment"]["amount"], -1234, "test premise");
    // Any transaction whose payee has one of those names.
    s.create_transaction(
        &plan,
        &json!({"account_id": account, "date": "2026-10-12", "amount": -777,
                "payee_name": "Starting Balance"}),
    );
    s.create_transaction(
        &plan,
        &json!({"account_id": account, "date": "2026-10-13", "amount": -888,
                "payee_name": "Reconciliation Balance Adjustment"}),
    );
    let before = s.transactions(&plan);
    let stmt = s.import_into(
        &plan,
        &bank_file(
            &(trn("A", "20261001", "5.00", "")
                + &trn("B", "20261010", "-1.234", "")
                + &trn("C", "20261012", "-0.777", "")
                + &trn("D", "20261013", "-0.888", "")),
        ),
        &account,
    );
    assert!(ids_in(&stmt, "matched").is_empty(), "{stmt}");
    assert_eq!(ids_in(&stmt, "imported").len(), 4, "{stmt}");
    for t in before {
        assert_eq!(
            s.transaction(&plan, &id_of(&t)),
            t,
            "a transaction that mustn't match"
        );
    }
}

#[test]
fn spec_17_10_a_starting_balance_whose_payee_is_renamed_can_match() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let account = id_of(&s.create_account(
        &plan,
        &json!({"name": "Opening", "type": "checking", "starting_balance": 5000,
                "starting_date": "2026-10-01"}),
    ));
    let start = s.transactions(&plan)[0].clone();
    s.patch_ok(
        &format!("/plans/{plan}/payees/{}", str_field(&start, "payee_id")),
        &json!({"name": "Opening deposit"}),
    );
    let stmt = s.import_into(
        &plan,
        &bank_file(&trn("A", "20261001", "5.00", "")),
        &account,
    );
    assert_eq!(ids_in(&stmt, "matched"), vec![id_of(&start)], "{stmt}");
}

#[test]
fn spec_17_10_splits_and_transfer_halves_can_match() {
    let s = Server::start();
    let b = Budget::new(&s);
    let split = s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -9000,
                "subtransactions": [{"amount": -6000, "category_id": b.groceries},
                                    {"amount": -3000, "category_id": b.household, "memo": "bulbs"}]}),
    );
    let out = s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-06", "amount": -5000,
                "payee_id": b.savings.payee, "memo": "to savings"}),
    );
    let in_id = str_field(&out, "transfer_transaction_id");
    let in_before = s.transaction(&b.plan, &in_id);
    let stmt = s.import_into(
        &b.plan,
        &bank_file(
            &(trn("S", "20261005", "-9.00", "MEGASTORE") + &trn("T", "20261006", "-5.00", "XFER")),
        ),
        &b.checking.id,
    );
    let mut want_split = split.clone();
    want_split["cleared"] = json!("cleared");
    want_split["import"] = json!({"id": "S", "matched": true});
    let mut want_out = out.clone();
    want_out["cleared"] = json!("cleared");
    want_out["import"] = json!({"id": "T", "matched": true});
    assert_matches(
        &stmt,
        &json!({"imported": [], "duplicates": [], "matched": [want_split, want_out], "before_start": []}),
        "matching a split and a transfer half",
    );
    assert_eq!(
        s.transaction(&b.plan, &in_id),
        in_before,
        "the transfer's other half"
    );
    // The other half matches an import into its own account.
    let out_after = s.transaction(&b.plan, &id_of(&out));
    let stmt = s.import_into(
        &b.plan,
        &bank_file(&trn("U", "20261007", "5.00", "XFER IN")),
        &b.savings.id,
    );
    assert_matches(
        &stmt,
        &json!({"imported": [], "matched": [{"id": in_id, "transfer_transaction_id": out["id"],
                                             "import": {"id": "U", "matched": true}}]}),
        "matching the other half",
    );
    assert_eq!(
        s.transaction(&b.plan, &id_of(&out)),
        out_after,
        "the first half after its other half matched"
    );
}

#[test]
fn spec_17_10_the_closest_date_wins_then_the_one_created_first() {
    let c = Ctx::new();
    let a = c.account();
    c.hand(&a, "2026-10-01", -5000);
    let near = c.hand(&a, "2026-10-08", -5000);
    let stmt = c.import(&a, &trn("F", "20261006", "-5.00", ""), json!({}));
    assert_eq!(
        ids_in(&stmt, "matched"),
        vec![id_of(&near)],
        "the closest: {stmt}"
    );
    let b = c.account();
    let first = c.hand(&b, "2026-10-07", -5000);
    c.hand(&b, "2026-10-05", -5000);
    let stmt = c.import(&b, &trn("F", "20261006", "-5.00", ""), json!({}));
    assert_eq!(
        ids_in(&stmt, "matched"),
        vec![id_of(&first)],
        "a tie: {stmt}"
    );
}

#[test]
fn spec_17_10_bank_transactions_are_matched_in_file_order() {
    let c = Ctx::new();
    let a = c.account();
    let hand = c.hand(&a, "2026-10-05", -5000);
    let stmt = c.import(
        &a,
        &(trn("FAR", "20261009", "-5.00", "") + &trn("EXACT", "20261005", "-5.00", "")),
        json!({}),
    );
    assert_matches(
        &stmt,
        &json!({"matched": [{"id": hand["id"], "import": {"id": "FAR"}}],
                "imported": [{"import": {"id": "EXACT"}}], "duplicates": [], "before_start": []}),
        "the first bank transaction takes the match",
    );
    // `matched` is in the order of matching.
    let b = c.account();
    let one = c.hand(&b, "2026-10-05", -1000);
    let two = c.hand(&b, "2026-10-05", -2000);
    let stmt = c.import(
        &b,
        &(trn("B2", "20261005", "-2.00", "") + &trn("B1", "20261005", "-1.00", "")),
        json!({}),
    );
    assert_eq!(
        ids_in(&stmt, "matched"),
        vec![id_of(&two), id_of(&one)],
        "{stmt}"
    );
}

#[test]
fn spec_17_10_only_the_same_account_and_amount_match() {
    let c = Ctx::new();
    let (a, other) = (c.account(), c.account());
    let elsewhere = c.hand(&other, "2026-10-05", -5000);
    let near = c.hand(&a, "2026-10-05", -5001);
    let stmt = c.import(&a, &trn("F", "20261005", "-5.00", ""), json!({}));
    assert!(ids_in(&stmt, "matched").is_empty(), "{stmt}");
    assert_eq!(ids_in(&stmt, "imported").len(), 1, "{stmt}");
    for t in [elsewhere, near] {
        assert!(
            c.s.transaction(&c.plan, &id_of(&t))["import"].is_null(),
            "{t}"
        );
    }
}

#[test]
fn spec_17_10_imported_and_duplicated_transactions_are_never_matched() {
    let c = Ctx::new();
    let a = c.account();
    let seed = c.seed(&a, "F1", "20261005", "-5.00");
    // Five days away: not a duplicate, and the seed was imported, so not a match either.
    let stmt = c.import(&a, &trn("F2", "20261010", "-5.00", ""), json!({}));
    assert!(ids_in(&stmt, "matched").is_empty(), "{stmt}");
    assert_eq!(ids_in(&stmt, "imported").len(), 1, "{stmt}");
    // A duplicate isn't matched to a transaction entered by hand.
    let hand = c.hand(&a, "2026-10-05", -5000);
    let stmt = c.import(&a, &trn("F1", "20261005", "-5.00", ""), json!({}));
    assert_eq!(dup_pairs(&stmt), vec![dup("F1", &seed)], "{stmt}");
    assert!(c.s.transaction(&c.plan, &id_of(&hand))["import"].is_null());
}

#[test]
fn spec_17_10_tracking_and_credit_accounts_match_too() {
    let s = Server::start();
    let b = Budget::new(&s);
    for account in [&b.house, &b.visa, &b.mortgage] {
        let hand = s.create_transaction(
            &b.plan,
            &json!({"account_id": account.id, "date": "2026-10-05", "amount": 2500}),
        );
        let stmt = s.import_into(
            &b.plan,
            &bank_file(&trn("F", "20261004", "2.50", "")),
            &account.id,
        );
        assert_matches(
            &stmt,
            &json!({"imported": [], "matched": [{"id": hand["id"], "cleared": "cleared",
                                                 "import": {"id": "F", "matched": true}}]}),
            "a match",
        );
    }
}
