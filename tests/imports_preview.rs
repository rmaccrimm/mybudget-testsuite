//! SPEC 17.6 (the preview) and 17.13 (what an import remembers for the next preview).

use mybudget_testsuite::*;

/// What 17.6's preview shows for a statement no import has used.
fn unused() -> Value {
    json!({"account_id": null, "swap_payee_memo": false, "invert_amounts": false})
}

/// What 17.6's preview shows for a statement last imported into `account` with these
/// options.
fn used(account: &str, swap: bool, invert: bool) -> Value {
    json!({"account_id": account, "swap_payee_memo": swap, "invert_amounts": invert})
}

/// The preview's statements, each reduced to the three fields 17.13 remembers.
fn remembered(s: &Server, plan: &str, file: &[u8]) -> Vec<Value> {
    let body = s.preview_ok(plan, file);
    body["statements"]
        .as_array()
        .unwrap_or_else(|| panic!("no statements array: {body}"))
        .iter()
        .map(|st| {
            json!({"account_id": st["account_id"], "swap_payee_memo": st["swap_payee_memo"],
                   "invert_amounts": st["invert_amounts"]})
        })
        .collect()
}

/// A bank statement for account `acct` with `BANKID` `bank` (none if empty) and no
/// transactions.
fn bank_with_id(bank: &str, acct: &str) -> String {
    let stmt = bank_stmt(acct, "");
    if bank.is_empty() {
        stmt.replace("<BANKID>021000021", "")
    } else {
        stmt.replace("<BANKID>021000021", &format!("<BANKID>{bank}"))
    }
}

// ---- 17.6 ----

#[test]
fn spec_17_6_example() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let body = s.preview_ok(&plan, &example_file());
    let want = json!({"statements": [
      {"type": "bank", "bank_id": "021000021", "account_number": "000123456789",
       "account_type": "CHECKING", "currency_code": "USD",
       "start_date": "2026-10-01", "end_date": "2026-10-31",
       "ledger_balance": 4115010, "ledger_balance_date": "2026-10-31",
       "account_id": null, "swap_payee_memo": false, "invert_amounts": false,
       "transactions": [
        {"import_id": "202610050001", "type": "DEBIT", "date": "2026-10-05", "amount": -120000,
         "name": "CORNER SHOP #42", "memo": "POS PURCHASE", "outcome": null},
        {"import_id": "202610150001", "type": "CREDIT", "date": "2026-10-15", "amount": 1800000,
         "name": "ACME PAYROLL", "memo": null, "outcome": null},
        {"import_id": "202610200001", "type": "DEBIT", "date": "2026-10-20", "amount": -64990,
         "name": "CITY POWER & LIGHT", "memo": null, "outcome": null}]}]});
    assert_matches(&body, &want, "17.6's example");
    assert!(
        s.preview(&plan, &example_file()).is_json_content_type(),
        "the preview's Content-Type"
    );
}

#[test]
fn spec_17_6_a_credit_card_statement_has_no_bank_id_or_account_type() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let file = sgml(
        "<OFX><CREDITCARDMSGSRSV1><CCSTMTTRNRS><CCSTMTRS><CURDEF>GBP\
         <CCACCTFROM><BANKID>999<ACCTID>4111 1111<ACCTTYPE>CREDITLINE<ACCTKEY>K</CCACCTFROM>\
         <BANKACCTFROM><BANKID>888<ACCTID>5555<ACCTTYPE>CHECKING</BANKACCTFROM>\
         <BANKTRANLIST><DTSTART>20261001<DTEND>20261031\
         <STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261003<TRNAMT>-12.34<FITID>CC1<NAME>CAFE<MEMO>COFFEE</STMTTRN>\
         </BANKTRANLIST><LEDGERBAL><BALAMT>-500.25<DTASOF>20261031</LEDGERBAL>\
         </CCSTMTRS></CCSTMTTRNRS></CREDITCARDMSGSRSV1></OFX>",
    );
    let body = s.preview_ok(&plan, &file);
    assert_matches(
        &body,
        &json!({"statements": [
            {"type": "credit_card", "bank_id": null, "account_number": "4111 1111",
             "account_type": null, "currency_code": "GBP",
             "start_date": "2026-10-01", "end_date": "2026-10-31",
             "ledger_balance": -500250, "ledger_balance_date": "2026-10-31",
             "account_id": null, "swap_payee_memo": false, "invert_amounts": false,
             "transactions": [{"import_id": "CC1", "type": "DEBIT", "date": "2026-10-03",
                               "amount": -12340, "name": "CAFE", "memo": "COFFEE"}]}]}),
        "a credit card statement",
    );
}

#[test]
fn spec_17_6_values_are_shown_as_the_file_has_them() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let long_name = "N".repeat(150) + &"\u{e9}".repeat(150);
    let long_memo = "m".repeat(400) + " " + &"\u{1F600}".repeat(300);
    let stmt = format!(
        "<STMTRS><CURDEF>eur<BANKACCTFROM><BANKID>00012<ACCTID>00-0123 456<ACCTTYPE>MONEYMRKT</BANKACCTFROM>\
         <BANKTRANLIST>{}</BANKTRANLIST></STMTRS>",
        trn_memo("0007", "20261005", "-5.00", &long_name, &long_memo)
    );
    let file = sgml_utf8(&format!("<OFX>{stmt}</OFX>"));
    let first = s.preview_first(&plan, &file);
    assert_matches(
        &first,
        &json!({"bank_id": "00012", "account_number": "00-0123 456", "account_type": "MONEYMRKT",
                "currency_code": "eur",
                "transactions": [{"import_id": "0007", "name": long_name, "memo": long_memo}]}),
        "values as written, with names and memos whole",
    );
}

#[test]
fn spec_17_6_transactions_are_shown_before_the_import_options() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = id_of(&s.add_account(&plan, "Checking", "checking", 0));
    let want = s.preview_ok(&plan, &example_file());
    s.import_with(
        &plan,
        &example_file(),
        json!({"account_id": checking, "swap_payee_memo": true, "invert_amounts": true}),
    );
    let after = s.preview_ok(&plan, &example_file());
    assert_matches(
        &after["statements"][0],
        &used(&checking, true, true),
        "the options the import used",
    );
    assert_eq!(
        after["statements"][0]["transactions"], want["statements"][0]["transactions"],
        "the transactions after an import that swapped and inverted"
    );
}

#[test]
fn spec_17_6_an_import_into_a_deleted_account_is_forgotten() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let savings = id_of(&s.add_account(&plan, "Savings", "savings", 0));
    let file = ofx1(&[bank_stmt("1234", "")]);
    s.import_with(
        &plan,
        &file,
        json!({"account_id": savings, "swap_payee_memo": true, "invert_amounts": true}),
    );
    assert_eq!(
        remembered(&s, &plan, &file),
        vec![used(&savings, true, true)]
    );
    assert_status(
        &s.delete(&format!("/plans/{plan}/accounts/{savings}")),
        204,
        "DELETE Savings",
    );
    assert_eq!(
        remembered(&s, &plan, &file),
        vec![unused()],
        "after deleting the account"
    );
}

// ---- 17.13 ----

#[test]
fn spec_17_13_an_import_remembers_its_options_under_the_statements_type_bank_and_account() {
    let s = Server::start();
    let b = Budget::new(&s);
    let file = ofx1(&[bank_stmt("1234", ""), card_stmt("1234", "")]);
    s.import_ok(
        &b.plan,
        &file,
        json!([{"account_id": b.checking.id, "swap_payee_memo": true},
               {"account_id": b.visa.id, "invert_amounts": true}]),
    );
    assert_eq!(
        remembered(&s, &b.plan, &file),
        vec![
            used(&b.checking.id, true, false),
            used(&b.visa.id, false, true)
        ],
        "the same file"
    );
    let cases = [
        (
            "the bank statement alone",
            bank_stmt("1234", ""),
            used(&b.checking.id, true, false),
        ),
        (
            "the bank statement with another ACCTTYPE and CURDEF",
            bank_stmt("1234", "")
                .replace("<ACCTTYPE>CHECKING", "<ACCTTYPE>SAVINGS")
                .replace("<CURDEF>USD", "<CURDEF>EUR"),
            used(&b.checking.id, true, false),
        ),
        (
            "the card statement alone",
            card_stmt("1234", ""),
            used(&b.visa.id, false, true),
        ),
        ("another BANKID", bank_with_id("999", "1234"), unused()),
        ("no BANKID", bank_with_id("", "1234"), unused()),
        (
            "another account number",
            bank_with_id("021000021", "12340"),
            unused(),
        ),
        (
            "the card's account number with white space around it",
            card_stmt(" 1234 ", ""),
            used(&b.visa.id, false, true),
        ),
        (
            "a card statement for another account",
            card_stmt("4321", ""),
            unused(),
        ),
    ];
    for (what, stmt, want) in cases {
        assert_eq!(
            remembered(&s, &b.plan, &ofx1(&[stmt])),
            vec![want],
            "{what}"
        );
    }
}

#[test]
fn spec_17_13_a_statement_without_bank_id_is_remembered_as_such() {
    let s = Server::start();
    let b = Budget::new(&s);
    let file = ofx1(&[bank_with_id("", "1234")]);
    s.import_into(&b.plan, &file, &b.savings.id);
    assert_eq!(
        remembered(&s, &b.plan, &file),
        vec![used(&b.savings.id, false, false)]
    );
    assert_eq!(
        remembered(&s, &b.plan, &ofx1(&[bank_with_id("021000021", "1234")])),
        vec![unused()],
        "the same account number with a BANKID"
    );
    // A card statement with the same account number is another statement.
    assert_eq!(
        remembered(&s, &b.plan, &ofx1(&[card_stmt("1234", "")])),
        vec![unused()],
        "a card statement with the same account number"
    );
}

#[test]
fn spec_17_13_a_later_import_replaces_what_was_remembered() {
    let s = Server::start();
    let b = Budget::new(&s);
    let file = ofx1(&[bank_stmt("1234", "")]);
    s.import_with(
        &b.plan,
        &file,
        json!({"account_id": b.checking.id, "swap_payee_memo": true, "invert_amounts": true}),
    );
    s.import_into(&b.plan, &file, &b.savings.id);
    assert_eq!(
        remembered(&s, &b.plan, &file),
        vec![used(&b.savings.id, false, false)],
        "after a second import with the default options"
    );
    s.import_with(
        &b.plan,
        &file,
        json!({"account_id": b.house.id, "swap_payee_memo": false, "invert_amounts": true,
               "not_duplicates": ["x"]}),
    );
    assert_eq!(
        remembered(&s, &b.plan, &file),
        vec![used(&b.house.id, false, true)],
        "after a third import"
    );
}

#[test]
fn spec_17_13_the_last_of_two_statements_with_the_same_key_counts() {
    let s = Server::start();
    let b = Budget::new(&s);
    let file = ofx1(&[bank_stmt("1234", ""), bank_stmt("1234", "")]);
    s.import_ok(
        &b.plan,
        &file,
        json!([{"account_id": b.checking.id, "swap_payee_memo": true},
               {"account_id": b.savings.id, "invert_amounts": true}]),
    );
    assert_eq!(
        remembered(&s, &b.plan, &file),
        vec![
            used(&b.savings.id, false, true),
            used(&b.savings.id, false, true)
        ]
    );
}

#[test]
fn spec_17_13_skipped_statements_and_failed_imports_are_not_remembered() {
    let s = Server::start();
    let b = Budget::new(&s);
    let file = ofx1(&[bank_stmt("1111", ""), bank_stmt("2222", "")]);
    s.import_ok(&b.plan, &file, json!([null, {"account_id": b.checking.id}]));
    assert_eq!(
        remembered(&s, &b.plan, &file),
        vec![unused(), used(&b.checking.id, false, false)],
        "after skipping the first statement"
    );
    // A failed import changes nothing (3.11).
    let res = s.import(
        &b.plan,
        &file,
        json!([{"account_id": b.savings.id, "swap_payee_memo": true},
               {"account_id": "3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37"}]),
    );
    assert_error(&res, 400, "import into a missing account");
    let res = s.import(
        &b.plan,
        &file,
        json!([{"account_id": b.savings.id}, {"account_id": b.house.id, "invert_amounts": "yes"}]),
    );
    assert_error(&res, 400, "import with an invalid option");
    assert_eq!(
        remembered(&s, &b.plan, &file),
        vec![unused(), used(&b.checking.id, false, false)],
        "after the failed imports"
    );
}

#[test]
fn spec_17_13_what_an_import_remembers_belongs_to_its_plan() {
    let s = Server::start();
    let b = Budget::new(&s);
    let file = ofx1(&[bank_stmt("1234", "")]);
    s.import_into(&b.plan, &file, &b.checking.id);
    let other = s.plan_id("Other");
    assert_eq!(
        remembered(&s, &other, &file),
        vec![unused()],
        "another plan"
    );
    assert_eq!(
        remembered(&s, &b.plan, &file),
        vec![used(&b.checking.id, false, false)]
    );
}

#[test]
fn spec_17_13_a_statement_whose_transactions_are_all_duplicates_is_remembered() {
    let s = Server::start();
    let b = Budget::new(&s);
    s.import_into(&b.plan, &example_file(), &b.checking.id);
    let stmt = s.import_with(
        &b.plan,
        &example_file(),
        json!({"account_id": b.checking.id, "swap_payee_memo": true}),
    );
    assert_eq!(
        listed_in(&stmt, "duplicates").len(),
        3,
        "test premise: {stmt}"
    );
    assert_eq!(
        remembered(&s, &b.plan, &example_file()),
        vec![used(&b.checking.id, true, false)]
    );
}
