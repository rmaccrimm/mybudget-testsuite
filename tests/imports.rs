//! SPEC 17.7 (the import), 17.8 (a bank transaction's data), 17.11 (new transactions) and
//! 17.12 (their categories), with 16.4's example, which is the plan after 17.7's import.

use mybudget_testsuite::*;

const RTA: &str = "ready_to_assign";

/// 17.7's response for its example, given the ids of what the import made.
fn example_response(e: &ExamplePlan, payroll: &Value, power: &Value) -> Value {
    json!({"statements": [
      {"account_id": e.checking, "duplicates": [], "before_start": [],
       "matched": [
        {"id": e.shop_txn, "account_id": e.checking, "date": "2026-10-04", "amount": -120000,
         "payee_id": e.corner_shop, "category_id": e.groceries, "memo": "weekly shop",
         "cleared": "cleared", "approved": true, "flag_color": null,
         "transfer_account_id": null, "transfer_transaction_id": null, "subtransactions": [],
         "import": {"id": "202610050001", "date": "2026-10-05", "amount": -120000,
                    "payee_name": "CORNER SHOP #42", "memo": "POS PURCHASE", "matched": true}}],
       "imported": [
        {"id": payroll["id"], "account_id": e.checking, "date": "2026-10-15", "amount": 1800000,
         "payee_id": payroll["payee_id"], "category_id": RTA, "memo": null,
         "cleared": "cleared", "approved": false, "flag_color": null,
         "transfer_account_id": null, "transfer_transaction_id": null, "subtransactions": [],
         "import": {"id": "202610150001", "date": "2026-10-15", "amount": 1800000,
                    "payee_name": "ACME PAYROLL", "memo": null, "matched": false}},
        {"id": power["id"], "account_id": e.checking, "date": "2026-10-20", "amount": -64990,
         "payee_id": power["payee_id"], "category_id": null, "memo": null,
         "cleared": "cleared", "approved": false, "flag_color": null,
         "transfer_account_id": null, "transfer_transaction_id": null, "subtransactions": [],
         "import": {"id": "202610200001", "date": "2026-10-20", "amount": -64990,
                    "payee_name": "CITY POWER & LIGHT", "memo": null, "matched": false}}]}]})
}

#[test]
fn spec_17_7_example() {
    let s = Server::start();
    let e = ExamplePlan::new(&s);
    let res = s.import(
        &e.plan,
        &example_file(),
        json!([{"account_id": e.checking}]),
    );
    assert_status(&res, 200, "17.7's import");
    assert!(res.is_json_content_type(), "the import's Content-Type");
    let body = res.json();
    let imported = listed_in(&body["statements"][0], "imported");
    assert_eq!(imported.len(), 2, "imported: {body}");
    assert_matches(
        &body,
        &example_response(&e, &imported[0], &imported[1]),
        "17.7's example",
    );
    let payroll = id_of(&imported[0]);
    let power = id_of(&imported[1]);
    assert!(
        is_lowercase_v4_uuid(&payroll) && is_lowercase_v4_uuid(&power),
        "ids {payroll} {power}"
    );
    assert_eq!(
        imported[0]["payee_id"],
        json!(payee_named(&s, &e.plan, "ACME PAYROLL")),
        "ACME PAYROLL's payee"
    );
    assert_eq!(
        imported[1]["payee_id"],
        json!(payee_named(&s, &e.plan, "CITY POWER & LIGHT")),
        "CITY POWER & LIGHT's payee"
    );
    // Every transaction in the response is as it now is.
    for txn in listed_in(&body["statements"][0], "matched")
        .iter()
        .chain(&imported)
    {
        assert_eq!(&s.transaction(&e.plan, &id_of(txn)), txn, "GET of {txn}");
    }
    assert_eq!(
        s.account(&e.plan, &e.checking)["balance"],
        4115010,
        "Checking's balance after the import"
    );

    // Importing the same file again skips all three.
    let again = s.import_ok(
        &e.plan,
        &example_file(),
        json!([{"account_id": e.checking}]),
    );
    assert_matches(
        &again,
        &json!({"statements": [{"account_id": e.checking, "matched": [], "imported": [], "before_start": [],
            "duplicates": [
              {"id": "202610050001", "date": "2026-10-05", "amount": -120000,
               "payee_name": "CORNER SHOP #42", "memo": "POS PURCHASE", "transaction_id": e.shop_txn},
              {"id": "202610150001", "date": "2026-10-15", "amount": 1800000,
               "payee_name": "ACME PAYROLL", "memo": null, "transaction_id": payroll},
              {"id": "202610200001", "date": "2026-10-20", "amount": -64990,
               "payee_name": "CITY POWER & LIGHT", "memo": null, "transaction_id": power}]}]}),
        "importing 17.6's file again",
    );
    assert_eq!(
        s.transactions(&e.plan).len(),
        4,
        "transactions after both imports"
    );
    let preview = s.preview_ok(&e.plan, &example_file());
    assert_matches(
        &preview,
        &json!({"statements": [{"account_id": e.checking, "swap_payee_memo": false,
                                "invert_amounts": false}]}),
        "the preview after the imports",
    );
}

#[test]
fn spec_16_4_example_after_17_7s_import() {
    let s = Server::start();
    let e = ExamplePlan::new(&s);
    let stmt = e.import_example(&s);
    let power = &listed_in(&stmt, "imported")[1];
    let list = s.transactions_where(&e.plan, "uncategorized=true");
    assert_matches(
        &Value::Array(list),
        &json!([{"id": power["id"], "account_id": e.checking, "date": "2026-10-20", "amount": -64990,
                 "payee_id": power["payee_id"], "category_id": null, "memo": null,
                 "cleared": "cleared", "approved": false, "flag_color": null,
                 "transfer_account_id": null, "transfer_transaction_id": null, "subtransactions": [],
                 "import": {"id": "202610200001", "date": "2026-10-20", "amount": -64990,
                            "payee_name": "CITY POWER & LIGHT", "memo": null, "matched": false}}]),
        "16.4's example",
    );
}

// ---- 17.7 ----

#[test]
fn spec_17_7_statements_is_required_with_one_entry_per_statement() {
    let s = Server::start();
    let b = Budget::new(&s);
    let path = format!("/plans/{}/imports", b.plan);
    let one = base64(&example_file());
    let two = base64(&ofx1(&[bank_stmt("1", ""), card_stmt("2", "")]));
    let entry = json!({"account_id": b.checking.id});
    let res = s.post(&path, &json!({ "file": one }));
    assert_error(&res, 400, "import without statements");
    for (file, statements) in [
        (&one, json!(null)),
        (&one, json!(entry)),
        (&one, json!("all")),
        (&one, json!(1)),
        (&one, json!([])),
        (&one, json!([entry, entry])),
        (&one, json!([entry, null])),
        (&two, json!([entry])),
        (&two, json!([null])),
        (&two, json!([entry, entry, entry])),
        (&two, json!({"0": entry, "1": entry})),
    ] {
        let res = s.post(&path, &json!({"file": file, "statements": statements}));
        assert_error(&res, 400, &format!("import with statements {statements}"));
    }
    assert!(
        s.transactions(&b.plan).is_empty(),
        "transactions were imported"
    );
}

#[test]
fn spec_17_7_each_entry_is_null_or_an_object_naming_one_of_the_plans_accounts() {
    let s = Server::start();
    let b = Budget::new(&s);
    let other = s.plan_id("Other");
    let elsewhere = id_of(&s.add_account(&other, "Elsewhere", "checking", 0));
    let before = s.plan_snapshot(&b.plan);
    for entry in [
        json!("x"),
        json!(5),
        json!(true),
        json!([]),
        json!([b.checking.id]),
        json!(b.checking.id),
        json!({}),
        json!({"account_id": null}),
        json!({"account_id": 5}),
        json!({"account_id": ""}),
        json!({"account_id": "nope"}),
        json!({"account_id": "3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37"}),
        json!({"account_id": b.checking.id.to_uppercase()}),
        json!({"account_id": elsewhere}),
        json!({"account_id": b.checking.payee}),
        json!({"account_id": b.groceries}),
        json!({"account_id": b.plan}),
        json!({"account_id": RTA}),
    ] {
        let res = s.import(&b.plan, &example_file(), json!([entry]));
        assert_error(&res, 400, &format!("import with entry {entry}"));
    }
    assert_eq!(
        s.plan_snapshot(&b.plan),
        before,
        "the plan after the rejected imports"
    );
    assert!(
        s.transactions(&other).is_empty(),
        "the other plan's transactions"
    );
}

#[test]
fn spec_17_7_options_must_be_booleans_and_not_duplicates_an_array_of_strings() {
    let s = Server::start();
    let b = Budget::new(&s);
    let before = s.plan_snapshot(&b.plan);
    for (field, bad) in [
        ("swap_payee_memo", json!(null)),
        ("swap_payee_memo", json!("true")),
        ("swap_payee_memo", json!(1)),
        ("swap_payee_memo", json!([true])),
        ("invert_amounts", json!(null)),
        ("invert_amounts", json!("false")),
        ("invert_amounts", json!(0)),
        ("invert_amounts", json!({})),
        ("not_duplicates", json!(null)),
        ("not_duplicates", json!("202610050001")),
        ("not_duplicates", json!([202610050001_i64])),
        ("not_duplicates", json!([null])),
        ("not_duplicates", json!(["202610050001", 5])),
        ("not_duplicates", json!([["202610050001"]])),
        ("not_duplicates", json!({"202610050001": true})),
    ] {
        let entry = json!({"account_id": b.checking.id, field: bad});
        let res = s.import(&b.plan, &example_file(), json!([entry]));
        assert_error(&res, 400, &format!("import with {field} {bad}"));
    }
    assert_eq!(
        s.plan_snapshot(&b.plan),
        before,
        "the plan after the rejected imports"
    );
    // Valid values, including ids that aren't in the file.
    let stmt = s.import_with(
        &b.plan,
        &example_file(),
        json!({"account_id": b.checking.id, "swap_payee_memo": false, "invert_amounts": false,
               "not_duplicates": ["202610050001", "not in the file", ""], "unknown": [1, {}]}),
    );
    assert_eq!(listed_in(&stmt, "imported").len(), 3, "imported: {stmt}");
}

#[test]
fn spec_17_7_a_null_entry_skips_its_statement() {
    let s = Server::start();
    let b = Budget::new(&s);
    let file = ofx1(&[
        bank_stmt("1111", &trn("A1", "20261005", "-1.00", "SKIPPED")),
        card_stmt("2222", &trn("B1", "20261006", "-2.00", "TAKEN")),
        bank_stmt("3333", &trn("C1", "20261007", "-3.00", "SKIPPED TOO")),
    ]);
    let body = s.import_ok(
        &b.plan,
        &file,
        json!([null, {"account_id": b.visa.id}, null]),
    );
    let statements = body["statements"].as_array().expect("statements");
    assert_eq!(statements.len(), 3, "{body}");
    assert!(statements[0].is_null() && statements[2].is_null(), "{body}");
    assert_matches(
        &statements[1],
        &json!({"account_id": b.visa.id, "matched": [], "duplicates": [], "before_start": [],
                "imported": [{"account_id": b.visa.id, "amount": -2000, "date": "2026-10-06"}]}),
        "the imported statement",
    );
    let all = s.transactions(&b.plan);
    assert_eq!(all.len(), 1, "transactions: {all:?}");
    let names = names_of(&s.payees(&b.plan));
    assert!(
        !names.iter().any(|n| n.starts_with("SKIPPED")),
        "payees from skipped statements: {names:?}"
    );
}

#[test]
fn spec_17_7_closed_and_tracking_accounts_take_imports() {
    let s = Server::start();
    let b = Budget::new(&s);
    s.patch_ok(
        &b.path(&format!("/accounts/{}", b.savings.id)),
        &json!({"closed": true}),
    );
    let file = bank_file(&trn("F1", "20261005", "12.00", "INTEREST"));
    for (what, account) in [
        ("closed Savings", &b.savings.id),
        ("House", &b.house.id),
        ("Mortgage", &b.mortgage.id),
    ] {
        let stmt = s.import_into(&b.plan, &file, account);
        assert_matches(
            &stmt,
            &json!({"account_id": account, "matched": [], "duplicates": [], "before_start": [],
                    "imported": [{"account_id": account, "amount": 12000, "date": "2026-10-05"}]}),
            &format!("importing into {what}"),
        );
    }
    let savings = s.account(&b.plan, &b.savings.id);
    assert_eq!(savings["closed"], true, "Savings is still closed");
    assert_eq!(savings["balance"], 12000, "Savings' balance");
}

#[test]
fn spec_17_7_statements_are_imported_in_order() {
    let s = Server::start();
    let b = Budget::new(&s);
    // The second statement repeats one of the first's transactions; imported into the
    // same account, it's a duplicate of the transaction the first statement made.
    let file = ofx1(&[
        bank_stmt(
            "1111",
            &(trn("A", "20261005", "-1.00", "ONE") + &trn("B", "20261006", "-2.00", "TWO")),
        ),
        bank_stmt(
            "2222",
            &(trn("B", "20261006", "-2.00", "TWO") + &trn("C", "20261007", "-3.00", "THREE")),
        ),
    ]);
    let body = s.import_ok(
        &b.plan,
        &file,
        json!([{"account_id": b.checking.id}, {"account_id": b.checking.id}]),
    );
    let first = listed_in(&body["statements"][0], "imported");
    assert_matches(
        &Value::Array(first.clone()),
        &json!([{"amount": -1000, "import": {"id": "A"}}, {"amount": -2000, "import": {"id": "B"}}]),
        "the first statement's transactions",
    );
    assert_matches(
        &body["statements"][1],
        &json!({"account_id": b.checking.id, "matched": [], "before_start": [],
                "imported": [{"amount": -3000, "import": {"id": "C"}}],
                "duplicates": [{"id": "B", "date": "2026-10-06", "amount": -2000,
                                "payee_name": "TWO", "memo": null,
                                "transaction_id": first[1]["id"]}]}),
        "the second statement",
    );
    // Into different accounts, nothing is a duplicate.
    let body = s.import_ok(
        &b.plan,
        &file,
        json!([{"account_id": b.savings.id}, {"account_id": b.wallet.id}]),
    );
    for (i, n) in [(0, 2), (1, 2)] {
        assert_eq!(
            listed_in(&body["statements"][i], "imported").len(),
            n,
            "statement {i}: {body}"
        );
    }
}

#[test]
fn spec_17_7_the_response_lists_duplicates_matches_and_new_transactions() {
    let s = Server::start();
    let b = Budget::new(&s);
    s.import_into(
        &b.plan,
        &bank_file(&trn("OLD", "20261001", "-1.00", "OLD")),
        &b.checking.id,
    );
    let hand = s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-10", "amount": -7000, "payee_name": "Hand"}),
    );
    let trns = trn("NEW1", "20261003", "-3.00", "NEW ONE")
        + &trn("OLD", "20261001", "-1.00", "OLD")
        + &trn("M", "20261011", "-7.00", "MATCHED")
        + &trn("NEW2", "20261004", "-4.00", "NEW TWO");
    let stmt = s.import_into(&b.plan, &bank_file(&trns), &b.checking.id);
    assert_matches(
        &stmt,
        &json!({"account_id": b.checking.id,
                "imported": [{"import": {"id": "NEW1"}}, {"import": {"id": "NEW2"}}],
                "matched": [{"id": hand["id"], "import": {"id": "M", "matched": true}}],
                "duplicates": [{"id": "OLD"}], "before_start": []}),
        "the import's result",
    );
}

#[test]
fn spec_17_7_a_failed_import_changes_nothing() {
    let s = Server::start();
    let b = Budget::new(&s);
    let file = ofx1(&[
        bank_stmt("1111", &trn("A", "20261005", "-1.00", "BRAND NEW PAYEE")),
        bank_stmt("2222", &trn("B", "20261006", "-2.00", "ANOTHER NEW PAYEE")),
    ]);
    let before = s.plan_snapshot(&b.plan);
    for second in [
        json!({"account_id": "3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37"}),
        json!({"account_id": b.savings.id, "swap_payee_memo": "no"}),
        json!({"account_id": b.savings.id, "not_duplicates": [1]}),
        json!(7),
    ] {
        let res = s.import(
            &b.plan,
            &file,
            json!([{"account_id": b.checking.id}, second]),
        );
        assert_error(&res, 400, &format!("import whose second entry is {second}"));
        assert_eq!(
            s.plan_snapshot(&b.plan),
            before,
            "after the import with {second}"
        );
    }
    // Nothing from the failed imports counts as imported.
    let body = s.import_ok(
        &b.plan,
        &file,
        json!([{"account_id": b.checking.id}, {"account_id": b.checking.id}]),
    );
    for i in 0..2 {
        assert_eq!(
            listed_in(&body["statements"][i], "imported").len(),
            1,
            "statement {i}: {body}"
        );
    }
}

// ---- 17.8 ----

#[test]
fn spec_17_8_without_fitid_the_import_id_is_the_amount_the_date_and_a_count() {
    let s = Server::start();
    let b = Budget::new(&s);
    let first = trn("", "20261005", "-5.00", "A")
        + &trn("X", "20261005", "-5.00", "B")
        + &trn("", "20261005", "-5.00", "C")
        + &trn("", "20261005", "1.00", "D")
        + &trn("", "20261006", "-5.00", "E")
        + &trn("", "20261005120000[-5:EST]", "-5", "F")
        + &trn("", "20261005", "0.00", "G")
        + &trn("", "20261005", "-0.00", "H")
        + &trn("", "20261007", "+1.5", "I")
        + &trn("", "20261007", "1,5004", "J");
    let second = trn("", "20261005", "-5.00", "K");
    let file = ofx1(&[bank_stmt("1111", &first), bank_stmt("2222", &second)]);
    let want_first = [
        "-5000:2026-10-05:1",
        "X",
        "-5000:2026-10-05:2",
        "1000:2026-10-05:1",
        "-5000:2026-10-06:1",
        "-5000:2026-10-05:3",
        "0:2026-10-05:1",
        "0:2026-10-05:2",
        "1500:2026-10-07:1",
        "1500:2026-10-07:2",
    ];
    let body = s.preview_ok(&b.plan, &file);
    let ids = |list: &Value, field: &str| -> Vec<Value> {
        list.as_array()
            .unwrap_or_else(|| panic!("not an array: {list}"))
            .iter()
            .map(|t| t[field].clone())
            .collect()
    };
    let want: Vec<Value> = want_first.iter().map(|id| json!(id)).collect();
    assert_eq!(
        ids(&body["statements"][0]["transactions"], "import_id"),
        want,
        "the first statement's import ids"
    );
    assert_eq!(
        ids(&body["statements"][1]["transactions"], "import_id"),
        vec![json!("-5000:2026-10-05:1")],
        "the second statement's import ids"
    );
    let body = s.import_ok(
        &b.plan,
        &file,
        json!([{"account_id": b.checking.id}, {"account_id": b.savings.id}]),
    );
    let imported = Value::Array(listed_in(&body["statements"][0], "imported"));
    let got: Vec<Value> = imported
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["import"]["id"].clone())
        .collect();
    assert_eq!(got, want, "the imported transactions' import ids");
    assert_eq!(
        body["statements"][1]["imported"][0]["import"]["id"],
        "-5000:2026-10-05:1"
    );
}

#[test]
fn spec_17_8_invert_amounts_changes_every_amounts_sign_but_not_the_import_id() {
    let s = Server::start();
    let b = Budget::new(&s);
    let file = bank_file(
        &(trn("", "20261005", "-5.00", "SPENT")
            + &trn("B", "20261006", "10.00", "REFUND")
            + &trn("", "20261007", "0", "NOTHING")),
    );
    let stmt = s.import_with(
        &b.plan,
        &file,
        json!({"account_id": b.visa.id, "invert_amounts": true}),
    );
    assert_matches(
        &stmt,
        &json!({"imported": [
            {"amount": 5000, "import": {"id": "-5000:2026-10-05:1", "amount": 5000}},
            {"amount": -10000, "import": {"id": "B", "amount": -10000}},
            {"amount": 0, "import": {"id": "0:2026-10-07:1", "amount": 0}}]}),
        "imported with invert_amounts",
    );
    assert_eq!(
        s.account(&b.plan, &b.visa.id)["balance"],
        -5000,
        "Visa's balance"
    );
    // Inverted again into another account, the ids are the same.
    let stmt = s.import_into(&b.plan, &file, &b.loc.id);
    assert_matches(
        &stmt,
        &json!({"imported": [
            {"amount": -5000, "import": {"id": "-5000:2026-10-05:1", "amount": -5000}},
            {"amount": 10000, "import": {"id": "B"}},
            {"amount": 0, "import": {"id": "0:2026-10-07:1"}}]}),
        "imported without invert_amounts",
    );
}

#[test]
fn spec_17_8_swap_payee_memo_takes_the_payee_from_memo_and_the_memo_from_name() {
    let s = Server::start();
    let b = Budget::new(&s);
    let trns = trn_memo("1", "20261001", "-1.00", "SHOP NAME", "SHOP MEMO")
        + &trn_memo("2", "20261002", "-2.00", "ONLY NAME", "")
        + &trn_memo("3", "20261003", "-3.00", "", "ONLY MEMO")
        + &trn_memo("4", "20261004", "-4.00", "", "")
        + "<STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>5<PAYEE><NAME>PAYEE NAME</PAYEE><MEMO>MEMO FIVE</STMTTRN>\n";
    let stmt = s.import_with(
        &b.plan,
        &bank_file(&trns),
        json!({"account_id": b.checking.id, "swap_payee_memo": true}),
    );
    let want = [
        (json!("SHOP MEMO"), json!("SHOP NAME")),
        (json!(null), json!("ONLY NAME")),
        (json!("ONLY MEMO"), json!(null)),
        (json!(null), json!(null)),
        (json!("MEMO FIVE"), json!("PAYEE NAME")),
    ];
    let imported = listed_in(&stmt, "imported");
    assert_eq!(imported.len(), 5, "{stmt}");
    for (txn, (payee, memo)) in imported.iter().zip(want) {
        let what = format!("{txn}");
        assert_eq!(txn["import"]["payee_name"], payee, "payee_name of {what}");
        assert_eq!(txn["import"]["memo"], memo, "import memo of {what}");
        assert_eq!(txn["memo"], memo, "memo of {what}");
        let payee_id = match payee.as_str() {
            Some(name) => json!(payee_named(&s, &b.plan, name)),
            None => json!(null),
        };
        assert_eq!(txn["payee_id"], payee_id, "payee of {what}");
    }
}

#[test]
fn spec_17_8_payee_name_is_cut_to_200_characters_and_trimmed_again() {
    let s = Server::start();
    let b = Budget::new(&s);
    let cases = [
        ("\u{e9}".repeat(199) + " TAIL", "\u{e9}".repeat(199)),
        ("\u{1F600}".repeat(250), "\u{1F600}".repeat(200)),
        ("a".repeat(200), "a".repeat(200)),
        ("b".repeat(100) + &" ".repeat(120) + "c", "b".repeat(100)),
        (
            "c".repeat(150) + &"\u{3000}".repeat(50) + "d",
            "c".repeat(150),
        ),
    ];
    let trns: String = cases
        .iter()
        .enumerate()
        .map(|(i, (name, _))| trn(&format!("F{i}"), "20261005", &format!("-{i}.00"), name))
        .collect();
    let file = sgml_utf8(&ofx_body(&[bank_stmt("1234", &trns)]));
    let stmt = s.import_into(&b.plan, &file, &b.checking.id);
    let imported = listed_in(&stmt, "imported");
    assert_eq!(imported.len(), cases.len(), "{stmt}");
    for (txn, (written, want)) in imported.iter().zip(&cases) {
        assert_eq!(
            txn["import"]["payee_name"], *want,
            "payee_name for the NAME {written:?}"
        );
        assert_eq!(
            txn["payee_id"],
            json!(payee_named(&s, &b.plan, want)),
            "payee for the NAME {written:?}"
        );
    }
}

#[test]
fn spec_17_8_memo_is_cut_to_500_characters_and_not_trimmed_again() {
    let s = Server::start();
    let b = Budget::new(&s);
    let cases = [
        ("m".repeat(499) + " " + "nnnnn", "m".repeat(499) + " "),
        ("\u{1F600}".repeat(600), "\u{1F600}".repeat(500)),
        ("x".repeat(500), "x".repeat(500)),
        ("y".repeat(300), "y".repeat(300)),
    ];
    let trns: String = cases
        .iter()
        .enumerate()
        .map(|(i, (memo, _))| {
            trn_memo(
                &format!("F{i}"),
                "20261005",
                &format!("-{i}.00"),
                "SHOP",
                memo,
            )
        })
        .collect();
    let file = sgml_utf8(&ofx_body(&[bank_stmt("1234", &trns)]));
    let stmt = s.import_into(&b.plan, &file, &b.checking.id);
    let imported = listed_in(&stmt, "imported");
    assert_eq!(imported.len(), cases.len(), "{stmt}");
    for (txn, (written, want)) in imported.iter().zip(&cases) {
        let what = format!("the MEMO of {} characters", written.chars().count());
        assert_eq!(txn["import"]["memo"], *want, "import memo for {what}");
        assert_eq!(txn["memo"], *want, "memo for {what}");
        assert_eq!(
            s.transaction(&b.plan, &id_of(txn))["memo"],
            *want,
            "GET memo for {what}"
        );
    }
    // Swapped: a long NAME becomes the memo, cut to 500, and a long MEMO the payee, cut to
    // 200.
    let file = sgml_utf8(&ofx_body(&[bank_stmt(
        "5678",
        &trn_memo(
            "S",
            "20261005",
            "-9.00",
            &"n".repeat(520),
            &("p".repeat(199) + "  " + &"q".repeat(10)),
        ),
    )]));
    let stmt = s.import_with(
        &b.plan,
        &file,
        json!({"account_id": b.savings.id, "swap_payee_memo": true}),
    );
    assert_matches(
        &stmt,
        &json!({"imported": [{"memo": "n".repeat(500),
                              "import": {"memo": "n".repeat(500), "payee_name": "p".repeat(199)}}]}),
        "a swapped long NAME and MEMO",
    );
}

// ---- 17.11 ----

#[test]
fn spec_17_11_a_new_transaction_takes_the_bank_transactions_data() {
    let s = Server::start();
    let b = Budget::new(&s);
    let file = bank_file(&trn_memo("F1", "20261003120000", "-12.34", "CAFE", "LATTE"));
    for (what, account) in [
        ("Checking", &b.checking),
        ("Wallet", &b.wallet),
        ("Visa", &b.visa),
        ("Credit Line", &b.loc),
        ("House", &b.house),
        ("Mortgage", &b.mortgage),
        ("Savings", &b.savings),
    ] {
        let stmt = s.import_into(&b.plan, &file, &account.id);
        let imported = listed_in(&stmt, "imported");
        assert_eq!(imported.len(), 1, "{what}: {stmt}");
        let txn = &imported[0];
        assert_matches(
            txn,
            &json!({"account_id": account.id, "date": "2026-10-03", "amount": -12340,
                    "payee_id": payee_named(&s, &b.plan, "CAFE"), "memo": "LATTE",
                    "cleared": "cleared", "approved": false, "flag_color": null,
                    "transfer_account_id": null, "transfer_transaction_id": null,
                    "subtransactions": [],
                    "import": {"id": "F1", "date": "2026-10-03", "amount": -12340,
                               "payee_name": "CAFE", "memo": "LATTE", "matched": false}}),
            &format!("the transaction imported into {what}"),
        );
        assert_eq!(
            &s.transaction(&b.plan, &id_of(txn)),
            txn,
            "GET of the transaction imported into {what}"
        );
        assert_eq!(
            s.balances(&b.plan, &account.id),
            (-12340, -12340, 0),
            "{what}'s balances"
        );
    }
    assert_eq!(
        s.payees(&b.plan).len(),
        8,
        "one CAFE payee beside the 7 transfer payees: {:?}",
        s.payees(&b.plan)
    );
}

#[test]
fn spec_17_11_the_payee_is_found_by_its_exact_name_and_is_never_a_transfer_payee() {
    let s = Server::start();
    let b = Budget::new(&s);
    let shop = id_of(&s.create_payee(&b.plan, "Corner Shop"));
    let before = s.payees(&b.plan).len();
    let trns = trn("1", "20261001", "-1.00", "Corner Shop")
        + &trn("2", "20261002", "-2.00", "corner shop")
        + &trn("3", "20261003", "-3.00", "Transfer : Savings")
        + &trn("4", "20261004", "-4.00", "NEW CO")
        + &trn("5", "20261005", "-5.00", "NEW CO")
        + &trn("6", "20261006", "-6.00", "");
    let stmt = s.import_into(&b.plan, &bank_file(&trns), &b.checking.id);
    let imported = listed_in(&stmt, "imported");
    assert_eq!(imported.len(), 6, "{stmt}");
    assert_eq!(imported[0]["payee_id"], json!(shop), "Corner Shop");
    let lower = payee_named(&s, &b.plan, "corner shop");
    assert_ne!(lower, shop);
    assert_eq!(imported[1]["payee_id"], json!(lower), "corner shop");
    let named_transfer = payee_named(&s, &b.plan, "Transfer : Savings");
    assert_ne!(named_transfer, b.savings.payee, "a transfer payee was used");
    assert_matches(
        &imported[2],
        &json!({"payee_id": named_transfer, "transfer_account_id": null,
                "transfer_transaction_id": null}),
        "the transaction whose NAME is Transfer : Savings",
    );
    assert!(
        s.transactions_where(&b.plan, &format!("account_id={}", b.savings.id))
            .is_empty(),
        "Savings got a transaction"
    );
    let new_co = payee_named(&s, &b.plan, "NEW CO");
    assert_eq!(imported[3]["payee_id"], json!(new_co));
    assert_eq!(imported[4]["payee_id"], json!(new_co));
    assert!(
        imported[5]["payee_id"].is_null(),
        "no NAME: {}",
        imported[5]
    );
    assert_eq!(
        s.payees(&b.plan).len(),
        before + 3,
        "payees: {:?}",
        s.payees(&b.plan)
    );
}

#[test]
fn spec_17_11_transactions_are_created_in_the_files_order() {
    let s = Server::start();
    let b = Budget::new(&s);
    // Some transactions on the same date are already there.
    let early = s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -99000}),
    );
    let names = ["E", "C", "A", "D", "B"];
    let mut trns = trn("LATE", "20261009", "-9.00", "LATE");
    for (i, name) in names.iter().enumerate() {
        trns += &trn(
            &format!("F{i}"),
            "20261005",
            &format!("-{}.00", i + 1),
            name,
        );
    }
    trns += &trn("EARLY", "20261001", "-8.00", "EARLY");
    let stmt = s.import_into(&b.plan, &bank_file(&trns), &b.checking.id);
    let imported = listed_in(&stmt, "imported");
    let order: Vec<Value> = imported.iter().map(|t| t["import"]["id"].clone()).collect();
    assert_eq!(
        order,
        vec![
            json!("LATE"),
            json!("F0"),
            json!("F1"),
            json!("F2"),
            json!("F3"),
            json!("F4"),
            json!("EARLY")
        ],
        "imported, in file order"
    );
    let listed = s.transactions_where(&b.plan, &format!("account_id={}", b.checking.id));
    let mut want = vec![id_of(&imported[6]), id_of(&early)];
    want.extend(imported[1..6].iter().map(id_of));
    want.push(id_of(&imported[0]));
    assert_eq!(ids_of(&listed), want, "8.5's order");
}

// ---- 17.12 ----

/// Imports one transaction of `amount` (as the file writes it) named `name` (none if
/// empty) into `account`; returns it.
fn import_one(
    s: &Server,
    plan: &str,
    account: &str,
    fitid: &str,
    amount: &str,
    name: &str,
) -> Value {
    let stmt = s.import_into(
        plan,
        &bank_file(&trn(fitid, "20261010", amount, name)),
        account,
    );
    let imported = listed_in(&stmt, "imported");
    assert_eq!(imported.len(), 1, "importing {fitid}: {stmt}");
    imported[0].clone()
}

#[test]
fn spec_17_12_in_a_tracking_account_an_imported_transaction_has_no_category() {
    let s = Server::start();
    let b = Budget::new(&s);
    s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-01", "amount": -1000,
                "payee_name": "SHOP", "category_id": b.groceries}),
    );
    // Amounts differ, so that none is a duplicate (17.9) of an earlier one.
    for (i, account) in [&b.house, &b.mortgage].iter().enumerate() {
        for (j, (amount, name)) in [
            ("-5.00", "SHOP"),
            ("5.00", "SHOP"),
            ("6.00", ""),
            ("-6.00", ""),
        ]
        .iter()
        .enumerate()
        {
            let t = import_one(&s, &b.plan, &account.id, &format!("T{i}{j}"), amount, name);
            assert!(t["category_id"].is_null(), "{amount} {name:?}: {t}");
        }
    }
}

#[test]
fn spec_17_12_the_payees_most_recently_created_transaction_with_a_category_decides() {
    let s = Server::start();
    let b = Budget::new(&s);
    let txn = |body: Value| s.create_transaction(&b.plan, &body);
    // Created in this order, whatever their dates.
    let t1 = txn(
        json!({"account_id": b.checking.id, "date": "2026-10-20", "amount": -1000,
                        "payee_name": "SHOP", "category_id": b.groceries}),
    );
    txn(
        json!({"account_id": b.visa.id, "date": "2026-09-01", "amount": -2000,
               "payee_name": "SHOP", "category_id": b.household}),
    );
    // Later ones without a category don't count: uncategorized, a split and a tracking
    // account's transaction.
    txn(
        json!({"account_id": b.wallet.id, "date": "2026-10-25", "amount": -3000, "payee_name": "SHOP"}),
    );
    txn(
        json!({"account_id": b.checking.id, "date": "2026-10-26", "amount": -4000, "payee_name": "SHOP",
               "subtransactions": [{"amount": -1000, "category_id": b.groceries},
                                   {"amount": -3000, "category_id": RTA}]}),
    );
    txn(
        json!({"account_id": b.house.id, "date": "2026-10-27", "amount": -5000, "payee_name": "SHOP"}),
    );
    // Changing an older transaction doesn't make it newer.
    s.patch_transaction_ok(
        &b.plan,
        &id_of(&t1),
        &json!({"date": "2026-12-01", "memo": "changed", "category_id": b.groceries}),
    );
    let t = import_one(&s, &b.plan, &b.checking.id, "A", "-5.00", "SHOP");
    assert_eq!(
        t["category_id"],
        json!(b.household),
        "a spending in Checking: {t}"
    );
    let t = import_one(&s, &b.plan, &b.savings.id, "B", "5.00", "SHOP");
    assert_eq!(
        t["category_id"],
        json!(b.household),
        "an inflow in Savings: {t}"
    );
    let t = import_one(&s, &b.plan, &b.loc.id, "C", "-5.00", "SHOP");
    assert_eq!(
        t["category_id"],
        json!(b.household),
        "a spending in Credit Line: {t}"
    );
}

#[test]
fn spec_17_12_a_category_cleared_or_a_transaction_deleted_no_longer_counts() {
    let s = Server::start();
    let b = Budget::new(&s);
    let txn = |body: Value| s.create_transaction(&b.plan, &body);
    txn(
        json!({"account_id": b.checking.id, "date": "2026-10-01", "amount": -1000,
               "payee_name": "SHOP", "category_id": b.groceries}),
    );
    let t2 = txn(
        json!({"account_id": b.checking.id, "date": "2026-10-02", "amount": -1000,
                        "payee_name": "SHOP", "category_id": b.household}),
    );
    s.patch_transaction_ok(&b.plan, &id_of(&t2), &json!({"category_id": null}));
    let t = import_one(&s, &b.plan, &b.checking.id, "A", "-5.00", "SHOP");
    assert_eq!(
        t["category_id"],
        json!(b.groceries),
        "after clearing the newer one's category"
    );

    let gone = txn(
        json!({"account_id": b.checking.id, "date": "2026-10-01", "amount": -1000,
                          "payee_name": "GONE", "category_id": b.groceries}),
    );
    assert_status(&s.delete_transaction(&b.plan, &id_of(&gone)), 204, "DELETE");
    let t = import_one(&s, &b.plan, &b.checking.id, "B", "-6.00", "GONE");
    assert!(
        t["category_id"].is_null(),
        "after deleting the payee's only transaction: {t}"
    );
}

#[test]
fn spec_17_12_a_renamed_payee_brings_its_transactions() {
    let s = Server::start();
    let b = Budget::new(&s);
    let t = s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-01", "amount": -1000,
                "payee_name": "OLD NAME", "category_id": b.groceries}),
    );
    s.patch_ok(
        &b.path(&format!("/payees/{}", str_field(&t, "payee_id"))),
        &json!({"name": "NEW NAME"}),
    );
    let got = import_one(&s, &b.plan, &b.checking.id, "A", "-5.00", "NEW NAME");
    assert_eq!(got["payee_id"], t["payee_id"]);
    assert_eq!(got["category_id"], json!(b.groceries), "{got}");
    let got = import_one(&s, &b.plan, &b.checking.id, "B", "-6.00", "OLD NAME");
    assert!(got["category_id"].is_null(), "{got}");
}

#[test]
fn spec_17_12_the_copied_category_may_be_ready_to_assign() {
    let s = Server::start();
    let b = Budget::new(&s);
    s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-01", "amount": 5000,
                "payee_name": "REFUNDS", "category_id": RTA}),
    );
    for (i, account) in [&b.visa, &b.checking].iter().enumerate() {
        let t = import_one(
            &s,
            &b.plan,
            &account.id,
            &format!("R{i}"),
            "-5.00",
            "REFUNDS",
        );
        assert_eq!(
            t["category_id"], RTA,
            "a spending copying ready_to_assign: {t}"
        );
    }
}

#[test]
fn spec_17_12_transactions_made_earlier_in_the_same_import_count() {
    let s = Server::start();
    let b = Budget::new(&s);
    let trns = trn("1", "20261001", "100.00", "NEWCO")
        + &trn("2", "20261002", "-20.00", "NEWCO")
        + &trn("3", "20261003", "-1.00", "X")
        + &trn("4", "20261004", "1.00", "X")
        + &trn("5", "20261005", "-3.00", "X");
    let stmt = s.import_into(&b.plan, &bank_file(&trns), &b.checking.id);
    let cats: Vec<Value> = listed_in(&stmt, "imported")
        .iter()
        .map(|t| t["category_id"].clone())
        .collect();
    assert_eq!(
        cats,
        vec![json!(RTA), json!(RTA), json!(null), json!(RTA), json!(RTA)],
        "{stmt}"
    );
}

#[test]
fn spec_17_12_otherwise_only_an_inflow_to_a_cash_account_is_categorized() {
    let s = Server::start();
    let b = Budget::new(&s);
    s.create_payee(&b.plan, "KNOWN");
    // Amounts differ, so that none is a duplicate (17.9) of an earlier one.
    let cases = [
        (&b.checking, "5.00", "", json!(RTA)),
        (&b.savings, "5.01", "", json!(RTA)),
        (&b.wallet, "5.02", "", json!(RTA)),
        (&b.checking, "5.03", "KNOWN", json!(RTA)),
        (&b.checking, "5.04", "NEVER SEEN", json!(RTA)),
        (&b.visa, "5.05", "", json!(null)),
        (&b.loc, "5.06", "CARD CREDIT", json!(null)),
        (&b.checking, "-5.07", "", json!(null)),
        (&b.wallet, "-5.08", "SPENT", json!(null)),
        (&b.checking, "0.00", "", json!(null)),
        (&b.visa, "-5.10", "", json!(null)),
    ];
    for (i, (account, amount, name, want)) in cases.iter().enumerate() {
        let t = import_one(&s, &b.plan, &account.id, &format!("F{i}"), amount, name);
        assert_eq!(
            t["category_id"], *want,
            "case {i}: {amount} named {name:?}: {t}"
        );
    }
    // The amount after invert_amounts decides.
    let stmt = s.import_with(
        &b.plan,
        &bank_file(&(trn("I1", "20261010", "-7.77", "") + &trn("I2", "20261010", "7.78", ""))),
        json!({"account_id": b.checking.id, "invert_amounts": true}),
    );
    assert_matches(
        &stmt,
        &json!({"imported": [{"amount": 7770, "category_id": RTA},
                             {"amount": -7780, "category_id": null}]}),
        "inverted amounts",
    );
}
