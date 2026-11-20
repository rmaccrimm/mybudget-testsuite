//! SPEC 17.3's last rule, as ruled: an element that 17.4 reads others from, such as
//! `BANKACCTFROM`, `LEDGERBAL` or `PAYEE`, is absent when it holds no elements, whatever text
//! it holds; so when it appears more than once, the first that holds elements counts.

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
