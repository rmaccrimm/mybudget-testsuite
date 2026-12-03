//! SPEC 17.15: imports are saved in schema version 2, which migrates both ways; and 15.10
//! for the requests section 17 adds.

use mybudget_testsuite::*;

/// A card statement for account `9999` with two transactions.
fn card_file() -> Vec<u8> {
    ofx1(&[card_stmt(
        "9999",
        &(trn_memo("C1", "20261008", "12.50", "CAFE", "LATTE")
            + &trn("C2", "20261009", "3.00", "")),
    )])
}

/// A plan with every kind of import data: 17.7's example imported into Checking (one match,
/// two new transactions), the match undone (17.14), one imported transaction deleted, and a
/// card statement imported into Visa with both options. Returns the plan and Visa's id.
fn build(s: &Server) -> (ExamplePlan, String) {
    let e = ExamplePlan::new(s);
    let stmt = e.import_example(s);
    assert_status(&s.unmatch(&e.plan, &e.shop_txn), 200, "unmatch");
    let power = id_of(&listed_in(&stmt, "imported")[1]);
    assert_status(
        &s.delete_transaction(&e.plan, &power),
        204,
        "DELETE POWER_TXN_ID",
    );
    let visa = id_of(&s.add_account(&e.plan, "Visa", "creditCard", 0));
    s.import_with(
        &e.plan,
        &card_file(),
        json!({"account_id": visa, "swap_payee_memo": true, "invert_amounts": true}),
    );
    (e, visa)
}

/// What the plan serves about imports: its transactions (with `import`), and the previews
/// of both files.
fn import_state(s: &Server, plan: &str) -> Value {
    json!({
        "transactions": s.transactions(plan),
        "example preview": s.preview_ok(plan, &example_file()),
        "card preview": s.preview_ok(plan, &card_file()),
    })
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

fn months() -> Vec<String> {
    months_between("2026-09", "2026-12")
}

#[test]
fn spec_17_15_imports_survive_a_restart() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let (e, visa) = build(&s);
    assert_eq!(
        user_version(dir.file("Household.sqlite")),
        LATEST_VERSION,
        "the plan file's version"
    );
    // The deleted power bill's import id was forgotten (17.9), so the example creates it again.
    let recreated = e.import_example(&s);
    assert_eq!(
        listed_in(&recreated, "imported").len(),
        1,
        "the deleted power bill is created again (17.9): {recreated}"
    );
    assert_eq!(
        dup_pairs(&recreated).len(),
        2,
        "the other two are still duplicates: {recreated}"
    );
    let power_again = id_of(&listed_in(&recreated, "imported")[0]);
    let before = import_state(&s, &e.plan);
    let example_dups = dup_pairs(&e.import_example(&s));
    let card_dups = dup_pairs(&s.import_into(&e.plan, &card_file(), &visa));
    assert_eq!(example_dups.len(), 3, "test premise: {example_dups:?}");
    assert_eq!(card_dups.len(), 2, "test premise: {card_dups:?}");
    assert_eq!(
        example_dups[2],
        (json!("202610200001"), json!(power_again)),
        "test premise"
    );
    s.restart();
    // The re-imports above made nothing but the second card import's memory.
    let after = import_state(&s, &e.plan);
    assert_eq!(
        after["transactions"], before["transactions"],
        "transactions after a restart"
    );
    assert_eq!(
        after["example preview"], before["example preview"],
        "the example's preview after a restart"
    );
    assert_matches(
        &after["card preview"]["statements"][0],
        &json!({"account_id": visa, "swap_payee_memo": false, "invert_amounts": false}),
        "the card file's preview after a restart",
    );
    assert_eq!(
        dup_pairs(&e.import_example(&s)),
        example_dups,
        "re-importing the example after a restart"
    );
    assert_eq!(
        dup_pairs(&s.import_into(&e.plan, &card_file(), &visa)),
        card_dups,
        "re-importing the card file after a restart"
    );
}

/// A bank statement without `BANKID`, for account `5555`, with one transaction.
fn no_bank_id_file() -> Vec<u8> {
    let stmt = "<STMTRS><CURDEF>USD<BANKACCTFROM><ACCTID>5555<ACCTTYPE>SAVINGS</BANKACCTFROM>\n\
                <BANKTRANLIST><STMTTRN><DTPOSTED>20261011<TRNAMT>-7.25<FITID>S1<NAME>KIOSK\
                </STMTTRN></BANKTRANLIST></STMTRS>\n";
    sgml(&format!("<OFX>{stmt}</OFX>\n"))
}

#[test]
fn spec_17_15_matches_and_remembered_options_survive_a_restart() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let e = ExamplePlan::new(&s);
    // The example with swap_payee_memo: the Corner Shop transaction is matched.
    let stmt = s.import_with(
        &e.plan,
        &example_file(),
        json!({"account_id": e.checking, "swap_payee_memo": true}),
    );
    assert_eq!(listed_in(&stmt, "matched").len(), 1, "test premise: {stmt}");
    let visa = id_of(&s.add_account(&e.plan, "Visa", "creditCard", 0));
    s.import_with(
        &e.plan,
        &card_file(),
        json!({"account_id": visa, "invert_amounts": true}),
    );
    let savings = id_of(&s.add_account(&e.plan, "Savings", "savings", 0));
    s.import_with(
        &e.plan,
        &no_bank_id_file(),
        json!({"account_id": savings, "swap_payee_memo": true, "invert_amounts": true}),
    );
    let state = |s: &Server| {
        json!({
            "transactions": s.transactions(&e.plan),
            "example": s.preview_first(&e.plan, &example_file()),
            "card": s.preview_first(&e.plan, &card_file()),
            "no bank id": s.preview_first(&e.plan, &no_bank_id_file()),
        })
    };
    let before = state(&s);
    assert_matches(
        &before,
        &json!({
            "example": {"account_id": e.checking, "swap_payee_memo": true, "invert_amounts": false},
            "card": {"account_id": visa, "swap_payee_memo": false, "invert_amounts": true},
            "no bank id": {"bank_id": null, "account_id": savings, "swap_payee_memo": true,
                           "invert_amounts": true},
        }),
        "test premise: the previews before the restart",
    );
    let shop = s.transaction(&e.plan, &e.shop_txn);
    assert_eq!(
        shop["import"]["matched"],
        json!(true),
        "test premise: {shop}"
    );
    s.restart();
    assert_eq!(
        state(&s),
        before,
        "transactions and previews after a restart"
    );
    // The match is still a match: it can be undone.
    let res = s.unmatch(&e.plan, &e.shop_txn);
    assert_status(&res, 200, "unmatch after a restart");
}

#[test]
fn spec_17_15_migrating_to_version_1_drops_the_import_data() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let (e, visa) = build(&s);
    let before = s.everything(&months());
    let txns_before = s.transactions(&e.plan);
    assert!(
        txns_before.iter().any(|t| !t["import"].is_null()),
        "test premise: {txns_before:?}"
    );
    s.kill();
    let file = dir.file("Household.sqlite");
    migrate(&file, "1").assert_succeeded("migrate the plan file to version 1");
    assert_eq!(
        user_version(&file),
        1,
        "the file's version after migrating to 1"
    );
    s.restart();
    assert_same_data(
        &s.everything(&months()),
        &before,
        "everything but import after migrating to version 1",
    );
    let txns = s.transactions(&e.plan);
    assert_eq!(
        txns.len(),
        txns_before.len(),
        "transactions after migrating"
    );
    for (t, was) in txns.iter().zip(&txns_before) {
        assert_eq!(
            t.get("import"),
            Some(&Value::Null),
            "import after migrating: {t}"
        );
        let mut want = was.clone();
        want["import"] = json!(null);
        assert_eq!(t, &want, "a transaction after migrating");
    }
    for file in [example_file(), card_file()] {
        assert_matches(
            &s.preview_first(&e.plan, &file),
            &json!({"account_id": null, "swap_payee_memo": false, "invert_amounts": false}),
            "a preview after migrating",
        );
    }
    // The server upgrades the file again when it starts (15.8).
    assert_eq!(
        user_version(&file),
        LATEST_VERSION,
        "the file's version after starting"
    );
    // A later import treats every bank transaction as new.
    let stmt = e.import_example(&s);
    assert!(
        listed_in(&stmt, "duplicates").is_empty(),
        "the example again: {stmt}"
    );
    assert_eq!(
        listed_in(&stmt, "matched").len() + listed_in(&stmt, "imported").len(),
        3,
        "{stmt}"
    );
    let stmt = s.import_into(&e.plan, &card_file(), &visa);
    assert!(
        listed_in(&stmt, "duplicates").is_empty(),
        "the card file again: {stmt}"
    );
}

#[test]
fn spec_17_15_migrating_down_and_back_up_keeps_everything_else() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let rich = build_rich_plan(&s, "Rich");
    let accounts = s.accounts(&rich);
    let checking = id_of(&accounts[0]);
    s.import_into(&rich, &example_file(), &checking);
    let (e, _) = build(&s);
    let months = rich_months();
    let before = s.everything(&months);
    let rich_txns = s.transactions(&rich);
    s.kill();
    for name in ["Rich.sqlite", "Household.sqlite"] {
        let file = dir.file(name);
        migrate(&file, "1").assert_succeeded(&format!("migrate {name} to 1"));
        migrate(&file, LATEST).assert_succeeded(&format!("migrate {name} back to {LATEST}"));
        assert_eq!(user_version(&file), LATEST_VERSION, "{name}'s version");
        let dumped = dump(&file);
        migrate(&file, LATEST).assert_succeeded(&format!("migrate {name} to its own version"));
        assert_eq!(
            dump(&file),
            dumped,
            "{name} after migrating to its own version"
        );
    }
    s.restart();
    assert_same_data(
        &s.everything(&months),
        &before,
        "after migrating down and up",
    );
    for plan in [&rich, &e.plan] {
        for t in s.transactions(plan) {
            assert!(
                t["import"].is_null(),
                "import after migrating down and up: {t}"
            );
        }
    }
    let mut want: Vec<Value> = rich_txns;
    for t in &mut want {
        t["import"] = json!(null);
    }
    assert_eq!(s.transactions(&rich), want, "Rich's transactions");
}

#[test]
fn spec_15_10_imports_and_unmatches_that_cannot_be_saved_change_nothing() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let e = ExamplePlan::new(&s);
    e.import_example(&s);
    let visa = id_of(&s.add_account(&e.plan, "Visa", "creditCard", 0));
    chmod(dir.path(), 0o555);
    let mut statuses = Vec::new();
    let what = "unmatch with the data directory read-only";
    let before = (import_state(&s, &e.plan), s.plan_snapshot(&e.plan));
    let res = s.unmatch(&e.plan, &e.shop_txn);
    match res.status {
        500 => {
            assert_error(&res, 500, what);
            assert_eq!(
                (import_state(&s, &e.plan), s.plan_snapshot(&e.plan)),
                before,
                "{what}"
            );
        }
        200 => {}
        other => panic!("{what}: status {other}: {}", res.text()),
    }
    statuses.push(res.status);
    let what = "import with the data directory read-only";
    let before = (import_state(&s, &e.plan), s.plan_snapshot(&e.plan));
    let res = s.import(
        &e.plan,
        &card_file(),
        json!([{"account_id": visa, "swap_payee_memo": true}]),
    );
    match res.status {
        500 => {
            assert_error(&res, 500, what);
            assert_eq!(
                (import_state(&s, &e.plan), s.plan_snapshot(&e.plan)),
                before,
                "{what}"
            );
        }
        200 => {}
        other => panic!("{what}: status {other}: {}", res.text()),
    }
    statuses.push(res.status);
    let last = import_state(&s, &e.plan);
    chmod(dir.path(), 0o755);
    eprintln!("statuses with the data directory read-only: {statuses:?}");
    s.restart();
    assert_eq!(
        import_state(&s, &e.plan),
        last,
        "after a restart, what was served before it"
    );
    // Whatever failed can be done now.
    if statuses[0] == 500 {
        assert_status(
            &s.unmatch(&e.plan, &e.shop_txn),
            200,
            "unmatch once it can be saved",
        );
    }
    if statuses[1] == 500 {
        let stmt = s.import_into(&e.plan, &card_file(), &visa);
        assert_eq!(
            listed_in(&stmt, "imported").len(),
            2,
            "import once it can be saved: {stmt}"
        );
    }
}
