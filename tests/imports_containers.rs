//! SPEC 17.3's last rule, as ruled: an element that 17.4 reads others from, such as
//! `BANKACCTFROM`, `LEDGERBAL` or `PAYEE`, is absent when it holds no elements, whatever text
//! it holds; so when it appears more than once, the first that holds elements counts. Any
//! element makes it present, even one 17.3 ignores. Statements and `STMTTRN`s are never
//! absent: an element-less one isn't skipped, it lacks its required elements, so 400.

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

    /// Asserts that both endpoints reject `file` with 400.
    fn rejects(&self, file: &[u8], what: &str) {
        let res = self.s.preview(&self.plan, file);
        assert_error(&res, 400, &format!("preview of {what}"));
        let res = self
            .s
            .import(&self.plan, file, json!([{ "account_id": self.checking }]));
        assert_error(&res, 400, &format!("import of {what}"));
    }

    /// The first statement in the preview.
    fn first(&self, file: &[u8]) -> Value {
        self.s.preview_first(&self.plan, file)
    }

    /// Asserts that both endpoints reject `file`, which holds two statements, with 400,
    /// whichever of them the import skips, and that nothing was imported.
    fn rejects_two(&self, file: &[u8], what: &str) {
        let res = self.s.preview(&self.plan, file);
        assert_error(&res, 400, &format!("preview of {what}"));
        let entry = json!({ "account_id": self.checking });
        for statements in [
            json!([entry, entry]),
            json!([null, entry]),
            json!([entry, null]),
            json!([null, null]),
        ] {
            let res = self.s.import(&self.plan, file, statements.clone());
            assert_error(&res, 400, &format!("import of {what} with {statements}"));
        }
        assert!(
            self.s.transactions(&self.plan).is_empty(),
            "a rejected import of {what} created transactions"
        );
    }
}

/// An OFX 1.x file holding one bank statement whose elements are `inner`.
fn bank(inner: &str) -> Vec<u8> {
    sgml(&format!(
        "<OFX>\n{SIGNON}<BANKMSGSRSV1><STMTTRNRS><TRNUID>1\n<STMTRS>{inner}</STMTRS>\n\
         </STMTTRNRS></BANKMSGSRSV1>\n</OFX>\n"
    ))
}

/// An OFX 1.x file holding one credit card statement whose elements are `inner`.
fn card(inner: &str) -> Vec<u8> {
    sgml(&format!(
        "<OFX>\n{SIGNON}<CREDITCARDMSGSRSV1><CCSTMTTRNRS><TRNUID>1\n<CCSTMTRS>{inner}</CCSTMTRS>\n\
         </CCSTMTTRNRS></CREDITCARDMSGSRSV1>\n</OFX>\n"
    ))
}

/// An OFX 2.x file, every element closed, holding one bank statement whose elements are
/// `inner`.
fn bank_xml(inner: &str) -> Vec<u8> {
    xml(&format!(
        "<OFX><BANKMSGSRSV1><STMTTRNRS><TRNUID>1</TRNUID>\n<STMTRS>{inner}</STMTRS>\n\
         </STMTTRNRS></BANKMSGSRSV1></OFX>\n"
    ))
}

/// A bank account element for account 1234, as banks write it.
const ACCOUNT: &str =
    "<BANKACCTFROM><BANKID>021000021<ACCTID>1234<ACCTTYPE>CHECKING</BANKACCTFROM>\n";

/// A transaction list holding one transaction with `fields` added to a date and amount.
fn list_with(fields: &str) -> String {
    format!(
        "<BANKTRANLIST><STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1{fields}</STMTTRN>\
         </BANKTRANLIST>\n"
    )
}

/// What a container that holds no elements may hold instead, and still be absent.
const TEXT_ONLY: [&str; 7] = [
    "",
    " ",
    "JUNK",
    "4115.01",
    "<!-- <ACCTID>1111 -->",
    "<?X <ACCTID>1111 ?>",
    "&lt;ACCTID&gt;1111",
];

#[test]
fn spec_17_3_an_account_element_holding_only_text_is_absent() {
    let c = Ctx::new();
    for text in TEXT_ONLY {
        let file = bank(&format!(
            "<CURDEF>USD<BANKACCTFROM>{text}</BANKACCTFROM>\n\
             <BANKACCTFROM><BANKID>9<ACCTID>5678<ACCTTYPE>SAVINGS</BANKACCTFROM>\n"
        ));
        assert_matches(
            &c.first(&file),
            &json!({"type": "bank", "bank_id": "9", "account_number": "5678",
                    "account_type": "SAVINGS"}),
            &format!("a BANKACCTFROM holding {text:?}, then a real one"),
        );
        let file = card(&format!(
            "<CURDEF>USD<CCACCTFROM>{text}</CCACCTFROM>\n<CCACCTFROM><ACCTID>CARD-2</CCACCTFROM>\n"
        ));
        assert_matches(
            &c.first(&file),
            &json!({"type": "credit_card", "account_number": "CARD-2"}),
            &format!("a CCACCTFROM holding {text:?}, then a real one"),
        );
    }
    // In OFX 2.x too.
    let file = bank_xml(
        "<CURDEF>USD</CURDEF><BANKACCTFROM>1234</BANKACCTFROM>\
         <BANKACCTFROM><BANKID>9</BANKID><ACCTID>5678</ACCTID><ACCTTYPE>SAVINGS</ACCTTYPE></BANKACCTFROM>",
    );
    assert_matches(
        &c.first(&file),
        &json!({"bank_id": "9", "account_number": "5678", "account_type": "SAVINGS"}),
        "an OFX 2.x BANKACCTFROM holding only text, then a real one",
    );
    // Alone, it leaves the statement without the account number it needs.
    c.rejects(
        &bank("<CURDEF>USD<BANKACCTFROM>1234</BANKACCTFROM>\n"),
        "a statement whose only BANKACCTFROM holds only text",
    );
    c.rejects(
        &bank("<CURDEF>USD<BANKACCTFROM>1234\n"),
        "a statement whose only BANKACCTFROM holds only text and has no end tag",
    );
    c.rejects(
        &card("<CURDEF>USD<CCACCTFROM>CARD-1</CCACCTFROM>\n"),
        "a statement whose only CCACCTFROM holds only text",
    );
}

#[test]
fn spec_17_3_a_ledger_balance_holding_only_text_is_absent() {
    let c = Ctx::new();
    for text in TEXT_ONLY {
        let file = bank(&format!(
            "{ACCOUNT}<LEDGERBAL>{text}</LEDGERBAL>\n\
             <LEDGERBAL><BALAMT>2.00<DTASOF>20261030</LEDGERBAL>\n"
        ));
        assert_matches(
            &c.first(&file),
            &json!({"ledger_balance": 2000, "ledger_balance_date": "2026-10-30"}),
            &format!("a LEDGERBAL holding {text:?}, then a real one"),
        );
    }
    let file = bank_xml(&format!(
        "{ACCOUNT}<LEDGERBAL>9.00</LEDGERBAL>\
         <LEDGERBAL><BALAMT>2.00</BALAMT><DTASOF>20261030</DTASOF></LEDGERBAL>"
    ));
    assert_matches(
        &c.first(&file),
        &json!({"ledger_balance": 2000, "ledger_balance_date": "2026-10-30"}),
        "an OFX 2.x LEDGERBAL holding only text, then a real one",
    );
    // Alone, it gives no balance, and its text isn't read as an amount or a date.
    for (inner, what) in [
        (
            "<LEDGERBAL>4115.01</LEDGERBAL>",
            "a LEDGERBAL holding only an amount",
        ),
        (
            "<LEDGERBAL>NOT AN AMOUNT</LEDGERBAL>",
            "a LEDGERBAL holding only text that isn't an amount",
        ),
        (
            "<LEDGERBAL>4115.01\n",
            "a LEDGERBAL holding only an amount, with no end tag",
        ),
    ] {
        let file = bank(&format!("{ACCOUNT}{inner}"));
        assert_matches(
            &c.first(&file),
            &json!({"account_number": "1234", "ledger_balance": null,
                    "ledger_balance_date": null}),
            what,
        );
    }
}

#[test]
fn spec_17_3_a_transaction_list_holding_only_text_is_absent() {
    let c = Ctx::new();
    for text in TEXT_ONLY {
        let file = bank(&format!(
            "{ACCOUNT}<BANKTRANLIST>{text}</BANKTRANLIST>\n\
             <BANKTRANLIST><DTSTART>20261001<DTEND>20261031\
             <STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1<NAME>SHOP</STMTTRN></BANKTRANLIST>\n"
        ));
        assert_matches(
            &c.first(&file),
            &json!({"start_date": "2026-10-01", "end_date": "2026-10-31",
                    "transactions": [{"import_id": "F1", "date": "2026-10-05", "amount": -5000,
                                      "name": "SHOP"}]}),
            &format!("a BANKTRANLIST holding {text:?}, then a real one"),
        );
    }
    // Alone, the statement has no transactions.
    let file = bank(&format!("{ACCOUNT}<BANKTRANLIST>20261001</BANKTRANLIST>\n"));
    assert_matches(
        &c.first(&file),
        &json!({"start_date": null, "end_date": null, "transactions": []}),
        "a statement whose only BANKTRANLIST holds only text",
    );
}

#[test]
fn spec_17_3_a_payee_holding_only_text_is_absent() {
    let c = Ctx::new();
    let name_of = |file: &[u8]| c.s.preview_txns(&c.plan, file)[0]["name"].clone();
    for text in TEXT_ONLY {
        let file = bank(&format!(
            "{ACCOUNT}{}",
            list_with(&format!(
                "<PAYEE>{text}</PAYEE><PAYEE><NAME>FROM PAYEE</PAYEE>"
            ))
        ));
        assert_eq!(
            name_of(&file),
            "FROM PAYEE",
            "a PAYEE holding {text:?}, then one holding a NAME"
        );
    }
    let file = bank_xml(&format!(
        "{ACCOUNT}<BANKTRANLIST><STMTTRN><DTPOSTED>20261005</DTPOSTED><TRNAMT>-5.00</TRNAMT>\
         <PAYEE>WRONG</PAYEE><PAYEE><NAME>FROM PAYEE</NAME></PAYEE></STMTTRN></BANKTRANLIST>"
    ));
    assert_eq!(
        name_of(&file),
        "FROM PAYEE",
        "an OFX 2.x PAYEE holding only text, then one holding a NAME"
    );
    // Alone, it gives no name: its text isn't a name.
    for (fields, what) in [
        ("<PAYEE>SHOP</PAYEE>", "a PAYEE holding only text"),
        ("<PAYEE>SHOP", "a PAYEE holding only text, with no end tag"),
    ] {
        let file = bank(&format!("{ACCOUNT}{}", list_with(fields)));
        assert_eq!(name_of(&file), Value::Null, "{what}");
    }
}

#[test]
fn spec_17_3_a_container_holding_elements_counts_even_when_they_are_absent() {
    // A container is absent only when it holds no elements. One holding only absent values
    // is there, so it is the first that isn't absent, and it counts.
    let c = Ctx::new();
    let file = bank(&format!(
        "{ACCOUNT}<LEDGERBAL><BALAMT> </BALAMT><DTASOF></DTASOF></LEDGERBAL>\n\
         <LEDGERBAL><BALAMT>2.00<DTASOF>20261030</LEDGERBAL>\n"
    ));
    assert_matches(
        &c.first(&file),
        &json!({"ledger_balance": null, "ledger_balance_date": null}),
        "a LEDGERBAL holding empty values, then a full one",
    );
    let file = bank(&format!(
        "{ACCOUNT}<BANKTRANLIST><DTSTART>20261001</BANKTRANLIST>\n\
         <BANKTRANLIST><DTEND>20261031\
         <STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1</STMTTRN></BANKTRANLIST>\n"
    ));
    assert_matches(
        &c.first(&file),
        &json!({"start_date": "2026-10-01", "end_date": null, "transactions": []}),
        "a BANKTRANLIST holding only a DTSTART, then one holding a transaction",
    );
    let file = bank(&format!(
        "{ACCOUNT}{}",
        list_with("<PAYEE><NAME> </NAME></PAYEE><PAYEE><NAME>SECOND PAYEE</PAYEE>")
    ));
    assert_eq!(
        c.s.preview_txns(&c.plan, &file)[0]["name"],
        Value::Null,
        "a PAYEE holding an empty NAME, then one holding a NAME"
    );
    c.rejects(
        &bank(
            "<CURDEF>USD<BANKACCTFROM><ACCTID> </ACCTID></BANKACCTFROM>\n\
             <BANKACCTFROM><ACCTID>5678</BANKACCTFROM>\n",
        ),
        "a BANKACCTFROM holding an empty ACCTID, then a full one",
    );
}

#[test]
fn spec_17_3_a_container_without_an_end_tag_holds_nothing_so_is_absent() {
    // With no end tag of its own before its parent's, an element holds only the text up to
    // the next `<`: the elements written after it are its parent's, where 17.4 doesn't read
    // them. So the container holds no elements and is absent.
    let c = Ctx::new();
    c.rejects(
        &bank("<CURDEF>USD<BANKACCTFROM><BANKID>021000021<ACCTID>1234<ACCTTYPE>CHECKING\n"),
        "a BANKACCTFROM without an end tag",
    );
    c.rejects(
        &card("<CURDEF>USD<CCACCTFROM><ACCTID>CARD-1\n"),
        "a CCACCTFROM without an end tag",
    );
    let file = bank(&format!(
        "{ACCOUNT}<LEDGERBAL><BALAMT>4115.01<DTASOF>20261031\n"
    ));
    assert_matches(
        &c.first(&file),
        &json!({"account_number": "1234", "ledger_balance": null,
                "ledger_balance_date": null}),
        "a LEDGERBAL without an end tag",
    );
}

/// What an ignored element, the only one a container holds, may look like.
const IGNORED_ONLY: [&str; 6] = [
    "<XFOO>1</XFOO>",
    "<XFOO></XFOO>",
    "<XFOO>",
    "JUNK<XFOO>1</XFOO>JUNK",
    "<XWRAP><XFOO>1</XFOO></XWRAP>",
    "<STATUS><CODE>0<SEVERITY>INFO</STATUS>",
];

#[test]
fn spec_17_3_an_account_element_holding_only_an_ignored_element_counts() {
    // It isn't absent, so it is the one that counts, and it has no ACCTID.
    let c = Ctx::new();
    let real = bank("<CURDEF>USD<BANKACCTFROM><BANKID>9<ACCTID>5678</BANKACCTFROM>\n");
    assert_matches(
        &c.first(&real),
        &json!({"account_number": "5678"}),
        "test premise: a statement with one full BANKACCTFROM",
    );
    let mut inners: Vec<String> = IGNORED_ONLY.iter().map(|s| s.to_string()).collect();
    // A named element out of its place is ignored there too (17.4).
    inners.push("<NAME>SHOP</NAME>".into());
    inners.push("<TRNAMT>-5.00</TRNAMT>".into());
    for inner in &inners {
        c.rejects(
            &bank(&format!(
                "<CURDEF>USD<BANKACCTFROM>{inner}</BANKACCTFROM>\n\
                 <BANKACCTFROM><BANKID>9<ACCTID>5678</BANKACCTFROM>\n"
            )),
            &format!("a BANKACCTFROM holding only {inner:?}, then a full one"),
        );
        c.rejects(
            &card(&format!(
                "<CURDEF>USD<CCACCTFROM>{inner}</CCACCTFROM>\n\
                 <CCACCTFROM><ACCTID>CARD-2</CCACCTFROM>\n"
            )),
            &format!("a CCACCTFROM holding only {inner:?}, then a full one"),
        );
    }
    // An account element holding another account element holds no ACCTID of its own.
    c.rejects(
        &bank(
            "<CURDEF>USD<BANKACCTFROM><BANKACCTFROM><ACCTID>1111</BANKACCTFROM></BANKACCTFROM>\n\
             <BANKACCTFROM><ACCTID>5678</BANKACCTFROM>\n",
        ),
        "a BANKACCTFROM holding only another BANKACCTFROM, then a full one",
    );
    // In OFX 2.x too.
    c.rejects(
        &bank_xml(
            "<CURDEF>USD</CURDEF><BANKACCTFROM><XFOO>1</XFOO></BANKACCTFROM>\
             <BANKACCTFROM><BANKID>9</BANKID><ACCTID>5678</ACCTID></BANKACCTFROM>",
        ),
        "an OFX 2.x BANKACCTFROM holding only an ignored element, then a full one",
    );
}

#[test]
fn spec_17_3_a_ledger_balance_holding_only_an_ignored_element_counts() {
    // 17.3's own example: `<LEDGERBAL><XFOO>1</XFOO></LEDGERBAL>` is a LEDGERBAL with no
    // BALAMT.
    let c = Ctx::new();
    let mut inners: Vec<String> = IGNORED_ONLY.iter().map(|s| s.to_string()).collect();
    inners.push("<ACCTID>1</ACCTID>".into());
    inners.push("<TRNAMT>9.00<DTPOSTED>20261029</TRNAMT>".into());
    inners.push("<LEDGERBAL><BALAMT>9.00<DTASOF>20261029</LEDGERBAL>".into());
    for inner in &inners {
        let file = bank(&format!(
            "{ACCOUNT}<LEDGERBAL>{inner}</LEDGERBAL>\n\
             <LEDGERBAL><BALAMT>2.00<DTASOF>20261030</LEDGERBAL>\n"
        ));
        assert_matches(
            &c.first(&file),
            &json!({"account_number": "1234", "ledger_balance": null,
                    "ledger_balance_date": null}),
            &format!("a LEDGERBAL holding only {inner:?}, then a full one"),
        );
    }
    let file = bank_xml(&format!(
        "{ACCOUNT}<LEDGERBAL><XFOO>1</XFOO></LEDGERBAL>\
         <LEDGERBAL><BALAMT>2.00</BALAMT><DTASOF>20261030</DTASOF></LEDGERBAL>"
    ));
    assert_matches(
        &c.first(&file),
        &json!({"ledger_balance": null, "ledger_balance_date": null}),
        "an OFX 2.x LEDGERBAL holding only an ignored element, then a full one",
    );
}

#[test]
fn spec_17_3_a_transaction_list_holding_only_an_ignored_element_counts() {
    let c = Ctx::new();
    let mut inners: Vec<String> = IGNORED_ONLY.iter().map(|s| s.to_string()).collect();
    inners.push("<BALAMT>1.00</BALAMT>".into());
    inners.push(
        "<XWRAP><STMTTRN><DTPOSTED>20261006<TRNAMT>-6.00<FITID>HIDDEN</STMTTRN></XWRAP>".into(),
    );
    for inner in &inners {
        let file = bank(&format!(
            "{ACCOUNT}<BANKTRANLIST>{inner}</BANKTRANLIST>\n\
             <BANKTRANLIST><DTSTART>20261001<DTEND>20261031\
             <STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1<NAME>SHOP</STMTTRN></BANKTRANLIST>\n"
        ));
        assert_matches(
            &c.first(&file),
            &json!({"start_date": null, "end_date": null, "transactions": []}),
            &format!("a BANKTRANLIST holding only {inner:?}, then a full one"),
        );
    }
    let file = bank_xml(&format!(
        "{ACCOUNT}<BANKTRANLIST><XFOO>1</XFOO></BANKTRANLIST>\
         <BANKTRANLIST><STMTTRN><DTPOSTED>20261005</DTPOSTED><TRNAMT>-5.00</TRNAMT></STMTTRN>\
         </BANKTRANLIST>"
    ));
    assert_matches(
        &c.first(&file),
        &json!({"transactions": []}),
        "an OFX 2.x BANKTRANLIST holding only an ignored element, then a full one",
    );
    // The import reads the same list, so it creates nothing.
    let file = bank(&format!(
        "{ACCOUNT}<BANKTRANLIST><XFOO>1</XFOO></BANKTRANLIST>\n\
         <BANKTRANLIST><STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1</STMTTRN></BANKTRANLIST>\n"
    ));
    let stmt = c.s.import_into(&c.plan, &file, &c.checking);
    assert_matches(
        &stmt,
        &json!({"imported": [], "matched": [], "duplicates": [], "before_start": []}),
        "importing a statement whose first BANKTRANLIST holds only an ignored element",
    );
    assert!(
        c.s.transactions(&c.plan).is_empty(),
        "that import created transactions"
    );
}

#[test]
fn spec_17_3_a_payee_holding_only_an_ignored_element_counts() {
    let c = Ctx::new();
    let name_of = |file: &[u8]| c.s.preview_txns(&c.plan, file)[0]["name"].clone();
    let mut inners: Vec<String> = IGNORED_ONLY.iter().map(|s| s.to_string()).collect();
    // What banks put in a PAYEE besides its NAME, and named elements out of their place.
    inners.push("<ADDR1>1 MAIN ST<CITY>TOWN<POSTALCODE>12345</ADDR1>".into());
    inners.push("<MEMO>WRONG</MEMO>".into());
    inners.push("<PAYEE><NAME>INNER</PAYEE>".into());
    for inner in &inners {
        let file = bank(&format!(
            "{ACCOUNT}{}",
            list_with(&format!(
                "<PAYEE>{inner}</PAYEE><PAYEE><NAME>FROM PAYEE</PAYEE>"
            ))
        ));
        assert_eq!(
            name_of(&file),
            Value::Null,
            "a PAYEE holding only {inner:?}, then one holding a NAME"
        );
    }
    let file = bank_xml(&format!(
        "{ACCOUNT}<BANKTRANLIST><STMTTRN><DTPOSTED>20261005</DTPOSTED><TRNAMT>-5.00</TRNAMT>\
         <PAYEE><ADDR1>1 MAIN ST</ADDR1></PAYEE><PAYEE><NAME>FROM PAYEE</NAME></PAYEE>\
         </STMTTRN></BANKTRANLIST>"
    ));
    assert_eq!(
        name_of(&file),
        Value::Null,
        "an OFX 2.x PAYEE holding only an ADDR1, then one holding a NAME"
    );
}

/// What an element-less statement or `STMTTRN` may hold.
const NO_ELEMENTS: [&str; 5] = [
    "",
    " ",
    "JUNK",
    "<!-- <DTPOSTED>20261005<TRNAMT>-5.00<ACCTID>1234 -->",
    "&lt;DTPOSTED&gt;20261005",
];

#[test]
fn spec_17_3_an_element_less_transaction_is_not_skipped_and_returns_400() {
    let c = Ctx::new();
    let good = "<STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1</STMTTRN>\n";
    assert_eq!(
        c.s.preview_txns(&c.plan, &bank_file(good)).len(),
        1,
        "test premise: a statement with one full STMTTRN"
    );
    for text in NO_ELEMENTS {
        let empty = format!("<STMTTRN>{text}</STMTTRN>\n");
        for (trns, where_) in [
            (empty.clone(), "alone"),
            (format!("{empty}{good}"), "before a full one"),
            (format!("{good}{empty}"), "after a full one"),
        ] {
            c.rejects(
                &bank_file(&trns),
                &format!("a STMTTRN holding {text:?}, {where_}"),
            );
        }
        // In a credit card statement too.
        c.rejects(
            &ofx1(&[card_stmt("CARD-1", &format!("{good}{empty}"))]),
            &format!("a credit card STMTTRN holding {text:?}"),
        );
    }
    // Holding only ignored elements, it lacks DTPOSTED and TRNAMT just the same.
    for inner in IGNORED_ONLY {
        c.rejects(
            &bank_file(&format!("{good}<STMTTRN>{inner}</STMTTRN>\n")),
            &format!("a STMTTRN holding only {inner:?}"),
        );
    }
    c.rejects(
        &bank_xml(&format!(
            "{ACCOUNT}<BANKTRANLIST><STMTTRN></STMTTRN><STMTTRN><DTPOSTED>20261005</DTPOSTED>\
             <TRNAMT>-5.00</TRNAMT></STMTTRN></BANKTRANLIST>"
        )),
        "an OFX 2.x element-less STMTTRN before a full one",
    );
}

#[test]
fn spec_17_3_an_element_less_statement_is_not_skipped_and_returns_400() {
    let c = Ctx::new();
    let full = bank_stmt("1234", &trn("F1", "20261005", "-5.00", "SHOP"));
    let full_card = card_stmt("CARD-1", &trn("C1", "20261006", "-6.00", "CAFE"));
    let body =
        c.s.preview_ok(&c.plan, &ofx1(&[full.clone(), full_card.clone()]));
    assert_eq!(
        body["statements"].as_array().map(Vec::len),
        Some(2),
        "test premise: a file with two full statements: {body}"
    );
    for text in NO_ELEMENTS {
        let empty_bank = format!("<STMTRS>{text}</STMTRS>\n");
        let empty_card = format!("<CCSTMTRS>{text}</CCSTMTRS>\n");
        c.rejects(
            &ofx1(&[empty_bank.clone()]),
            &format!("a file whose only statement is a STMTRS holding {text:?}"),
        );
        c.rejects(
            &ofx1(&[empty_card.clone()]),
            &format!("a file whose only statement is a CCSTMTRS holding {text:?}"),
        );
        for (stmts, what) in [
            (
                [empty_bank.clone(), full.clone()],
                "a STMTRS holding {text}, then a full one",
            ),
            (
                [full.clone(), empty_bank.clone()],
                "a full STMTRS, then one holding {text}",
            ),
            (
                [empty_card.clone(), full_card.clone()],
                "a CCSTMTRS holding {text}, then a full one",
            ),
            (
                [full.clone(), empty_card.clone()],
                "a full STMTRS, then a CCSTMTRS holding {text}",
            ),
        ] {
            c.rejects_two(&ofx1(&stmts), &what.replace("{text}", &format!("{text:?}")));
        }
    }
    // Holding only ignored elements, it lacks its account just the same.
    for inner in IGNORED_ONLY {
        c.rejects_two(
            &ofx1(&[format!("<STMTRS>{inner}</STMTRS>\n"), full.clone()]),
            &format!("a STMTRS holding only {inner:?}, then a full one"),
        );
        c.rejects_two(
            &ofx1(&[format!("<CCSTMTRS>{inner}</CCSTMTRS>\n"), full_card.clone()]),
            &format!("a CCSTMTRS holding only {inner:?}, then a full one"),
        );
    }
    // In OFX 2.x too.
    c.rejects(
        &xml(
            "<OFX><BANKMSGSRSV1><STMTTRNRS><TRNUID>1</TRNUID><STMTRS></STMTRS></STMTTRNRS>\
             </BANKMSGSRSV1></OFX>\n",
        ),
        "an OFX 2.x element-less STMTRS",
    );
}

#[test]
fn spec_17_3_a_statement_without_an_end_tag_holds_nothing_so_returns_400() {
    // With no end tag before its parent's, a statement holds only the text up to the next
    // `<`. The elements written after it are its parent's, where 17.4 doesn't read them, so
    // the statement has no account.
    let c = Ctx::new();
    let bank_open = "<OFX>\n<BANKMSGSRSV1><STMTTRNRS><TRNUID>1\n<STMTRS>\n<CURDEF>USD\n\
                     <BANKACCTFROM><BANKID>021000021<ACCTID>1234<ACCTTYPE>CHECKING</BANKACCTFROM>\n\
                     <BANKTRANLIST><STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1</STMTTRN>\
                     </BANKTRANLIST>\n</STMTTRNRS></BANKMSGSRSV1>\n</OFX>\n";
    assert_matches(
        &c.first(&sgml(
            &bank_open.replace("</STMTTRNRS>", "</STMTRS></STMTTRNRS>"),
        )),
        &json!({"account_number": "1234"}),
        "test premise: the same statement with its end tag",
    );
    c.rejects(&sgml(bank_open), "a STMTRS without an end tag");
    let card_open = "<OFX>\n<CREDITCARDMSGSRSV1><CCSTMTTRNRS><TRNUID>1\n<CCSTMTRS>\n<CURDEF>USD\n\
                     <CCACCTFROM><ACCTID>CARD-1</CCACCTFROM>\n\
                     <BANKTRANLIST><STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1</STMTTRN>\
                     </BANKTRANLIST>\n</CCSTMTTRNRS></CREDITCARDMSGSRSV1>\n</OFX>\n";
    assert_matches(
        &c.first(&sgml(
            &card_open.replace("</CCSTMTTRNRS>", "</CCSTMTRS></CCSTMTTRNRS>"),
        )),
        &json!({"account_number": "CARD-1"}),
        "test premise: the same card statement with its end tag",
    );
    c.rejects(&sgml(card_open), "a CCSTMTRS without an end tag");
}
