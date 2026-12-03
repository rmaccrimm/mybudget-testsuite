//! SPEC 17.16: the preview's dry run, which says what the import would do with each bank
//! transaction, and 17.6's `outcome`, which every transaction in a preview has. The dry run
//! must agree with the import that follows it, so most checks here compare the two.

use mybudget_testsuite::*;

/// A server with a plan named Household holding an empty Checking.
struct Ctx {
    s: Server,
    plan: String,
    checking: String,
}

impl Ctx {
    fn new() -> Ctx {
        let s = Server::start();
        let plan = s.plan_id("Household");
        let checking = id_of(&s.add_account(&plan, "Checking", "checking", 0));
        Ctx { s, plan, checking }
    }
}

/// Asserts that `actual` (outcomes, in order) has what `want` has, each in turn.
fn assert_outcomes(actual: &[Value], want: &[Value], what: &str) {
    assert_eq!(actual.len(), want.len(), "{what}: outcomes {actual:?}");
    for (got, w) in actual.iter().zip(want) {
        assert_matches(got, w, what);
    }
}

/// Asserts that the dry run `dry` says what the import `imp` of the same body then did,
/// bank transaction by bank transaction (17.16). Import ids must be unique in a statement.
fn assert_agrees(dry: &Value, imp: &Value, what: &str) {
    let dry_stmts = dry["statements"]
        .as_array()
        .expect("the dry run's statements");
    let imp_stmts = imp["statements"]
        .as_array()
        .expect("the import's statements");
    assert_eq!(dry_stmts.len(), imp_stmts.len(), "{what}: statements");
    for (i, (d, im)) in dry_stmts.iter().zip(imp_stmts).enumerate() {
        let what = format!("{what}, statement {i}");
        if im.is_null() {
            assert!(
                outcomes_of(d).iter().all(Value::is_null),
                "{what}: a skipped statement has outcomes"
            );
            continue;
        }
        let imported = listed_in(im, "imported");
        let matched = listed_in(im, "matched");
        let duplicates = listed_in(im, "duplicates");
        let before_start = listed_in(im, "before_start");
        let created: Vec<Value> = imported.iter().map(|t| t["id"].clone()).collect();
        let (mut new_n, mut matched_n, mut dup_n, mut before_n) = (0, 0, 0, 0);
        for t in d["transactions"].as_array().expect("the transactions") {
            let import_id = t["import_id"].clone();
            let outcome = &t["outcome"];
            let status = outcome["status"]
                .as_str()
                .unwrap_or_else(|| panic!("{what}: the outcome of {import_id} is {outcome}"));
            match status {
                "new" => {
                    new_n += 1;
                    assert!(
                        outcome["transaction_id"].is_null(),
                        "{what}: {import_id} is new but has {outcome}"
                    );
                    assert!(
                        imported.iter().any(|x| x["import"]["id"] == import_id),
                        "{what}: {import_id} is new in the dry run, but the import didn't create it: {imported:?}"
                    );
                }
                "matched" => {
                    matched_n += 1;
                    let want = &outcome["transaction_id"];
                    assert!(
                        matched
                            .iter()
                            .any(|x| x["import"]["id"] == import_id && x["id"] == *want),
                        "{what}: {import_id} should match {want}, but the import matched {matched:?}"
                    );
                }
                "duplicate" => {
                    dup_n += 1;
                    let dup = duplicates
                        .iter()
                        .find(|x| x["id"] == import_id)
                        .unwrap_or_else(|| {
                            panic!("{what}: {import_id} is a duplicate in the dry run, but the import's duplicates are {duplicates:?}")
                        });
                    // 17.16: null when the transaction it duplicates is one the import creates.
                    let paired = &dup["transaction_id"];
                    let want = if created.contains(paired) {
                        Value::Null
                    } else {
                        paired.clone()
                    };
                    assert_eq!(
                        outcome["transaction_id"], want,
                        "{what}: {import_id}, duplicating {paired}"
                    );
                }
                "before_start" => {
                    before_n += 1;
                    assert!(
                        outcome["transaction_id"].is_null(),
                        "{what}: {import_id} is before the start but has {outcome}"
                    );
                    assert!(
                        before_start.iter().any(|x| x["id"] == import_id),
                        "{what}: {import_id} is before the start in the dry run, but the import's before_start is {before_start:?}"
                    );
                }
                other => panic!("{what}: the status {other:?}"),
            }
        }
        assert_eq!(new_n, imported.len(), "{what}: new transactions");
        assert_eq!(matched_n, matched.len(), "{what}: matched transactions");
        assert_eq!(dup_n, duplicates.len(), "{what}: duplicates");
        assert_eq!(before_n, before_start.len(), "{what}: before_start");
    }
}

// ---- 17.6 ----

#[test]
fn spec_17_6_each_transaction_has_an_outcome_null_without_statements() {
    let c = Ctx::new();
    let file = ofx1(&[
        bank_stmt(
            "1",
            &(trn("A", "20261005", "-5.00", "X") + &trn("B", "20261006", "-6.00", "Y")),
        ),
        card_stmt("2", &trn("C", "20261007", "-7.00", "Z")),
    ]);
    for body in [
        c.s.preview_ok(&c.plan, &file),
        c.s.dry_run_ok(&c.plan, &file, json!([null, null])),
    ] {
        let stmts = body["statements"].as_array().expect("statements");
        assert_eq!(stmts.len(), 2, "{body}");
        for (i, stmt) in stmts.iter().enumerate() {
            let txns = stmt["transactions"].as_array().expect("transactions");
            assert!(!txns.is_empty(), "test premise: statement {i}");
            for t in txns {
                assert_eq!(
                    t.get("outcome"),
                    Some(&Value::Null),
                    "statement {i}: a transaction without an outcome: {t}"
                );
            }
        }
    }
}

// ---- 17.16 ----

#[test]
fn spec_17_16_an_entry_of_null_gives_its_statement_null_outcomes() {
    let c = Ctx::new();
    let file = ofx1(&[
        bank_stmt("1", &trn("A", "20261005", "-5.00", "X")),
        bank_stmt("2", &trn("B", "20261006", "-6.00", "Y")),
    ]);
    let body =
        c.s.dry_run_ok(&c.plan, &file, json!([null, {"account_id": c.checking}]));
    assert!(
        outcomes_of(&body["statements"][0])
            .iter()
            .all(Value::is_null),
        "the skipped statement's outcomes: {body}"
    );
    assert_outcomes(
        &outcomes_of(&body["statements"][1]),
        &[json!({"status": "new", "transaction_id": null})],
        "the other statement",
    );
}

#[test]
fn spec_17_16_shows_what_the_import_would_do_and_changes_nothing() {
    let s = Server::start();
    let e = ExamplePlan::new(&s);
    let before = s.plan_snapshot(&e.plan);
    let body = s.dry_run_ok(
        &e.plan,
        &example_file(),
        json!([{"account_id": e.checking}]),
    );
    assert_outcomes(
        &outcomes_of(&body["statements"][0]),
        &[
            json!({"status": "matched", "transaction_id": e.shop_txn}),
            json!({"status": "new", "transaction_id": null}),
            json!({"status": "new", "transaction_id": null}),
        ],
        "17.16 on 17.7's plan",
    );
    assert_eq!(
        s.plan_snapshot(&e.plan),
        before,
        "the dry run changed the plan"
    );
}

#[test]
fn spec_17_16_after_an_import_every_bank_transaction_is_a_duplicate() {
    let s = Server::start();
    let e = ExamplePlan::new(&s);
    let stmt = e.import_example(&s);
    let matched = listed_in(&stmt, "matched");
    let imported = listed_in(&stmt, "imported");
    assert_eq!(matched.len(), 1, "test premise: {stmt}");
    assert_eq!(imported.len(), 2, "test premise: {stmt}");
    let body = s.dry_run_ok(
        &e.plan,
        &example_file(),
        json!([{"account_id": e.checking}]),
    );
    assert_outcomes(
        &outcomes_of(&body["statements"][0]),
        &[
            json!({"status": "duplicate", "transaction_id": matched[0]["id"]}),
            json!({"status": "duplicate", "transaction_id": imported[0]["id"]}),
            json!({"status": "duplicate", "transaction_id": imported[1]["id"]}),
        ],
        "the example after its import",
    );
}

#[test]
fn spec_17_16_the_dry_run_changes_nothing_and_remembers_nothing() {
    let s = Server::start();
    let e = ExamplePlan::new(&s);
    let before = s.plan_snapshot(&e.plan);
    let options =
        json!([{"account_id": e.checking, "swap_payee_memo": true, "invert_amounts": true}]);
    for _ in 0..2 {
        s.dry_run_ok(&e.plan, &example_file(), options.clone());
    }
    assert_eq!(
        s.plan_snapshot(&e.plan),
        before,
        "the plan after two dry runs"
    );
    // What an import remembers (17.13) is only what an import does.
    assert_matches(
        &s.preview_first(&e.plan, &example_file()),
        &json!({"account_id": null, "swap_payee_memo": false, "invert_amounts": false}),
        "a preview after the dry runs",
    );
    let stmt = e.import_example(&s);
    assert_eq!(listed_in(&stmt, "matched").len(), 1, "matched: {stmt}");
    assert_eq!(listed_in(&stmt, "imported").len(), 2, "imported: {stmt}");
}

#[test]
fn spec_17_16_checks_its_statements_as_17_7_does() {
    let s = Server::start();
    let e = ExamplePlan::new(&s);
    let other = s.plan_id("Other");
    let elsewhere = id_of(&s.add_account(&other, "Elsewhere", "checking", 0));
    let missing = "3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37";
    let file = example_file();
    for statements in [
        json!([]),
        json!([{"account_id": e.checking}, {"account_id": e.checking}]),
        json!(null),
        json!({"account_id": e.checking}),
        json!("all"),
        json!([{}]),
        json!([{"account_id": missing}]),
        json!([{"account_id": elsewhere}]),
        json!([{"account_id": e.checking, "invert_amounts": "yes"}]),
        json!([{"account_id": e.checking, "swap_payee_memo": 1}]),
        json!([{"account_id": e.checking, "not_duplicates": "x"}]),
        json!([{"account_id": e.checking, "not_duplicates": [5]}]),
    ] {
        let res = s.dry_run(&e.plan, &file, statements.clone());
        assert_error(
            &res,
            400,
            &format!("a dry run with statements {statements}"),
        );
    }
}

#[test]
fn spec_17_16_a_duplicate_of_a_transaction_the_import_creates_has_no_transaction_id() {
    let c = Ctx::new();
    // The second bank transaction has the first one's FITID, so it duplicates the transaction
    // the import creates from the first.
    let file = bank_file(
        &(trn("R1", "20261005", "-5.00", "SHOP") + &trn("R1", "20261006", "-6.00", "SHOP")),
    );
    let body =
        c.s.dry_run_ok(&c.plan, &file, json!([{"account_id": c.checking}]));
    assert_outcomes(
        &outcomes_of(&body["statements"][0]),
        &[
            json!({"status": "new", "transaction_id": null}),
            json!({"status": "duplicate", "transaction_id": null}),
        ],
        "a repeated FITID",
    );
    let stmt = c.s.import_into(&c.plan, &file, &c.checking);
    let created = listed_in(&stmt, "imported");
    let dups = listed_in(&stmt, "duplicates");
    assert_eq!(created.len(), 1, "{stmt}");
    assert_eq!(dups.len(), 1, "{stmt}");
    assert_eq!(dups[0]["transaction_id"], created[0]["id"], "{stmt}");
}

#[test]
fn spec_17_16_a_duplicate_of_a_matched_transaction_gives_the_matched_transaction() {
    let s = Server::start();
    let e = ExamplePlan::new(&s);
    // Both bank transactions have one FITID. The first matches the Corner Shop transaction.
    let file = bank_file(
        &(trn("R1", "20261005", "-120.00", "CORNER SHOP")
            + &trn("R1", "20261006", "-120.00", "CORNER SHOP")),
    );
    let body = s.dry_run_ok(&e.plan, &file, json!([{"account_id": e.checking}]));
    assert_outcomes(
        &outcomes_of(&body["statements"][0]),
        &[
            json!({"status": "matched", "transaction_id": e.shop_txn}),
            json!({"status": "duplicate", "transaction_id": e.shop_txn}),
        ],
        "a repeated FITID after a match",
    );
    let stmt = s.import_into(&e.plan, &file, &e.checking);
    assert_eq!(
        listed_in(&stmt, "duplicates")[0]["transaction_id"],
        json!(e.shop_txn),
        "{stmt}"
    );
}

#[test]
fn spec_17_16_a_match_needs_a_date_within_10_days() {
    let s = Server::start();
    let e = ExamplePlan::new(&s);
    // The Corner Shop transaction is dated 2026-10-04. Ten days after is a match; eleven is not.
    let ten = bank_file(&trn("W1", "20261014", "-120.00", "SHOP"));
    let eleven = bank_file(&trn("W2", "20261015", "-120.00", "SHOP"));
    let body = s.dry_run_ok(&e.plan, &ten, json!([{"account_id": e.checking}]));
    assert_outcomes(
        &outcomes_of(&body["statements"][0]),
        &[json!({"status": "matched", "transaction_id": e.shop_txn})],
        "ten days after",
    );
    let body = s.dry_run_ok(&e.plan, &eleven, json!([{"account_id": e.checking}]));
    assert_outcomes(
        &outcomes_of(&body["statements"][0]),
        &[json!({"status": "new", "transaction_id": null})],
        "eleven days after",
    );
}

#[test]
fn spec_17_16_a_second_duplicate_gives_the_transaction_it_pairs_with() {
    let c = Ctx::new();
    let stmt = c.s.import_into(
        &c.plan,
        &bank_file(&trn("C1", "20261015", "-20.00", "X")),
        &c.checking,
    );
    let paired = listed_in(&stmt, "imported")[0]["id"].clone();
    // Two days later, same amount, another FITID: the second check's duplicate.
    let two_days = bank_file(&trn("NEW1", "20261017", "-20.00", "X"));
    let body =
        c.s.dry_run_ok(&c.plan, &two_days, json!([{"account_id": c.checking}]));
    assert_outcomes(
        &outcomes_of(&body["statements"][0]),
        &[json!({"status": "duplicate", "transaction_id": paired})],
        "two days after, with another FITID",
    );
    let body = c.s.dry_run_ok(
        &c.plan,
        &two_days,
        json!([{"account_id": c.checking, "not_duplicates": ["NEW1"]}]),
    );
    assert_outcomes(
        &outcomes_of(&body["statements"][0]),
        &[json!({"status": "new", "transaction_id": null})],
        "the same transaction in not_duplicates",
    );
    let three_days = bank_file(&trn("NEW2", "20261018", "-20.00", "X"));
    let body =
        c.s.dry_run_ok(&c.plan, &three_days, json!([{"account_id": c.checking}]));
    assert_outcomes(
        &outcomes_of(&body["statements"][0]),
        &[json!({"status": "new", "transaction_id": null})],
        "three days after",
    );
    let stmt = c.s.import_into(&c.plan, &two_days, &c.checking);
    assert_eq!(
        listed_in(&stmt, "duplicates")[0]["transaction_id"],
        paired,
        "{stmt}"
    );
}

#[test]
fn spec_17_16_a_match_uses_the_amount_the_options_give() {
    let c = Ctx::new();
    let refund = id_of(&c.s.create_transaction(
        &c.plan,
        &json!({"account_id": c.checking, "date": "2026-10-05", "amount": 50000, "payee_name": "Refund"}),
    ));
    // A bank that writes the refund as a debit: its -50.00, inverted, is the hand-entered +50.00.
    let file = bank_file(&trn("F1", "20261006", "-50.00", "REFUND"));
    let body = c.s.dry_run_ok(
        &c.plan,
        &file,
        json!([{"account_id": c.checking, "invert_amounts": true}]),
    );
    assert_outcomes(
        &outcomes_of(&body["statements"][0]),
        &[json!({"status": "matched", "transaction_id": refund})],
        "a bank amount inverted to match",
    );
    let body =
        c.s.dry_run_ok(&c.plan, &file, json!([{"account_id": c.checking}]));
    assert_outcomes(
        &outcomes_of(&body["statements"][0]),
        &[json!({"status": "new", "transaction_id": null})],
        "the same amount without the option",
    );
}

#[test]
fn spec_17_16_a_closed_account_gets_outcomes_as_its_import_would() {
    let c = Ctx::new();
    c.s.patch_ok(
        &format!("/plans/{}/accounts/{}", c.plan, c.checking),
        &json!({"closed": true}),
    );
    let file = bank_file(
        &(trn("K1", "20261006", "-12.00", "CAFE") + &trn("K2", "20261008", "3.00", "REFUND")),
    );
    let statements = json!([{"account_id": c.checking}]);
    let dry = c.s.dry_run_ok(&c.plan, &file, statements.clone());
    assert_outcomes(
        &outcomes_of(&dry["statements"][0]),
        &[
            json!({"status": "new", "transaction_id": null}),
            json!({"status": "new", "transaction_id": null}),
        ],
        "a closed account, before the import",
    );
    let res = c.s.import(&c.plan, &file, statements.clone());
    assert_status(&res, 200, "the import into the closed account");
    assert_agrees(&dry, &res.json(), "a closed account");
    let created: Vec<Value> = listed_in(&res.json()["statements"][0], "imported")
        .iter()
        .map(|t| t["id"].clone())
        .collect();
    assert_eq!(created.len(), 2, "test premise: {}", res.text());
    let again = c.s.dry_run_ok(&c.plan, &file, statements);
    assert_outcomes(
        &outcomes_of(&again["statements"][0]),
        &[
            json!({"status": "duplicate", "transaction_id": created[0]}),
            json!({"status": "duplicate", "transaction_id": created[1]}),
        ],
        "a closed account, after the import",
    );
}

#[test]
fn spec_17_16_a_pending_import_gives_the_same_outcomes_as_its_file() {
    let s = Server::start();
    let e = ExamplePlan::new(&s);
    let id = id_of(&s.add_pending(&e.plan, &example_file(), "October.ofx", json!(e.checking)));
    let statements = json!([{"account_id": e.checking}]);
    let by_file = s.dry_run_ok(&e.plan, &example_file(), statements.clone());
    let res = s.dry_run_pending(&e.plan, &id, statements);
    assert_status(&res, 200, "the dry run of the pending import");
    assert_eq!(
        outcomes_of(&res.json()["statements"][0]),
        outcomes_of(&by_file["statements"][0]),
        "the pending import's outcomes"
    );
}

// ---- 17.16 agrees with 17.7 ----

/// Builds Household's Checking with the transactions the agreement files match against: a
/// hand-entered Cafe (-50.00 on 2026-10-05) and Refund (+200.00 on 2026-10-10), and an earlier
/// import of C1 (-20.00 on 10-15) and C2 (-7.00 on 10-20). Returns the plan and Checking.
fn agreement_plan(s: &Server) -> (String, String) {
    let plan = s.plan_id("Household");
    let checking = id_of(&s.add_account(&plan, "Checking", "checking", 0));
    s.create_transaction(
        &plan,
        &json!({"account_id": checking, "date": "2026-10-05", "amount": -50000, "payee_name": "Cafe"}),
    );
    s.create_transaction(
        &plan,
        &json!({"account_id": checking, "date": "2026-10-10", "amount": 200000, "payee_name": "Refund"}),
    );
    let earlier =
        bank_file(&(trn("C1", "20261015", "-20.00", "X") + &trn("C2", "20261020", "-7.00", "Y")));
    s.import_into(&plan, &earlier, &checking);
    (plan, checking)
}

/// A file with a match to each hand-entered transaction, a second match that finds its
/// transaction taken, a duplicate by FITID, duplicates by the second check at one and at
/// three days, a second-check candidate, a new transaction, and nothing near any other.
fn mixed_file() -> Vec<u8> {
    bank_file(
        &(trn("A1", "20261006", "-50.00", "CAFE")
            + &trn("B1", "20261009", "200.00", "REFUND")
            + &trn("B2", "20261012", "200.00", "REFUND")
            + &trn("C1", "20261015", "-20.00", "X")
            + &trn("D1", "20261017", "-20.00", "X")
            + &trn("C2b", "20261022", "-7.00", "Y")
            + &trn("E1", "20261101", "-9.00", "Z")
            + &trn("F1", "20261030", "-9.00", "Z")),
    )
}

/// `mixed_file` as a bank that writes spending as positive, with the options that undo it.
fn flipped_file() -> Vec<u8> {
    bank_file(
        &(trn("A1", "20261006", "50.00", "CAFE")
            + &trn("B1", "20261009", "-200.00", "REFUND")
            + &trn("B2", "20261012", "-200.00", "REFUND")
            + &trn("C1", "20261015", "20.00", "X")
            + &trn("D1", "20261017", "20.00", "X")
            + &trn("C2b", "20261022", "7.00", "Y")
            + &trn("E1", "20261101", "9.00", "Z")),
    )
}

#[test]
fn spec_17_16_the_outcomes_agree_with_the_import_that_follows() {
    let s = Server::start();
    let (plan, checking) = agreement_plan(&s);
    let statements = json!([{"account_id": checking}]);
    let dry = s.dry_run_ok(&plan, &mixed_file(), statements.clone());
    let res = s.import(&plan, &mixed_file(), statements);
    assert_status(&res, 200, "the import of the mixed file");
    assert_agrees(&dry, &res.json(), "the mixed file");
    let stmt = &res.json()["statements"][0];
    for field in ["imported", "matched", "duplicates"] {
        assert!(
            !listed_in(stmt, field).is_empty(),
            "test premise: the import has no {field}: {stmt}"
        );
    }
}

#[test]
fn spec_17_16_the_outcomes_agree_with_the_import_under_options() {
    let s = Server::start();
    let (plan, checking) = agreement_plan(&s);
    let statements = json!([{"account_id": checking, "swap_payee_memo": true,
                             "invert_amounts": true, "not_duplicates": ["D1"]}]);
    let dry = s.dry_run_ok(&plan, &flipped_file(), statements.clone());
    let res = s.import(&plan, &flipped_file(), statements);
    assert_status(&res, 200, "the import of the flipped file");
    assert_agrees(&dry, &res.json(), "the flipped file under options");
    let stmt = &res.json()["statements"][0];
    for field in ["imported", "matched", "duplicates"] {
        assert!(
            !listed_in(stmt, field).is_empty(),
            "test premise: the import has no {field}: {stmt}"
        );
    }
}

#[test]
fn spec_17_16_the_outcomes_agree_with_the_import_of_a_pending_import() {
    let s = Server::start();
    let (plan, checking) = agreement_plan(&s);
    let id = id_of(&s.add_pending(&plan, &mixed_file(), "mixed.ofx", json!(checking)));
    let statements = json!([{"account_id": checking}]);
    let dry = s.dry_run_pending(&plan, &id, statements.clone());
    assert_status(&dry, 200, "the dry run of the pending import");
    let res = s.import_pending(&plan, &id, statements);
    assert_status(&res, 200, "the import of the pending import");
    assert_agrees(&dry.json(), &res.json(), "the pending import");
}

/// 17.17's example in a preview: the Corner Shop transaction, dated before the start, has the
/// outcome `before_start`, though a hand-entered transaction would otherwise match it. The
/// dry run changes nothing, and agrees with the import.
#[test]
fn spec_17_16_a_transaction_before_the_start_has_the_outcome_before_start() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = id_of(&s.create_account(
        &plan,
        &json!({"name": "Checking", "type": "checking", "starting_balance": 2500000,
                "starting_date": "2026-10-15"}),
    ));
    s.create_transaction(
        &plan,
        &json!({"account_id": checking, "date": "2026-10-04", "amount": -120000,
                "payee_name": "Corner Shop"}),
    );
    let file = bank_file(
        &(trn("SHOP", "20261005", "-120.00", "CORNER SHOP #42")
            + &trn("PAY", "20261015", "1800.00", "ACME PAYROLL")
            + &trn("POWER", "20261020", "-64.99", "CITY POWER")),
    );
    let statements = json!([{"account_id": checking}]);
    let before = s.transactions(&plan);
    let dry = s.dry_run_ok(&plan, &file, statements.clone());
    assert_eq!(s.transactions(&plan), before, "a dry run changes nothing");
    assert_outcomes(
        &outcomes_of(&dry["statements"][0]),
        &[
            json!({"status": "before_start", "transaction_id": null}),
            json!({"status": "new", "transaction_id": null}),
            json!({"status": "new", "transaction_id": null}),
        ],
        "the dry run with a start",
    );
    let res = s.import(&plan, &file, statements);
    assert_status(&res, 200, "the import");
    assert_agrees(&dry, &res.json(), "the file with a start");
    assert_eq!(
        listed_in(&res.json()["statements"][0], "before_start").len(),
        1,
        "the import's before_start"
    );
}
