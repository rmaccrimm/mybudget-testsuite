//! SPEC 17.3 on files that are valid OFX but stretch a reader: an ignored element nested very
//! deep, and a long run of elements without end tags. 17.3 reads them like any other file,
//! ignoring the elements 17.4 doesn't name with everything inside them. 3.13 lets the server
//! refuse a body it can't reasonably handle, so an error is accepted too; but the server must
//! answer, and keep running and serving afterwards.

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

    /// Sends `body` to `path`. Returns the body of a 200; returns `None` after checking that
    /// any other answer is a 400 or 413 error (3.2, 3.13). Fails if no answer comes, as when
    /// the server dies or takes longer than the harness's request timeout.
    fn send(&self, path: &str, body: &Value, what: &str) -> Option<Value> {
        let res = self
            .s
            .remote()
            .try_request("POST", path, Some(body))
            .unwrap_or_else(|e| panic!("{what}: no response: {e}"));
        match res.status {
            200 => Some(res.json()),
            400 | 413 => {
                assert_error(&res, res.status, what);
                eprintln!("{what}: refused with {}: {}", res.status, res.text());
                None
            }
            other => panic!("{what}: status {other}: {}", res.text()),
        }
    }

    /// Asserts that `file`, whose only statement is `statement()`'s, is either read whole by
    /// both endpoints or refused; and that the server keeps running and serving.
    fn read_or_refused(&mut self, file: &[u8], what: &str) {
        let encoded = base64(file);
        let preview = self.send(
            &format!("/plans/{}/imports/preview", self.plan),
            &json!({ "file": encoded }),
            &format!("preview of {what}"),
        );
        if let Some(body) = preview {
            assert_matches(
                &body,
                &json!({"statements": [{
                    "type": "bank", "account_number": "1234",
                    "transactions": [{"import_id": "F1", "date": "2026-10-05", "amount": -5000,
                                      "name": "SHOP", "memo": null}]}]}),
                &format!("preview of {what}"),
            );
        }
        self.s
            .process
            .assert_running(&format!("after the preview of {what}"));

        let imported = self.send(
            &format!("/plans/{}/imports", self.plan),
            &json!({ "file": encoded, "statements": [{ "account_id": self.checking }]}),
            &format!("import of {what}"),
        );
        self.s
            .process
            .assert_running(&format!("after the import of {what}"));
        let txns = self.s.transactions(&self.plan);
        match imported {
            Some(body) => {
                assert_matches(
                    &body,
                    &json!({"statements": [{
                        "account_id": self.checking, "matched": [], "duplicates": [], "before_start": [],
                        "imported": [{"date": "2026-10-05", "amount": -5000, "memo": null}]}]}),
                    &format!("import of {what}"),
                );
                assert_eq!(txns.len(), 1, "transactions after the import of {what}");
            }
            None => assert!(
                txns.is_empty(),
                "a refused import of {what} created transactions: {txns:?}"
            ),
        }

        // The server still serves, and still reads an ordinary file.
        let health = self
            .s
            .remote()
            .try_request("GET", "/health", None)
            .unwrap_or_else(|e| panic!("GET /health after {what}: no response: {e}"));
        assert_eq!(health.status, 200, "GET /health after {what}");
        let file = bank_file(&trn("F2", "20261006", "-6.00", "KIOSK"));
        let txns = self.s.preview_txns(&self.plan, &file);
        assert_matches(
            &json!(txns),
            &json!([{"import_id": "F2", "amount": -6000, "name": "KIOSK"}]),
            &format!("an ordinary preview after {what}"),
        );
    }
}

/// The statement every file here holds: account 1234, with one transaction.
fn statement() -> String {
    bank_stmt("1234", &trn("F1", "20261005", "-5.00", "SHOP"))
}

/// An OFX 1.x file: the sign-on, then `before` and the statement inside `<OFX>`.
fn file_with(before: &str) -> Vec<u8> {
    sgml(&format!("<OFX>\n{SIGNON}{before}\n{}</OFX>\n", statement()))
}

#[test]
fn spec_17_3_an_ignored_element_nested_very_deep_is_read_past() {
    let mut c = Ctx::new();
    // Each XNEST holds the next one and has its own end tag, so they nest 200,000 deep;
    // 17.4 names none of them, so 17.3 ignores them with everything inside.
    let depth = 200_000;
    let nested = format!(
        "<XNEST>{}x{}</XNEST>",
        "<XNEST>".repeat(depth - 1),
        "</XNEST>".repeat(depth - 1)
    );
    c.read_or_refused(
        &file_with(&nested),
        &format!("a file with an element nested {depth} deep before its statement"),
    );
}

#[test]
fn spec_17_3_an_ignored_element_nested_very_deep_in_a_transaction_is_read_past() {
    let mut c = Ctx::new();
    let depth = 200_000;
    let nested = format!("{}x{}", "<XNEST>".repeat(depth), "</XNEST>".repeat(depth));
    // The same nesting, inside the statement's transaction, after the elements 17.4 reads.
    let stmt = statement().replace("<NAME>SHOP", &format!("<NAME>SHOP\n{nested}"));
    assert!(stmt.contains("</XNEST></STMTTRN>"), "test premise");
    let file = sgml(&format!("<OFX>\n{SIGNON}{stmt}</OFX>\n"));
    c.read_or_refused(
        &file,
        &format!("a file with an element nested {depth} deep in its transaction"),
    );
}

#[test]
fn spec_17_3_a_long_run_of_elements_without_end_tags_is_read_past() {
    let mut c = Ctx::new();
    // OFX 1.x writes values without end tags. Here an ignored XLIST holds 200,000 of them;
    // each holds only the text up to the next `<`, so all are XLIST's.
    let count = 200_000;
    let run = format!("<XLIST>{}</XLIST>", "<XV>1".repeat(count));
    c.read_or_refused(
        &file_with(&run),
        &format!("a file with {count} elements without end tags before its statement"),
    );
}
