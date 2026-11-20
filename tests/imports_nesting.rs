//! SPEC 17.4's ruling on nesting: each element 17.4 lists is read only directly inside the
//! element that holds it, so one nested anywhere else (as a `MEMO` inside a `NAME` is) is
//! ignored; statements are still found anywhere. Files are looked at through the preview.

use mybudget_testsuite::*;

/// A server with a plan holding one empty checking account.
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

    /// Asserts that both endpoints reject `file` with 400, and that nothing was imported.
    fn rejects(&self, file: &[u8], what: &str) {
        let res = self.s.preview(&self.plan, file);
        assert_error(&res, 400, &format!("preview of {what}"));
        let res = self
            .s
            .import(&self.plan, file, json!([{ "account_id": self.checking }]));
        assert_error(&res, 400, &format!("import of {what}"));
        assert!(
            self.s.transactions(&self.plan).is_empty(),
            "the rejected import of {what} created transactions"
        );
    }

    /// The first statement in the preview.
    fn first(&self, file: &[u8]) -> Value {
        self.s.preview_first(&self.plan, file)
    }
}

/// A file whose one statement's one `STMTTRN` holds `DTPOSTED` 20261005 and `TRNAMT` -5.00,
/// then `rest`.
fn one_trn(rest: &str) -> Vec<u8> {
    bank_file(&format!(
        "<STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00{rest}</STMTTRN>\n"
    ))
}

/// The import id 17.8 gives `one_trn`'s transaction when it has no `FITID`.
const NO_FITID: &str = "-5000:2026-10-05:1";

#[test]
fn spec_17_4_a_transaction_element_nested_in_another_is_ignored() {
    let c = Ctx::new();
    let cases = [
        // The ruling's own case: a MEMO inside a NAME that has its end tag.
        (
            "<FITID>F1<NAME>SHOP<MEMO>POS</NAME>",
            "F1",
            "SHOP",
            None,
            None,
        ),
        (
            "<FITID>F1<NAME>SHOP<MEMO>POS</MEMO></NAME>",
            "F1",
            "SHOP",
            None,
            None,
        ),
        (
            "<FITID>F1<NAME>CORNER <MEMO>junk</MEMO>SHOP</NAME>",
            "F1",
            "CORNER SHOP",
            None,
            None,
        ),
        // The nested one comes first, so it would count if it weren't ignored.
        (
            "<FITID>F1<NAME>SHOP<MEMO>INNER</MEMO></NAME><MEMO>OUTER",
            "F1",
            "SHOP",
            Some("OUTER"),
            None,
        ),
        // A NAME inside a MEMO.
        (
            "<FITID>F1<MEMO>POS<NAME>INNER</MEMO>",
            "F1",
            "",
            Some("POS"),
            None,
        ),
        (
            "<FITID>F1<MEMO>POS<NAME>INNER</MEMO><NAME>OUTER",
            "F1",
            "OUTER",
            Some("POS"),
            None,
        ),
        // A MEMO inside PAYEE is no MEMO of the STMTTRN.
        (
            "<FITID>F1<PAYEE><NAME>P<MEMO>PM</PAYEE>",
            "F1",
            "P",
            None,
            None,
        ),
        (
            "<FITID>F1<PAYEE><NAME>P<MEMO>PM</PAYEE><MEMO>OWN",
            "F1",
            "P",
            Some("OWN"),
            None,
        ),
        // TRNTYPE inside NAME or MEMO.
        (
            "<FITID>F1<NAME>SHOP<TRNTYPE>DEBIT</NAME>",
            "F1",
            "SHOP",
            None,
            None,
        ),
        (
            "<FITID>F1<MEMO>M<TRNTYPE>DEBIT</MEMO><TRNTYPE>CREDIT",
            "F1",
            "",
            Some("M"),
            Some("CREDIT"),
        ),
        // FITID inside NAME, MEMO or PAYEE: the transaction has no FITID.
        (
            "<NAME>SHOP<FITID>WRONG</NAME>",
            NO_FITID,
            "SHOP",
            None,
            None,
        ),
        ("<MEMO>M<FITID>WRONG</MEMO>", NO_FITID, "", Some("M"), None),
        (
            "<PAYEE><NAME>P<FITID>WRONG</PAYEE>",
            NO_FITID,
            "P",
            None,
            None,
        ),
        (
            "<NAME>SHOP<FITID>WRONG</NAME><FITID>RIGHT",
            "RIGHT",
            "SHOP",
            None,
            None,
        ),
    ];
    for (rest, import_id, name, memo, kind) in cases {
        let name = if name.is_empty() {
            Value::Null
        } else {
            json!(name)
        };
        let txns = c.s.preview_txns(&c.plan, &one_trn(rest));
        assert_matches(
            &Value::Array(txns),
            &json!([{"import_id": import_id, "type": kind, "date": "2026-10-05",
                     "amount": -5000, "name": name, "memo": memo}]),
            &format!("a STMTTRN ending {rest:?}"),
        );
    }
}

#[test]
fn spec_17_4_a_date_or_amount_nested_in_another_element_is_ignored() {
    let c = Ctx::new();
    // Nested before the STMTTRN's own, with other values: the STMTTRN's own count.
    let file = bank_file(
        "<STMTTRN><NAME>SHOP<DTPOSTED>20261009<TRNAMT>-9.00</NAME>\
         <MEMO>M<DTPOSTED>20261008<TRNAMT>-8.00</MEMO>\
         <PAYEE><NAME>P<DTPOSTED>20261007<TRNAMT>-7.00</PAYEE>\
         <DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1</STMTTRN>\n",
    );
    assert_matches(
        &Value::Array(c.s.preview_txns(&c.plan, &file)),
        &json!([{"import_id": "F1", "date": "2026-10-05", "amount": -5000,
                 "name": "SHOP", "memo": "M"}]),
        "DTPOSTED and TRNAMT nested in NAME, MEMO and PAYEE before the STMTTRN's own",
    );
    // Nested ones that aren't valid don't fail the file, as they aren't read.
    let file = bank_file(
        "<STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1\
         <NAME>SHOP<DTPOSTED>garbage<TRNAMT>1,234.56</NAME></STMTTRN>\n",
    );
    assert_matches(
        &Value::Array(c.s.preview_txns(&c.plan, &file)),
        &json!([{"import_id": "F1", "date": "2026-10-05", "amount": -5000, "name": "SHOP"}]),
        "an invalid DTPOSTED and TRNAMT nested in NAME",
    );
}

#[test]
fn spec_17_4_a_required_element_nested_only_elsewhere_is_absent() {
    let c = Ctx::new();
    let ok = trn("OK", "20261004", "-4.00", "FINE");
    let trns = [
        (
            "DTPOSTED only inside NAME",
            "<STMTTRN><NAME>SHOP<DTPOSTED>20261005</NAME><TRNAMT>-5.00</STMTTRN>\n",
        ),
        (
            "DTPOSTED only inside MEMO",
            "<STMTTRN><TRNAMT>-5.00<MEMO>M<DTPOSTED>20261005</MEMO></STMTTRN>\n",
        ),
        (
            "TRNAMT only inside NAME",
            "<STMTTRN><DTPOSTED>20261005<NAME>SHOP<TRNAMT>-5.00</NAME></STMTTRN>\n",
        ),
        (
            "TRNAMT only inside PAYEE",
            "<STMTTRN><DTPOSTED>20261005<PAYEE><NAME>P<TRNAMT>-5.00</PAYEE></STMTTRN>\n",
        ),
        (
            "TRNAMT only inside DTPOSTED",
            "<STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00</DTPOSTED></STMTTRN>\n",
        ),
    ];
    for (what, t) in trns {
        c.rejects(
            &bank_file(&format!("{ok}{t}")),
            &format!("a STMTTRN with {what}"),
        );
    }
    let tl = format!("<BANKTRANLIST>{ok}</BANKTRANLIST>");
    let stmts = [
        (
            "ACCTID only inside BANKID",
            format!(
                "<STMTRS><BANKACCTFROM><BANKID>1<ACCTID>1234</BANKID></BANKACCTFROM>{tl}</STMTRS>"
            ),
        ),
        (
            "ACCTID only inside ACCTTYPE",
            format!(
                "<STMTRS><BANKACCTFROM><ACCTTYPE>CHECKING<ACCTID>1234</ACCTTYPE></BANKACCTFROM>{tl}</STMTRS>"
            ),
        ),
        (
            "ACCTID only inside BANKTRANLIST",
            format!(
                "<STMTRS><BANKACCTFROM><BANKID>1</BANKACCTFROM><BANKTRANLIST><ACCTID>1234{ok}</BANKTRANLIST></STMTRS>"
            ),
        ),
        (
            "BANKACCTFROM only inside BANKTRANLIST",
            format!(
                "<STMTRS><BANKTRANLIST><BANKACCTFROM><ACCTID>1234</BANKACCTFROM>{ok}</BANKTRANLIST></STMTRS>"
            ),
        ),
        (
            "BANKACCTFROM only inside LEDGERBAL",
            format!(
                "<STMTRS>{tl}<LEDGERBAL><BALAMT>1.00<BANKACCTFROM><ACCTID>1234</BANKACCTFROM></LEDGERBAL></STMTRS>"
            ),
        ),
        (
            "a credit card's CCACCTFROM only inside LEDGERBAL",
            format!(
                "<CCSTMTRS>{tl}<LEDGERBAL><CCACCTFROM><ACCTID>1234</CCACCTFROM></LEDGERBAL></CCSTMTRS>"
            ),
        ),
        (
            "a credit card's ACCTID only inside BANKTRANLIST",
            format!(
                "<CCSTMTRS><CCACCTFROM></CCACCTFROM><BANKTRANLIST><ACCTID>1234{ok}</BANKTRANLIST></CCSTMTRS>"
            ),
        ),
    ];
    for (what, stmt) in stmts {
        c.rejects(
            &sgml(&format!("<OFX>{stmt}</OFX>")),
            &format!("a statement with {what}"),
        );
    }
}

#[test]
fn spec_17_4_statement_elements_nested_elsewhere_are_ignored() {
    let c = Ctx::new();
    // Each misplaced element comes before the one in its place, so it would count if it
    // weren't ignored.
    let stmt = "<STMTRS>\
        <BANKACCTFROM><CURDEF>CAD<BANKID>021000021<ACCTTYPE>CHECKING<ACCTID>WRONG</ACCTTYPE><ACCTID>1234</BANKACCTFROM>\n\
        <BANKID>9<ACCTTYPE>SAVINGS<DTSTART>20260901<DTEND>20260930<BALAMT>9.00<DTASOF>20260930\n\
        <STMTTRN><DTPOSTED>20261001<TRNAMT>-1.00<FITID>OUTSIDE</STMTTRN>\n\
        <LEDGERBAL><CURDEF>EUR<DTSTART>20260801<BANKTRANLIST><STMTTRN><DTPOSTED>20261002<TRNAMT>-2.00<FITID>IN-LEDGER</STMTTRN></BANKTRANLIST>\
        <BALAMT>2.00<DTASOF>20261031</LEDGERBAL>\n\
        <BANKTRANLIST><CURDEF>GBP<BALAMT>8.00<DTASOF>20260831\
        <LEDGERBAL><BALAMT>7.00<DTASOF>20260731</LEDGERBAL>\
        <DTSTART>20261001<DTEND>20261031\n\
        <STMTTRN><CURDEF>JPY<DTSTART>20260701<DTEND>20260731<BALAMT>6.00<ACCTID>X\
        <DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1<NAME>SHOP</STMTTRN>\n\
        </BANKTRANLIST>\n\
        <CURDEF>USD</STMTRS>\n";
    assert_matches(
        &c.first(&sgml(&format!("<OFX>{stmt}</OFX>"))),
        &json!({"type": "bank", "bank_id": "021000021", "account_number": "1234",
                "account_type": "CHECKING", "currency_code": "USD",
                "start_date": "2026-10-01", "end_date": "2026-10-31",
                "ledger_balance": 2000, "ledger_balance_date": "2026-10-31",
                "transactions": [{"import_id": "F1", "date": "2026-10-05", "amount": -5000,
                                  "name": "SHOP", "memo": null}]}),
        "a statement with elements nested where 17.4 doesn't read them",
    );
    // With only misplaced ones, the statement has none of them.
    let stmt = "<STMTRS>\
        <BANKACCTFROM><CURDEF>CAD<ACCTID>1234<DTSTART>20261001<BALAMT>1.00</BANKACCTFROM>\n\
        <BANKID>9<ACCTTYPE>SAVINGS<DTSTART>20260901<DTEND>20260930<BALAMT>9.00<DTASOF>20260930\n\
        <STMTTRN><DTPOSTED>20261001<TRNAMT>-1.00<FITID>OUTSIDE</STMTTRN>\n\
        <LEDGERBAL><CURDEF>EUR<DTSTART>20260801<DTEND>20260831\
        <BANKTRANLIST><STMTTRN><DTPOSTED>20261002<TRNAMT>-2.00<FITID>IN-LEDGER</STMTTRN></BANKTRANLIST></LEDGERBAL>\n\
        <BANKTRANLIST><CURDEF>GBP<BALAMT>8.00<DTASOF>20260831<BANKID>7<ACCTTYPE>MONEYMRKT\
        <XWRAP><STMTTRN><DTPOSTED>20261003<TRNAMT>-3.00<FITID>WRAPPED</STMTTRN></XWRAP>\
        <LEDGERBAL><BALAMT>7.00<DTASOF>20260731</LEDGERBAL></BANKTRANLIST>\n\
        </STMTRS>\n";
    assert_matches(
        &c.first(&sgml(&format!("<OFX>{stmt}</OFX>"))),
        &json!({"type": "bank", "bank_id": null, "account_number": "1234",
                "account_type": null, "currency_code": null,
                "start_date": null, "end_date": null,
                "ledger_balance": null, "ledger_balance_date": null,
                "transactions": []}),
        "a statement whose optional elements are all misplaced",
    );
    // A credit card statement, the same.
    let card = "<CCSTMTRS><CCACCTFROM><CURDEF>CAD<ACCTID>CARD-1</CCACCTFROM>\
        <STMTTRN><DTPOSTED>20261001<TRNAMT>-1.00<FITID>OUTSIDE</STMTTRN>\
        <BANKTRANLIST><DTSTART>20261001<STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1</STMTTRN></BANKTRANLIST>\
        <LEDGERBAL><DTEND>20261031<BALAMT>3.00</LEDGERBAL></CCSTMTRS>";
    assert_matches(
        &c.first(&sgml(&format!("<OFX>{card}</OFX>"))),
        &json!({"type": "credit_card", "account_number": "CARD-1", "currency_code": null,
                "start_date": "2026-10-01", "end_date": null,
                "ledger_balance": 3000, "ledger_balance_date": null,
                "transactions": [{"import_id": "F1", "amount": -5000}]}),
        "a credit card statement with misplaced elements",
    );
}

#[test]
fn spec_17_4_misplaced_dates_and_amounts_in_a_statement_are_not_read() {
    // Invalid values where 17.4 doesn't read them don't fail the file.
    let c = Ctx::new();
    let stmt = "<STMTRS><BANKACCTFROM><ACCTID>1234<DTSTART>garbage<BALAMT>1,234.56</BANKACCTFROM>\
        <DTEND>soon<DTASOF>never<BALAMT>lots\
        <LEDGERBAL><DTSTART>x<BALAMT>4.00</LEDGERBAL>\
        <BANKTRANLIST><DTASOF>x<BALAMT>y\
        <STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1<DTEND>z<BALAMT>w</STMTTRN></BANKTRANLIST></STMTRS>";
    assert_matches(
        &c.first(&sgml(&format!("<OFX>{stmt}</OFX>"))),
        &json!({"account_number": "1234", "start_date": null, "end_date": null,
                "ledger_balance": 4000, "ledger_balance_date": null,
                "transactions": [{"import_id": "F1", "amount": -5000}]}),
        "invalid values nested where 17.4 doesn't read them",
    );
}

#[test]
fn spec_17_4_statements_nested_in_statements_are_found() {
    let c = Ctx::new();
    let t = |id: &str, amount: &str| {
        format!("<STMTTRN><DTPOSTED>20261005<TRNAMT>{amount}<FITID>{id}</STMTTRN>")
    };
    // OUTER holds INNER-1 (inside its BANKTRANLIST) and INNER-2 (directly), which holds
    // INNER-3 inside its LEDGERBAL. Every element has its end tag but the values.
    let body = format!(
        "<OFX>\n\
         <STMTRS><CURDEF>USD<BANKACCTFROM><BANKID>1<ACCTID>OUTER<ACCTTYPE>CHECKING</BANKACCTFROM>\n\
         <BANKTRANLIST><DTSTART>20261001{o1}\n\
         <XWRAP><CCSTMTRS><CURDEF>EUR<CCACCTFROM><ACCTID>INNER-1</CCACCTFROM>\
         <BANKTRANLIST>{i1}</BANKTRANLIST></CCSTMTRS></XWRAP>\n\
         {o2}</BANKTRANLIST>\n\
         <CCSTMTRS><CCACCTFROM><ACCTID>INNER-2</CCACCTFROM>\n\
         <LEDGERBAL><XWRAP><STMTRS><BANKACCTFROM><ACCTID>INNER-3</BANKACCTFROM>\
         <BANKTRANLIST>{i3}</BANKTRANLIST></STMTRS></XWRAP><BALAMT>3.00</LEDGERBAL>\n\
         </CCSTMTRS>\n\
         <LEDGERBAL><BALAMT>1.00<DTASOF>20261031</LEDGERBAL>\n\
         </STMTRS>\n\
         {last}</OFX>\n",
        o1 = t("O1", "-1.00"),
        o2 = t("O2", "-2.00"),
        i1 = t("I1", "-11.00"),
        i3 = t("I3", "-33.00"),
        last = card_stmt("LAST", &t("L1", "-44.00")),
    );
    let file = sgml(&body);
    let txn = |id: &str, amount: i64| json!({"import_id": id, "amount": amount});
    let want = json!({"statements": [
        {"type": "bank", "account_number": "OUTER", "bank_id": "1", "account_type": "CHECKING",
         "currency_code": "USD", "start_date": "2026-10-01",
         "ledger_balance": 1000, "ledger_balance_date": "2026-10-31",
         "transactions": [txn("O1", -1000), txn("O2", -2000)]},
        {"type": "credit_card", "account_number": "INNER-1", "currency_code": "EUR",
         "start_date": null, "ledger_balance": null, "transactions": [txn("I1", -11000)]},
        {"type": "credit_card", "account_number": "INNER-2", "currency_code": null,
         "start_date": null, "ledger_balance": 3000, "ledger_balance_date": null,
         "transactions": []},
        {"type": "bank", "account_number": "INNER-3", "bank_id": null, "account_type": null,
         "currency_code": null, "ledger_balance": null, "transactions": [txn("I3", -33000)]},
        {"type": "credit_card", "account_number": "LAST", "transactions": [txn("L1", -44000)]},
    ]});
    let body = c.s.preview_ok(&c.plan, &file);
    assert_matches(
        &body,
        &want,
        "statements nested in statements, in the order they start",
    );
    assert_eq!(
        body["statements"].as_array().map(Vec::len),
        Some(5),
        "statements found: {body}"
    );
    // The import takes one entry for each of the five.
    let res = c.s.import_ok(
        &c.plan,
        &file,
        json!([null, null, null, {"account_id": c.checking}, null]),
    );
    let stmt = &res["statements"][3];
    let imported = listed_in(stmt, "imported");
    assert_eq!(imported.len(), 1, "imported from INNER-3: {res}");
    assert_eq!(
        imported[0]["amount"], -33000,
        "imported from INNER-3: {res}"
    );
    assert_eq!(
        imported[0]["import"]["id"], "I3",
        "imported from INNER-3: {res}"
    );
}

#[test]
fn spec_17_4_statements_nested_in_statements_are_found_in_ofx_2() {
    let c = Ctx::new();
    let file = xml("<OFX><BANKMSGSRSV1><STMTTRNRS><TRNUID>1</TRNUID>\
         <STMTRS><CURDEF>USD</CURDEF><BANKACCTFROM><ACCTID>OUTER</ACCTID></BANKACCTFROM>\
         <BANKTRANLIST><STMTTRN><DTPOSTED>20261005</DTPOSTED><TRNAMT>-1.00</TRNAMT><FITID>O1</FITID>\
         <NAME>SHOP</NAME><MEMO>M</MEMO>\
         <CCSTMTRS><CCACCTFROM><ACCTID>INNER</ACCTID></CCACCTFROM>\
         <BANKTRANLIST><STMTTRN><DTPOSTED>20261006</DTPOSTED><TRNAMT>-2.00</TRNAMT><FITID>I1</FITID></STMTTRN>\
         </BANKTRANLIST></CCSTMTRS>\
         </STMTTRN></BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>\n");
    let body = c.s.preview_ok(&c.plan, &file);
    assert_matches(
        &body,
        &json!({"statements": [
            {"type": "bank", "account_number": "OUTER", "currency_code": "USD",
             "transactions": [{"import_id": "O1", "amount": -1000, "name": "SHOP", "memo": "M"}]},
            {"type": "credit_card", "account_number": "INNER", "currency_code": null,
             "transactions": [{"import_id": "I1", "date": "2026-10-06", "amount": -2000}]}]}),
        "a credit card statement inside a bank statement's STMTTRN",
    );
    assert_eq!(
        body["statements"].as_array().map(Vec::len),
        Some(2),
        "statements found: {body}"
    );
}

#[test]
fn spec_17_4_a_payee_nested_elsewhere_gives_no_name() {
    let c = Ctx::new();
    let cases = [
        "<FITID>F1<MEMO>M<PAYEE><NAME>P</PAYEE></MEMO>",
        "<FITID>F1<XWRAP><PAYEE><NAME>P</PAYEE></XWRAP><MEMO>M",
    ];
    for rest in cases {
        let txns = c.s.preview_txns(&c.plan, &one_trn(rest));
        assert_matches(
            &Value::Array(txns),
            &json!([{"import_id": "F1", "name": null, "memo": "M"}]),
            &format!("a STMTTRN ending {rest:?}"),
        );
    }
}

#[test]
fn spec_17_3_a_value_holding_only_a_misplaced_named_element_is_absent() {
    // A NAME whose only content is a MEMO (ignored there, 17.4) holds no text directly, so
    // its value is empty: it is absent, and the next NAME counts.
    let c = Ctx::new();
    let cases = [
        (
            "<FITID>F1<NAME><MEMO>INNER</MEMO></NAME><NAME>OUTER",
            "F1",
            json!("OUTER"),
            Value::Null,
        ),
        (
            "<FITID>F1<MEMO> <NAME>INNER</NAME> </MEMO><MEMO>OUTER<NAME>SHOP",
            "F1",
            json!("SHOP"),
            json!("OUTER"),
        ),
        (
            "<FITID><NAME>WRONG</NAME></FITID><FITID>F2<NAME>SHOP",
            "F2",
            json!("SHOP"),
            Value::Null,
        ),
        // Without a NAME of its own, the one in PAYEE.
        (
            "<FITID>F1<NAME><MEMO>INNER</MEMO></NAME><PAYEE><NAME>P</PAYEE>",
            "F1",
            json!("P"),
            Value::Null,
        ),
    ];
    for (rest, import_id, name, memo) in cases {
        let txns = c.s.preview_txns(&c.plan, &one_trn(rest));
        assert_matches(
            &Value::Array(txns),
            &json!([{"import_id": import_id, "name": name, "memo": memo}]),
            &format!("a STMTTRN ending {rest:?}"),
        );
    }
    // A TRNAMT holding only a misplaced DTPOSTED is absent, and the next one counts.
    let file = bank_file(
        "<STMTTRN><TRNAMT><DTPOSTED>20261009</DTPOSTED></TRNAMT><TRNAMT>-5.00<DTPOSTED>20261005<FITID>F1</STMTTRN>\n",
    );
    assert_matches(
        &Value::Array(c.s.preview_txns(&c.plan, &file)),
        &json!([{"import_id": "F1", "date": "2026-10-05", "amount": -5000}]),
        "a TRNAMT holding only a DTPOSTED",
    );
}
