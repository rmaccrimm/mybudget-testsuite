//! Helpers for importing OFX files (SPEC section 17): base64, OFX files built from parts,
//! and the import endpoints.

use crate::{Response, Server, Value, json};

/// `bytes` in base64 with RFC 4648's standard alphabet and `=` padding (SPEC 17.1).
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (b[0] as usize) << 16 | (b[1] as usize) << 8 | b[2] as usize;
        out.push(ALPHABET[(n >> 18) & 63] as char);
        out.push(ALPHABET[(n >> 12) & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n & 63] as char
        } else {
            '='
        });
    }
    out
}

/// The file in 17.6's example, exactly as the spec shows it (all ASCII, so the same in
/// Windows-1252), with LF line ends, as the example's base64 starts.
pub const EXAMPLE_OFX: &str = "OFXHEADER:100
DATA:OFXSGML
VERSION:102
ENCODING:USASCII
CHARSET:1252

<OFX>
<SIGNONMSGSRSV1><SONRS><STATUS><CODE>0<SEVERITY>INFO</STATUS></SONRS></SIGNONMSGSRSV1>
<BANKMSGSRSV1><STMTTRNRS><TRNUID>1<STMTRS>
<CURDEF>USD
<BANKACCTFROM><BANKID>021000021<ACCTID>000123456789<ACCTTYPE>CHECKING</BANKACCTFROM>
<BANKTRANLIST><DTSTART>20261001<DTEND>20261031
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261005120000.000[-5:EST]<TRNAMT>-120.00
<FITID>202610050001<NAME>CORNER SHOP #42<MEMO>POS PURCHASE</STMTTRN>
<STMTTRN><TRNTYPE>CREDIT<DTPOSTED>20261015<TRNAMT>1800.00<FITID>202610150001
<NAME>ACME PAYROLL</STMTTRN>
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261020<TRNAMT>-64.99<FITID>202610200001
<NAME>CITY POWER & LIGHT</STMTTRN>
</BANKTRANLIST>
<LEDGERBAL><BALAMT>4115.01<DTASOF>20261031</LEDGERBAL>
</STMTRS></STMTTRNRS></BANKMSGSRSV1>
</OFX>
";

/// 17.6's example file as bytes.
pub fn example_file() -> Vec<u8> {
    EXAMPLE_OFX.as_bytes().to_vec()
}

/// OFX 1.x headers for a Windows-1252 file, as banks write them, ending in a blank line.
pub const SGML_HEADER: &str = "OFXHEADER:100\nDATA:OFXSGML\nVERSION:102\nSECURITY:NONE\n\
ENCODING:USASCII\nCHARSET:1252\nCOMPRESSION:NONE\nOLDFILEUID:NONE\nNEWFILEUID:NONE\n\n";

/// OFX 1.x headers for a UTF-8 file.
pub const SGML_UTF8_HEADER: &str = "OFXHEADER:100\nDATA:OFXSGML\nVERSION:102\nSECURITY:NONE\n\
ENCODING:UTF-8\nCHARSET:NONE\nCOMPRESSION:NONE\nOLDFILEUID:NONE\nNEWFILEUID:NONE\n\n";

/// The start of an OFX 2.x file in UTF-8: the XML declaration and the OFX header.
pub const XML_HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\n\
<?OFX OFXHEADER=\"200\" VERSION=\"220\" SECURITY=\"NONE\" OLDFILEUID=\"NONE\" NEWFILEUID=\"NONE\"?>\n";

/// An OFX 1.x file in Windows-1252: `SGML_HEADER` then `body`.
pub fn sgml(body: &str) -> Vec<u8> {
    format!("{SGML_HEADER}{body}").into_bytes()
}

/// An OFX 1.x file in Windows-1252 whose body is given as bytes.
pub fn sgml_bytes(body: &[u8]) -> Vec<u8> {
    let mut out = SGML_HEADER.as_bytes().to_vec();
    out.extend_from_slice(body);
    out
}

/// An OFX 1.x file in UTF-8: `SGML_UTF8_HEADER` then `body`.
pub fn sgml_utf8(body: &str) -> Vec<u8> {
    format!("{SGML_UTF8_HEADER}{body}").into_bytes()
}

/// An OFX 2.x file in UTF-8: `XML_HEADER` then `body`.
pub fn xml(body: &str) -> Vec<u8> {
    format!("{XML_HEADER}{body}").into_bytes()
}

/// A sign-on message set, which 17.4 ignores.
pub const SIGNON: &str = "<SIGNONMSGSRSV1><SONRS><STATUS><CODE>0<SEVERITY>INFO</STATUS>\
<DTSERVER>20261101120000.000[-5:EST]<LANGUAGE>ENG<FI><ORG>BANK<FID>1001</FI></SONRS></SIGNONMSGSRSV1>\n";

/// A bank statement (`STMTRS`) for account `acct`, with `BANKID` 021000021, `ACCTTYPE`
/// CHECKING and `CURDEF` USD, whose `BANKTRANLIST` holds `trns`.
pub fn bank_stmt(acct: &str, trns: &str) -> String {
    format!(
        "<STMTRS>\n<CURDEF>USD\n\
         <BANKACCTFROM><BANKID>021000021<ACCTID>{acct}<ACCTTYPE>CHECKING</BANKACCTFROM>\n\
         <BANKTRANLIST><DTSTART>20261001<DTEND>20261031\n{trns}</BANKTRANLIST>\n\
         <LEDGERBAL><BALAMT>0.00<DTASOF>20261031</LEDGERBAL>\n</STMTRS>\n"
    )
}

/// A credit card statement (`CCSTMTRS`) for account `acct`, with `CURDEF` USD, whose
/// `BANKTRANLIST` holds `trns`.
pub fn card_stmt(acct: &str, trns: &str) -> String {
    format!(
        "<CCSTMTRS>\n<CURDEF>USD\n<CCACCTFROM><ACCTID>{acct}</CCACCTFROM>\n\
         <BANKTRANLIST><DTSTART>20261001<DTEND>20261031\n{trns}</BANKTRANLIST>\n\
         <LEDGERBAL><BALAMT>0.00<DTASOF>20261031</LEDGERBAL>\n</CCSTMTRS>\n"
    )
}

/// The `<OFX>` element: a sign-on, then each of `stmts` (from `bank_stmt` or `card_stmt`)
/// in a message set of its own, as banks write them.
pub fn ofx_body(stmts: &[String]) -> String {
    let mut out = format!("<OFX>\n{SIGNON}");
    for stmt in stmts {
        if stmt.starts_with("<CCSTMTRS>") {
            out += "<CREDITCARDMSGSRSV1><CCSTMTTRNRS><TRNUID>1<STATUS><CODE>0<SEVERITY>INFO</STATUS>\n";
            out += stmt;
            out += "</CCSTMTTRNRS></CREDITCARDMSGSRSV1>\n";
        } else {
            out += "<BANKMSGSRSV1><STMTTRNRS><TRNUID>1<STATUS><CODE>0<SEVERITY>INFO</STATUS>\n";
            out += stmt;
            out += "</STMTTRNRS></BANKMSGSRSV1>\n";
        }
    }
    out += "</OFX>\n";
    out
}

/// An OFX 1.x file in Windows-1252 holding `stmts`.
pub fn ofx1(stmts: &[String]) -> Vec<u8> {
    sgml(&ofx_body(stmts))
}

/// An OFX 1.x file holding one bank statement, for account `1234`, with `trns`.
pub fn bank_file(trns: &str) -> Vec<u8> {
    ofx1(&[bank_stmt("1234", trns)])
}

/// A `STMTTRN` in OFX 1.x style, its `TRNTYPE` OTHER. `date` is `YYYYMMDD`, `amount` as the
/// file writes it; an empty `fitid` or `name` leaves that element out.
pub fn trn(fitid: &str, date: &str, amount: &str, name: &str) -> String {
    trn_memo(fitid, date, amount, name, "")
}

/// Like `trn`, with a `MEMO` unless `memo` is empty.
pub fn trn_memo(fitid: &str, date: &str, amount: &str, name: &str, memo: &str) -> String {
    let mut out = format!("<STMTTRN><TRNTYPE>OTHER<DTPOSTED>{date}<TRNAMT>{amount}");
    if !fitid.is_empty() {
        out += &format!("<FITID>{fitid}");
    }
    if !name.is_empty() {
        out += &format!("<NAME>{name}");
    }
    if !memo.is_empty() {
        out += &format!("<MEMO>{memo}");
    }
    out += "</STMTTRN>\n";
    out
}

/// A `STMTTRN` holding exactly the elements `fields`, in order, in OFX 1.x style.
pub fn stmttrn(fields: &[(&str, &str)]) -> String {
    let mut out = String::from("<STMTTRN>");
    for (name, value) in fields {
        out += &format!("<{name}>{value}");
    }
    out += "</STMTTRN>\n";
    out
}

/// `bytes` as (lossy) text for a failure message, cut short if long.
pub fn shown(bytes: &[u8]) -> String {
    const MAX: usize = 3000;
    if bytes.len() <= MAX {
        format!("{:?}", String::from_utf8_lossy(bytes))
    } else {
        format!(
            "{:?}... ({} bytes in all)",
            String::from_utf8_lossy(&bytes[..MAX]),
            bytes.len()
        )
    }
}

impl Server {
    /// `POST /plans/{plan}/imports/preview` with `file` in base64, whatever the outcome.
    pub fn preview(&self, plan: &str, file: &[u8]) -> Response {
        self.post(
            &format!("/plans/{plan}/imports/preview"),
            &json!({ "file": base64(file) }),
        )
    }

    /// Previews `file`, asserting `200`; returns the body.
    pub fn preview_ok(&self, plan: &str, file: &[u8]) -> Value {
        let res = self.preview(plan, file);
        assert_eq!(
            res.status,
            200,
            "preview of {}: {}",
            shown(file),
            shown(&res.body)
        );
        res.json()
    }

    /// The first statement of `file`'s preview.
    pub fn preview_first(&self, plan: &str, file: &[u8]) -> Value {
        let body = self.preview_ok(plan, file);
        body["statements"][0].clone()
    }

    /// The transactions of the first statement of `file`'s preview.
    pub fn preview_txns(&self, plan: &str, file: &[u8]) -> Vec<Value> {
        let stmt = self.preview_first(plan, file);
        stmt["transactions"]
            .as_array()
            .unwrap_or_else(|| panic!("the statement has no `transactions` array: {stmt}"))
            .clone()
    }

    /// `POST /plans/{plan}/imports` with `file` in base64 and `statements`, whatever the
    /// outcome.
    pub fn import(&self, plan: &str, file: &[u8], statements: Value) -> Response {
        self.post(
            &format!("/plans/{plan}/imports"),
            &json!({ "file": base64(file), "statements": statements }),
        )
    }

    /// Imports `file` with `statements`, asserting `200`; returns the body.
    pub fn import_ok(&self, plan: &str, file: &[u8], statements: Value) -> Value {
        let res = self.import(plan, file, statements.clone());
        assert_eq!(
            res.status,
            200,
            "import with statements {statements} of {}: {}",
            shown(file),
            shown(&res.body)
        );
        res.json()
    }

    /// Imports `file`, which holds one statement, into `account` with no options; returns
    /// the statement's entry in the response.
    pub fn import_into(&self, plan: &str, file: &[u8], account: &str) -> Value {
        self.import_with(plan, file, json!({ "account_id": account }))
    }

    /// Imports `file`, which holds one statement, with the statement entry `entry`;
    /// returns the statement's entry in the response.
    pub fn import_with(&self, plan: &str, file: &[u8], entry: Value) -> Value {
        let body = self.import_ok(plan, file, json!([entry]));
        body["statements"][0].clone()
    }

    /// `POST /plans/{plan}/transactions/{id}/unmatch` with `{}`, whatever the outcome.
    pub fn unmatch(&self, plan: &str, id: &str) -> Response {
        self.post(
            &format!("/plans/{plan}/transactions/{id}/unmatch"),
            &json!({}),
        )
    }
}

/// 17.7's plan: Checking, with a starting balance of 2500.00 on 2026-10-01; a group
/// Everyday holding Groceries; and 8.1's uncleared Corner Shop transaction.
pub struct ExamplePlan {
    pub plan: String,
    pub checking: String,
    pub groceries: String,
    /// 8.1's transaction (`SHOP_TXN_ID`).
    pub shop_txn: String,
    /// Its payee (`CORNER_SHOP_ID`).
    pub corner_shop: String,
}

impl ExamplePlan {
    pub fn new(s: &Server) -> ExamplePlan {
        let plan = s.plan_id("Household");
        let checking = s.create_account(
            &plan,
            &json!({"name": "Checking", "type": "checking", "starting_balance": 2500000,
                    "starting_date": "2026-10-01"}),
        );
        let group = crate::id_of(&s.create_group(&plan, "Everyday"));
        let groceries = crate::id_of(&s.create_category(&plan, &group, "Groceries"));
        let shop = s.create_transaction(
            &plan,
            &json!({"account_id": crate::id_of(&checking), "date": "2026-10-04", "amount": -120000,
                    "payee_name": "Corner Shop", "category_id": groceries, "memo": "weekly shop"}),
        );
        assert_eq!(shop["cleared"], "uncleared", "test premise: {shop}");
        ExamplePlan {
            checking: crate::id_of(&checking),
            groceries,
            shop_txn: crate::id_of(&shop),
            corner_shop: crate::str_field(&shop, "payee_id"),
            plan,
        }
    }

    /// Imports 17.6's file into Checking, asserting `200`; returns the statement's entry.
    pub fn import_example(&self, s: &Server) -> Value {
        s.import_into(&self.plan, &example_file(), &self.checking)
    }
}

/// The id of the payee, not a transfer payee, named exactly `name`.
pub fn payee_named(s: &Server, plan: &str, name: &str) -> String {
    let payees = s.payees(plan);
    let found: Vec<&Value> = payees
        .iter()
        .filter(|p| p["name"] == name && p["transfer_account_id"].is_null())
        .collect();
    assert_eq!(
        found.len(),
        1,
        "payees named {name:?} that aren't transfer payees: {payees:?}"
    );
    crate::id_of(found[0])
}

/// The list `field` of a statement's import result, which must be an array.
pub fn listed_in(stmt: &Value, field: &str) -> Vec<Value> {
    stmt[field]
        .as_array()
        .unwrap_or_else(|| panic!("`{field}` isn't an array: {stmt}"))
        .clone()
}

#[cfg(test)]
mod harness_checks {
    use super::*;

    #[test]
    fn base64_matches_the_specs_example() {
        assert_eq!(
            base64(b"OFXHEADER:100\nDATA:OFXSGML\n"),
            "T0ZYSEVBREVSOjEwMApEQVRBOk9GWFNHTUwK"
        );
        assert!(base64(EXAMPLE_OFX.as_bytes()).starts_with("T0ZYSEVBREVSOjEwMApEQVRBOk9GWFNHTUwK"));
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(&[0xfb, 0xff, 0xbf]), "+/+/");
    }
}
