//! SPEC 17.1 to 17.5: the import endpoints' requests, and how they read an OFX file. Most
//! of these look at a file through the preview (17.6), which changes nothing.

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

    /// The preview's body.
    fn preview(&self, file: &[u8]) -> Value {
        self.s.preview_ok(&self.plan, file)
    }

    /// The first statement's transactions in the preview.
    fn txns(&self, file: &[u8]) -> Vec<Value> {
        self.s.preview_txns(&self.plan, file)
    }

    /// The first statement in the preview.
    fn first(&self, file: &[u8]) -> Value {
        self.s.preview_first(&self.plan, file)
    }
}

/// A one-statement file whose one transaction's `NAME` holds the bytes `name`, after the
/// bytes `start` (the headers).
fn with_name(start: &[u8], name: &[u8]) -> Vec<u8> {
    const MARK: &str = "@@NAME@@";
    let body = ofx_body(&[bank_stmt("1234", &trn("F1", "20261005", "-5.00", MARK))]);
    let (a, b) = body.split_once(MARK).unwrap();
    [start, a.as_bytes(), name, b.as_bytes()].concat()
}

/// An OFX 2.x file starting with `decl`, written as XML (every element closed), whose one
/// transaction's `NAME` holds the bytes `name`.
fn xml_with_name(decl: &str, name: &[u8]) -> Vec<u8> {
    let start = format!(
        "{decl}\n<?OFX OFXHEADER=\"200\" VERSION=\"220\" SECURITY=\"NONE\" OLDFILEUID=\"NONE\" NEWFILEUID=\"NONE\"?>\n\
         <OFX><BANKMSGSRSV1><STMTTRNRS><TRNUID>1</TRNUID><STMTRS><CURDEF>USD</CURDEF>\n\
         <BANKACCTFROM><BANKID>021000021</BANKID><ACCTID>1234</ACCTID><ACCTTYPE>CHECKING</ACCTTYPE></BANKACCTFROM>\n\
         <BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT</TRNTYPE><DTPOSTED>20261005</DTPOSTED><TRNAMT>-5.00</TRNAMT>\
         <FITID>F1</FITID><NAME>"
    );
    let end = "</NAME></STMTTRN></BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>\n";
    [start.as_bytes(), name, end.as_bytes()].concat()
}

/// The `name` the preview reads from `file`'s one transaction.
fn name_read(c: &Ctx, file: &[u8]) -> Value {
    c.txns(file)[0]["name"].clone()
}

/// `s` with every element name (the text right after `<` or `</`) passed through `f`.
fn recase(s: &str, f: impl Fn(usize, char) -> char) -> String {
    let mut out = String::new();
    let mut in_name = false;
    for (i, ch) in s.chars().enumerate() {
        if ch == '<' {
            in_name = true;
            out.push(ch);
        } else if in_name && (ch.is_ascii_alphanumeric() || ch == '/' || ch == '.') {
            out.push(f(i, ch));
        } else {
            in_name = false;
            out.push(ch);
        }
    }
    out
}

// ---- 3.4 on the paths section 17 adds ----

#[test]
fn spec_3_4_import_paths_return_404_for_a_missing_plan_or_transaction() {
    let c = Ctx::new();
    let missing = "3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37";
    let file = base64(&example_file());
    for body in [
        json!({"file": file, "statements": [{"account_id": c.checking}]}),
        json!({"file": "not base64!", "statements": "x"}),
        json!({}),
    ] {
        for path in ["imports", "imports/preview"] {
            let res = c.s.post(&format!("/plans/{missing}/{path}"), &body);
            assert_error(
                &res,
                404,
                &format!("POST {path} of a missing plan with {body}"),
            );
        }
    }
    let res = c.s.unmatch(missing, missing);
    assert_error(&res, 404, "unmatch in a missing plan");
    let res = c.s.unmatch(&c.plan, missing);
    assert_error(&res, 404, "unmatch of a missing transaction");
    let res = c.s.request_raw(
        "POST",
        &format!("/plans/{}/transactions/{missing}/unmatch", c.plan),
        "[]",
    );
    assert_error(
        &res,
        404,
        "unmatch of a missing transaction with an invalid body",
    );
    let other = c.s.plan_id("Other");
    let acct = id_of(&c.s.add_account(&other, "Elsewhere", "checking", 0));
    let t = c.s.create_transaction(
        &other,
        &json!({"account_id": acct, "date": "2026-10-04", "amount": -1000}),
    );
    let res = c.s.unmatch(&c.plan, &id_of(&t));
    assert_error(&res, 404, "unmatch of another plan's transaction");
    for path in [
        "imports/other",
        "imports/preview/more",
        "transactions/x/unmatch/more",
    ] {
        let res = c.s.post(&format!("/plans/{}/{path}", c.plan), &json!({}));
        assert_error(&res, 404, &format!("POST {path}"));
    }
}

#[test]
fn spec_3_4_import_paths_return_405_for_other_methods() {
    let c = Ctx::new();
    let t = c.s.create_transaction(
        &c.plan,
        &json!({"account_id": c.checking, "date": "2026-10-04", "amount": -1000}),
    );
    let missing = "3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37";
    let paths = [
        format!("/plans/{}/imports", c.plan),
        format!("/plans/{}/imports/preview", c.plan),
        format!("/plans/{}/transactions/{}/unmatch", c.plan, id_of(&t)),
        format!("/plans/{missing}/imports"),
        format!("/plans/{missing}/imports/preview"),
        format!("/plans/{missing}/transactions/{missing}/unmatch"),
    ];
    for path in &paths {
        for method in ["GET", "PATCH", "PUT", "DELETE"] {
            let body = (method == "PATCH" || method == "PUT").then(|| b"{}".to_vec());
            let res = c.s.request_bytes(method, path, body);
            assert_error(&res, 405, &format!("{method} {path}"));
        }
        let res = c.s.head(path);
        assert_status(&res, 405, &format!("HEAD {path}"));
        assert!(res.body.is_empty(), "HEAD {path} has a body");
    }
}

// ---- 17.1 ----

#[test]
fn spec_17_1_the_preview_changes_nothing() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = id_of(&s.add_account(&plan, "Checking", "checking", 0));
    s.create_transaction(
        &plan,
        &json!({"account_id": checking, "date": "2026-10-04", "amount": -120000, "payee_name": "Corner Shop"}),
    );
    let before = s.plan_snapshot(&plan);
    for _ in 0..2 {
        let body = s.preview_ok(&plan, &example_file());
        assert_matches(
            &body["statements"][0],
            &json!({"account_id": null, "swap_payee_memo": false, "invert_amounts": false}),
            "a preview after only previews",
        );
    }
    assert_eq!(
        s.plan_snapshot(&plan),
        before,
        "the plan after two previews"
    );
    // Nothing the previews read counts as imported.
    let stmt = s.import_into(&plan, &example_file(), &checking);
    assert_eq!(
        listed_in(&stmt, "duplicates"),
        Vec::<Value>::new(),
        "importing after previews: {stmt}"
    );
    assert_eq!(listed_in(&stmt, "matched").len(), 1, "matched: {stmt}");
    assert_eq!(listed_in(&stmt, "imported").len(), 2, "imported: {stmt}");
}

#[test]
fn spec_17_1_file_is_required_and_must_be_a_string() {
    let c = Ctx::new();
    let previews = format!("/plans/{}/imports/preview", c.plan);
    let imports = format!("/plans/{}/imports", c.plan);
    let entry = json!([{ "account_id": c.checking }]);
    let res = c.s.post(&previews, &json!({}));
    assert_error(&res, 400, "preview without file");
    let res = c.s.post(&imports, &json!({ "statements": entry }));
    assert_error(&res, 400, "import without file");
    for bad in [
        json!(null),
        json!(5),
        json!(true),
        json!([]),
        json!({}),
        json!([base64(&example_file())]),
        json!({"data": base64(&example_file())}),
    ] {
        let res = c.s.post(&previews, &json!({ "file": bad }));
        assert_error(&res, 400, &format!("preview with file {bad}"));
        let res =
            c.s.post(&imports, &json!({ "file": bad, "statements": entry }));
        assert_error(&res, 400, &format!("import with file {bad}"));
    }
    for body in ["", "[]", "null", "\"file\"", "{\"file\": "] {
        let res = c.s.request_raw("POST", &previews, body);
        assert_error(&res, 400, &format!("preview with body {body:?}"));
        let res = c.s.request_raw("POST", &imports, body);
        assert_error(&res, 400, &format!("import with body {body:?}"));
    }
    assert!(c.s.transactions(&c.plan).is_empty());
}

/// 17.6's example, with a comment padded so that its base64 holds both `+` and `/`.
fn file_with_plus_and_slash() -> (Vec<u8>, String) {
    let (head, rest) = EXAMPLE_OFX.split_once("<OFX>\n").unwrap();
    for pad in 0..3 {
        // In Windows-1252, inside a comment; 0xFB 0xFF 0xBF is `+/+/` in base64.
        let file = [
            head.as_bytes(),
            b"<OFX>\n<!-- ",
            "x".repeat(pad).as_bytes(),
            &[0xFB, 0xFF, 0xBF].repeat(2),
            b" -->\n",
            rest.as_bytes(),
        ]
        .concat();
        let encoded = base64(&file);
        if encoded.contains('+') && encoded.contains('/') && file.len() % 3 != 0 {
            return (file, encoded);
        }
    }
    panic!("test premise: no padding gave a base64 with both + and /");
}

#[test]
fn spec_17_1_file_must_be_standard_padded_base64_without_white_space() {
    let c = Ctx::new();
    let previews = format!("/plans/{}/imports/preview", c.plan);
    let imports = format!("/plans/{}/imports", c.plan);
    let entry = json!([{ "account_id": c.checking }]);
    let (_, good) = file_with_plus_and_slash();
    assert!(good.ends_with('='), "test premise: padding");
    // The file in standard base64 is fine.
    let res = c.s.post(&previews, &json!({ "file": good }));
    assert_status(&res, 200, "preview with standard base64");

    let mut bad: Vec<(String, String)> = vec![
        (
            "URL-safe alphabet".into(),
            good.replace('+', "-").replace('/', "_"),
        ),
        ("a line break every 76 characters".into(), {
            let chars: Vec<char> = good.chars().collect();
            chars
                .chunks(76)
                .map(|c| c.iter().collect::<String>())
                .collect::<Vec<_>>()
                .join("\r\n")
        }),
        ("a line break at the end".into(), format!("{good}\n")),
        ("a space at the start".into(), format!(" {good}")),
        ("a space in the middle".into(), {
            let (a, b) = good.split_at(40);
            format!("{a} {b}")
        }),
        ("a tab at the end".into(), format!("{good}\t")),
        ("a character outside the alphabet".into(), {
            let (a, b) = good.split_at(40);
            format!("{a}*{}", &b[1..])
        }),
        ("padding in the middle".into(), {
            let (a, b) = good.split_at(40);
            format!("{a}=={b}")
        }),
        ("extra padding".into(), format!("{good}====")),
        ("one character too many".into(), format!("{good}A")),
        (
            "a data URL".into(),
            format!("data:application/x-ofx;base64,{good}"),
        ),
        (
            "one character cut off".into(),
            good[..good.len() - 1].to_owned(),
        ),
    ];
    bad.push(("no padding".into(), good.trim_end_matches('=').to_owned()));
    for (what, text) in bad {
        let res = c.s.post(&previews, &json!({ "file": text }));
        assert_error(&res, 400, &format!("preview with {what}"));
        let res =
            c.s.post(&imports, &json!({ "file": text, "statements": entry }));
        assert_error(&res, 400, &format!("import with {what}"));
    }
    assert!(c.s.transactions(&c.plan).is_empty());
}

#[test]
fn spec_17_1_a_file_that_is_not_ofx_returns_400() {
    let c = Ctx::new();
    let body = ofx_body(&[bank_stmt("1234", &trn("F1", "20261005", "-5.00", "SHOP"))]);
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("an empty file", vec![]),
        ("white space", b" \n\r\n\t".to_vec()),
        ("plain text", b"hello, bank".to_vec()),
        ("JSON", br#"{"transactions": []}"#.to_vec()),
        ("CSV", b"Date,Amount,Name\n2026-10-05,-5.00,SHOP\n".to_vec()),
        (
            "QIF",
            b"!Type:Bank\nD10/05/2026\nT-5.00\nPSHOP\n^\n".to_vec(),
        ),
        ("a PDF header", b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec()),
        (
            "HTML",
            b"<html><body><STMTRS></STMTRS></body></html>".to_vec(),
        ),
        ("an OFX body with no headers", body.clone().into_bytes()),
        (
            "headers whose first isn't OFXHEADER:100",
            format!("DATA:OFXSGML\nOFXHEADER:100\nVERSION:102\n\n{body}").into_bytes(),
        ),
        (
            "OFXHEADER:200 in the 1.x style",
            format!("OFXHEADER:200\nDATA:OFXSGML\nVERSION:102\n\n{body}").into_bytes(),
        ),
        ("headers with no body", SGML_HEADER.as_bytes().to_vec()),
        ("binary bytes", vec![0, 1, 2, 0xff, 0xfe, 0x80]),
        (
            "a gzip header",
            vec![0x1f, 0x8b, 0x08, 0, 0, 0, 0, 0, 0, 0x03],
        ),
        (
            "an XML document that isn't OFX 2.x",
            format!("<?xml version=\"1.0\"?>\n<doc>{}</doc>", "text").into_bytes(),
        ),
    ];
    for (what, file) in files {
        c.rejects(&file, what);
    }
}

#[test]
fn spec_17_1_both_endpoints_take_bodies_up_to_16_mib() {
    let c = Ctx::new();
    // 17.6's example with a comment that brings the request body close to 16 MiB.
    let target = 16 * 1024 * 1024 - 4096;
    let raw_len = (target - 200) / 4 * 3;
    let filler = raw_len - EXAMPLE_OFX.len() - "<!--  -->\n".len();
    let file = EXAMPLE_OFX.replace(
        "<OFX>\n",
        &format!("<OFX>\n<!-- {} -->\n", "x".repeat(filler)),
    );
    let body = json!({ "file": base64(file.as_bytes()) }).to_string();
    assert!(
        body.len() > 16 * 1024 * 1024 - 8192 && body.len() < 16 * 1024 * 1024 - 1024,
        "test premise: the body is {} bytes",
        body.len()
    );
    let want = c.preview(&example_file());
    let res =
        c.s.request_raw("POST", &format!("/plans/{}/imports/preview", c.plan), &body);
    assert_status(&res, 200, "preview with a body just under 16 MiB");
    assert_eq!(res.json(), want, "the big file's preview");
    let res = c.s.import(
        &c.plan,
        file.as_bytes(),
        json!([{ "account_id": c.checking }]),
    );
    assert_status(&res, 200, "import with a body just under 16 MiB");
    assert_eq!(c.s.transactions(&c.plan).len(), 3, "transactions imported");
}

#[test]
fn spec_17_1_a_file_with_many_transactions_over_1_mib_is_read_whole() {
    let c = Ctx::new();
    let mut trns = String::new();
    let n = 12_000;
    for i in 0..n {
        trns += &trn_memo(
            &format!("FITID-{i:06}"),
            &format!("2026{:02}{:02}", 1 + (i / 28) % 12, 1 + i % 28),
            &format!("-{}.{:02}", i / 100, i % 100),
            &format!("PAYEE NUMBER {}", i % 500),
            "A MEMO THAT MAKES THE FILE LONGER",
        );
    }
    let file = bank_file(&trns);
    assert!(
        base64(&file).len() > 1024 * 1024,
        "test premise: the body is over 1 MiB"
    );
    let txns = c.txns(&file);
    assert_eq!(txns.len(), n, "transactions previewed");
    assert_matches(
        &txns[n - 1],
        &json!({"import_id": format!("FITID-{:06}", n - 1), "amount": -((n as i64 - 1) * 10),
                "name": format!("PAYEE NUMBER {}", (n - 1) % 500)}),
        "the last transaction",
    );
    // Fewer transactions, with long memos, make another file over 1 MiB to import.
    let n = 2_000;
    let mut trns = String::new();
    for i in 0..n {
        trns += &trn_memo(
            &format!("FITID-{i:06}"),
            &format!("2026{:02}{:02}", 1 + (i / 28) % 12, 1 + i % 28),
            &format!("-{}.{:02}", i / 100, i % 100 + 1),
            &format!("PAYEE NUMBER {}", i % 500),
            &format!("{i} {}", "M".repeat(600)),
        );
    }
    let file = bank_file(&trns);
    assert!(
        base64(&file).len() > 1024 * 1024,
        "test premise: the body is over 1 MiB"
    );
    let stmt = c.s.import_into(&c.plan, &file, &c.checking);
    assert_eq!(
        listed_in(&stmt, "imported").len(),
        n,
        "transactions imported"
    );
    assert_eq!(
        c.s.transactions(&c.plan).len(),
        n,
        "transactions in the plan"
    );
}

// ---- 17.2 ----

#[test]
fn spec_17_2_a_byte_order_mark_and_white_space_before_the_header_are_skipped() {
    let c = Ctx::new();
    let want = c.preview(&example_file());
    let bom = b"\xEF\xBB\xBF".as_slice();
    for (what, start) in [
        ("a byte order mark", bom.to_vec()),
        ("white space", b" \r\n\n\t  ".to_vec()),
        (
            "a byte order mark then white space",
            [bom, b"\n\n "].concat(),
        ),
    ] {
        let file = [start.as_slice(), EXAMPLE_OFX.as_bytes()].concat();
        assert_eq!(c.preview(&file), want, "17.6's file after {what}");
    }
    // The same for OFX 2.x.
    let xml_file = xml_with_name("<?xml version=\"1.0\" encoding=\"UTF-8\"?>", b"CORNER SHOP");
    let want = c.preview(&xml_file);
    assert_eq!(
        want["statements"][0]["transactions"][0]["name"],
        "CORNER SHOP"
    );
    for start in [bom.to_vec(), b"\r\n  \t".to_vec(), [bom, b"\n"].concat()] {
        let file = [start.as_slice(), &xml_file].concat();
        assert_eq!(
            c.preview(&file),
            want,
            "an OFX 2.x file after {:?}",
            String::from_utf8_lossy(&start)
        );
    }
}

#[test]
fn spec_17_2_ofx_1_headers_may_end_lines_with_crlf() {
    let c = Ctx::new();
    let want = c.preview(&example_file());
    let crlf = EXAMPLE_OFX.replace('\n', "\r\n");
    assert_eq!(c.preview(crlf.as_bytes()), want, "17.6's file with CRLF");
    let utf8 = SGML_UTF8_HEADER.replace('\n', "\r\n");
    assert_eq!(
        name_read(&c, &with_name(utf8.as_bytes(), "Caf\u{e9}".as_bytes())),
        "Caf\u{e9}",
        "ENCODING:UTF-8 on a line ending in CRLF"
    );
}

#[test]
fn spec_17_2_ofx_1_text_is_windows_1252_unless_a_header_is_encoding_utf_8() {
    let c = Ctx::new();
    let header = |lines: &str| format!("OFXHEADER:100\n{lines}\n").into_bytes();
    let w1252 = header("DATA:OFXSGML\nVERSION:102\nENCODING:USASCII\nCHARSET:1252\n");
    let none = header("DATA:OFXSGML\nVERSION:102\n");
    let charset_utf8 = header("DATA:OFXSGML\nVERSION:102\nENCODING:USASCII\nCHARSET:UTF-8\n");
    let charset_8859 = header("DATA:OFXSGML\nVERSION:102\nCHARSET:ISO-8859-1\n");
    let utf8 = header("DATA:OFXSGML\nVERSION:102\nENCODING:UTF-8\nCHARSET:1252\n");
    let utf8_last =
        header("DATA:OFXSGML\nVERSION:102\nCHARSET:NONE\nCOMPRESSION:NONE\nENCODING:UTF-8\n");
    // Windows-1252, whatever CHARSET says.
    for (what, start) in [
        ("ENCODING:USASCII", &w1252),
        ("no ENCODING", &none),
        ("CHARSET:UTF-8", &charset_utf8),
        ("CHARSET:ISO-8859-1", &charset_8859),
    ] {
        for (bytes, want) in [
            (b"Caf\xE9".as_slice(), "Caf\u{e9}"),
            (
                b"\x80 \x93quoted\x94 \x9C\x9F\x8A",
                "\u{20ac} \u{201c}quoted\u{201d} \u{153}\u{178}\u{160}",
            ),
            (b"Caf\xC3\xA9", "Caf\u{c3}\u{a9}"),
            // Windows-1252's 0x85 is an ellipsis, not NEL, so it isn't trimmed.
            (b"Wait\x85", "Wait\u{2026}"),
            // The five bytes Windows-1252 leaves undefined.
            (
                b"A\x81B\x8DC\x8FD\x90E\x9DF",
                "A\u{81}B\u{8d}C\u{8f}D\u{90}E\u{9d}F",
            ),
            // 0xA0 is a no-break space, which is white space.
            (b"\xA0Spaced\xA0", "Spaced"),
        ] {
            assert_eq!(
                name_read(&c, &with_name(start, bytes)),
                want,
                "{what}: the bytes {bytes:?}"
            );
        }
    }
    // UTF-8 when a header says so.
    for (what, start) in [
        ("ENCODING:UTF-8", &utf8),
        ("ENCODING:UTF-8 last", &utf8_last),
    ] {
        for (bytes, want) in [
            ("Caf\u{e9}".as_bytes(), "Caf\u{e9}"),
            ("\u{20ac}5 \u{1F600}".as_bytes(), "\u{20ac}5 \u{1F600}"),
            ("Wait\u{2026}".as_bytes(), "Wait\u{2026}"),
        ] {
            assert_eq!(
                name_read(&c, &with_name(start, bytes)),
                want,
                "{what}: the bytes {bytes:?}"
            );
        }
    }
}

#[test]
fn spec_17_2_invalid_utf_8_reads_as_replacement_characters() {
    let c = Ctx::new();
    let r = "\u{FFFD}";
    let cases: [(&[u8], String); 7] = [
        (b"a\xE9b", format!("a{r}b")),
        (b"a\xE2\x82b", format!("a{r}b")),
        (b"a\xF0\x9F\x98b", format!("a{r}b")),
        (b"a\xC0\xAFb", format!("a{r}{r}b")),
        (b"a\xED\xA0\x80b", format!("a{r}{r}{r}b")),
        (b"a\xFF\xFEb", format!("a{r}{r}b")),
        (b"a\x80b", format!("a{r}b")),
    ];
    let utf8_1x = SGML_UTF8_HEADER.as_bytes();
    for (bytes, want) in &cases {
        assert_eq!(
            name_read(&c, &with_name(utf8_1x, bytes)),
            want.as_str(),
            "OFX 1.x in UTF-8: the bytes {bytes:?}"
        );
        for decl in [
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
            "<?xml version=\"1.0\"?>",
        ] {
            assert_eq!(
                name_read(&c, &xml_with_name(decl, bytes)),
                want.as_str(),
                "OFX 2.x with {decl}: the bytes {bytes:?}"
            );
        }
    }
}

#[test]
fn spec_17_2_ofx_2_text_is_in_the_declared_encoding() {
    let c = Ctx::new();
    let windows_1252 = [
        "windows-1252",
        "WINDOWS-1252",
        "cp1252",
        "CP1252",
        "x-cp1252",
        "iso-8859-1",
        "ISO-8859-1",
        "iso8859-1",
        "ISO_8859-1",
        "latin1",
        "Latin1",
        "l1",
        "us-ascii",
        "US-ASCII",
        "ascii",
    ];
    for label in windows_1252 {
        for quote in ['"', '\''] {
            let decl = format!("<?xml version=\"1.0\" encoding={quote}{label}{quote}?>");
            assert_eq!(
                name_read(&c, &xml_with_name(&decl, b"Caf\xE9 \x80")),
                "Caf\u{e9} \u{20ac}",
                "{decl}"
            );
        }
    }
    for label in [
        "utf-8",
        "UTF-8",
        "Utf-8",
        "utf8",
        "UTF8",
        "unicode-1-1-utf-8",
        "x-unicode20utf8",
    ] {
        let decl = format!("<?xml version=\"1.0\" encoding=\"{label}\" standalone=\"no\"?>");
        assert_eq!(
            name_read(&c, &xml_with_name(&decl, "Caf\u{e9}".as_bytes())),
            "Caf\u{e9}",
            "{decl}"
        );
    }
    // UTF-8 without a declaration or without an encoding.
    for decl in [
        "<?xml version=\"1.0\"?>",
        "<?xml version=\"1.0\" standalone=\"no\"?>",
    ] {
        assert_eq!(
            name_read(&c, &xml_with_name(decl, "Caf\u{e9}".as_bytes())),
            "Caf\u{e9}",
            "{decl}"
        );
    }
    let no_decl = xml_with_name("", "Caf\u{e9} \u{1F600}".as_bytes());
    let no_decl = &no_decl[1..]; // starts with <?OFX
    assert!(no_decl.starts_with(b"<?OFX"), "test premise");
    assert_eq!(
        name_read(&c, no_decl),
        "Caf\u{e9} \u{1F600}",
        "a file starting with <?OFX"
    );
}

#[test]
fn spec_17_2_ofx_2_in_any_other_encoding_returns_400() {
    let c = Ctx::new();
    for label in [
        "utf-16",
        "UTF-16LE",
        "utf-16be",
        "iso-8859-2",
        "latin2",
        "iso-8859-15",
        "windows-1250",
        "windows-1251",
        "koi8-r",
        "shift_jis",
        "gbk",
        "big5",
        "utf-7",
        "ebcdic",
        "bogus",
    ] {
        let decl = format!("<?xml version=\"1.0\" encoding=\"{label}\"?>");
        c.rejects(
            &xml_with_name(&decl, b"SHOP"),
            &format!("an OFX 2.x file with {decl}"),
        );
    }
}

// ---- 17.3 ----

#[test]
fn spec_17_3_element_names_match_ignoring_ascii_case() {
    let c = Ctx::new();
    let want = c.preview(&example_file());
    let (head, body) = EXAMPLE_OFX.split_at(EXAMPLE_OFX.find("<OFX>").unwrap());
    let lower = format!("{head}{}", recase(body, |_, ch| ch.to_ascii_lowercase()));
    assert!(
        lower.contains("<stmttrn><trntype>DEBIT"),
        "test premise: {lower}"
    );
    assert_eq!(
        c.preview(lower.as_bytes()),
        want,
        "17.6's file in lowercase"
    );
    let mixed = format!(
        "{head}{}",
        recase(body, |i, ch| if i % 2 == 0 {
            ch.to_ascii_lowercase()
        } else {
            ch
        })
    );
    assert_eq!(
        c.preview(mixed.as_bytes()),
        want,
        "17.6's file in mixed case: {mixed}"
    );
    // A start tag and its end tag in different cases.
    let file = bank_file(
        "<stmttrn><DtPosted>20261005</dTpOsTeD><TRNAMT>-5.00</trnamt><Name>SHOP</NAME></STMTTRN>\n",
    );
    assert_matches(
        &Value::Array(c.txns(&file)),
        &json!([{"date": "2026-10-05", "amount": -5000, "name": "SHOP"}]),
        "end tags in another case",
    );
}

#[test]
fn spec_17_3_comments_and_processing_instructions_are_skipped() {
    let c = Ctx::new();
    let want = c.preview(&example_file());
    let commented = EXAMPLE_OFX
        .replace("<OFX>\n", "<!-- start -->\n<OFX>\n<?app note=\"a > b\"?>\n")
        .replace(
            "<BANKTRANLIST>",
            "<!-- <STMTTRN><DTPOSTED>20261001<TRNAMT>-1.00<FITID>FAKE</STMTTRN> --><BANKTRANLIST>",
        )
        .replace(
            "<STMTTRN><TRNTYPE>CREDIT",
            "<!-- a > b, </STMTTRN>, </BANKTRANLIST> --><?x <STMTTRN> ?><STMTTRN><!-- c --><TRNTYPE>CREDIT",
        )
        .replace("<TRNAMT>-64.99", "<TRNAMT>-64.99<!-- the amount -->")
        .replace("</STMTRS>", "<!-- <STMTRS><BANKACCTFROM><ACCTID>9</BANKACCTFROM></STMTRS> --></STMTRS>")
        .replace("</OFX>\n", "</OFX>\n<!-- end -->\n<?end?>\n");
    assert_eq!(
        c.preview(commented.as_bytes()),
        want,
        "17.6's file with comments and processing instructions: {commented}"
    );
    let file = bank_file(
        "<STMTTRN><DTPOSTED>20261005</DTPOSTED><TRNAMT>-5.00</TRNAMT><NAME>SHOP<!-- x --></NAME></STMTTRN>\n",
    );
    assert_eq!(
        name_read(&c, &file),
        "SHOP",
        "a comment at the end of a value"
    );
}

#[test]
fn spec_17_3_a_comment_or_processing_instruction_inside_a_value_is_skipped_and_the_value_carries_on()
 {
    let c = Ctx::new();
    // NAME values, written without an end tag (the next tag is MEMO) and with one.
    let cases = [
        ("AB<!-- x -->CD", json!("ABCD")),
        ("AB<?x?>CD", json!("ABCD")),
        ("AB<?app note=\"a > b\"?>CD", json!("ABCD")),
        ("A<!-- 1 -->B<?p q?>C<!--2-->D", json!("ABCD")),
        ("AB<!-- <MEMO>WRONG</NAME></STMTTRN> -->CD", json!("ABCD")),
        ("AB<!-- x --><?y?>CD", json!("ABCD")),
        ("AB <!-- x --> CD", json!("AB  CD")),
        ("<!-- x -->AB", json!("AB")),
        (" <!-- x --> AB <?y?> ", json!("AB")),
        ("A&amp;<!-- x -->B", json!("A&B")),
        ("<!-- x -->", json!(null)),
        (" <?y?> <!-- x --> ", json!(null)),
    ];
    for (written, want) in cases {
        for end_tag in ["", "</NAME>"] {
            let file = bank_file(&stmttrn(&[
                ("DTPOSTED", "20261005"),
                ("TRNAMT", "-5.00"),
                ("FITID", "F1"),
                ("NAME", &format!("{written}{end_tag}")),
                ("MEMO", "MEMO"),
            ]));
            assert_matches(
                &Value::Array(c.txns(&file)),
                &json!([{"name": want, "memo": "MEMO"}]),
                &format!("the NAME {written:?}{end_tag}"),
            );
        }
    }
    // In every value 17.4 reads, so a date or amount split by one is still valid.
    let file = bank_file(&stmttrn(&[
        ("TRNTYPE", "DE<!-- x -->BIT"),
        ("DTPOSTED", "2026<?x?>1005<!-- noon -->120000"),
        ("TRNAMT", "-6<!-- x -->4.<?y?>99"),
        ("FITID", "F<!-- x -->1"),
        ("NAME", "N<!-- x -->1"),
        ("MEMO", "M<?x?>1"),
    ]));
    assert_matches(
        &Value::Array(c.txns(&file)),
        &json!([{"type": "DEBIT", "date": "2026-10-05", "amount": -64990, "import_id": "F1",
                 "name": "N1", "memo": "M1"}]),
        "comments inside the type, date, amount, FITID, name and memo",
    );
    let stmt = "<STMTRS><CURDEF>U<!-- x -->SD\
                <BANKACCTFROM><BANKID>0210<?x?>00021<ACCTID>12<!-- x -->34<ACCTTYPE>CHECK<!-- x -->ING</BANKACCTFROM>\n\
                <BANKTRANLIST><DTSTART>2026<!-- x -->1001<DTEND>202610<?x?>31</BANKTRANLIST>\n\
                <LEDGERBAL><BALAMT>41<!-- x -->15.01<DTASOF>2026<!-- x -->1031</LEDGERBAL></STMTRS>\n";
    assert_matches(
        &c.first(&sgml(&format!("<OFX>{stmt}</OFX>"))),
        &json!({"currency_code": "USD", "bank_id": "021000021", "account_number": "1234",
                "account_type": "CHECKING", "start_date": "2026-10-01", "end_date": "2026-10-31",
                "ledger_balance": 4115010, "ledger_balance_date": "2026-10-31"}),
        "comments inside a statement's values",
    );
    // The same in an OFX 2.x file.
    let file = xml_with_name(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
        b"CORNER<!-- x --> SHOP<?y?> #42",
    );
    assert_eq!(name_read(&c, &file), "CORNER SHOP #42", "in OFX 2.x");
}

#[test]
fn spec_17_3_an_element_without_an_end_tag_holds_only_the_text_up_to_the_next_tag() {
    let c = Ctx::new();
    // A MEMO with no end tag, right before the next tag, is empty, so absent.
    let file = bank_file("<STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<MEMO><NAME>SHOP</STMTTRN>\n");
    assert_matches(
        &Value::Array(c.txns(&file)),
        &json!([{"name": "SHOP", "memo": null, "amount": -5000}]),
        "an empty MEMO with no end tag",
    );
    // A BANKTRANLIST with no end tag before its STMTRS ends holds no transactions, and not
    // DTSTART or DTEND either: they are the statement's own children.
    let stmt = "<STMTRS><CURDEF>USD<BANKACCTFROM><ACCTID>1234</BANKACCTFROM>\n\
                <BANKTRANLIST><DTSTART>20261001<DTEND>20261031\n\
                <STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1</STMTTRN>\n</STMTRS>\n";
    let first = c.first(&sgml(&format!("<OFX>\n{stmt}</OFX>\n")));
    assert_matches(
        &first,
        &json!({"account_number": "1234", "currency_code": "USD", "start_date": null,
                "end_date": null, "transactions": []}),
        "a BANKTRANLIST with no end tag",
    );
    // A STMTTRN with no end tag holds nothing, so it has no DTPOSTED or TRNAMT.
    c.rejects(
        &bank_file("<STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1\n"),
        "a STMTTRN with no end tag",
    );
}

#[test]
fn spec_17_3_an_end_tag_that_closes_no_open_element_returns_400() {
    let c = Ctx::new();
    let good = trn("F1", "20261005", "-5.00", "SHOP");
    let cases = [
        (
            "a stray end tag in a STMTTRN",
            bank_file("<STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00</FOO></STMTTRN>\n"),
        ),
        (
            "a STMTTRN closed twice",
            bank_file(&format!("{}</STMTTRN>\n", good.trim_end())),
        ),
        (
            "OFX closed twice",
            sgml(&format!(
                "{}</OFX>\n",
                ofx_body(&[bank_stmt("1234", &good)])
            )),
        ),
        (
            "an end tag before any start tag",
            sgml(&format!("</OFX>{}", ofx_body(&[bank_stmt("1234", &good)]))),
        ),
        (
            "an end tag for an element its parent's end tag closed",
            sgml(
                &ofx_body(&[bank_stmt("1234", &good)])
                    .replace("<SIGNONMSGSRSV1>", "<XA><XB>text</XA></XB><SIGNONMSGSRSV1>"),
            ),
        ),
        (
            "a stray end tag in an ignored element",
            sgml(&ofx_body(&[bank_stmt("1234", &good)]).replace("<SONRS>", "<SONRS></XNEVER>")),
        ),
        (
            "an end tag in another element's place",
            bank_file(&good.replace("</STMTTRN>", "</BANKACCTFROM>")),
        ),
    ];
    for (what, file) in cases {
        c.rejects(&file, what);
    }
}

#[test]
fn spec_17_3_character_references_become_the_characters_they_name() {
    let c = Ctx::new();
    let cases = [
        ("A&amp;B", "A&B"),
        ("&lt;tag&gt;", "<tag>"),
        ("&quot;quoted&quot; &apos;too&apos;", "\"quoted\" 'too'"),
        ("NO&nbsp;BREAK", "NO\u{a0}BREAK"),
        ("&#38; &#x26; &#x4A;&#74; &#x4a;", "& & JJ J"),
        ("&#x1F600;&#128512;", "\u{1F600}\u{1F600}"),
        ("AT&T", "AT&T"),
        ("CITY POWER & LIGHT", "CITY POWER & LIGHT"),
        ("A&B;C", "A&B;C"),
        ("&copy; &euro;", "&copy; &euro;"),
        ("&amp", "&amp"),
        ("&amp;lt;", "&lt;"),
        ("&AMP;", "&AMP;"),
        ("&#; &#x;", "&#; &#x;"),
        ("&&amp;&", "&&&"),
    ];
    for (written, want) in cases {
        let file = bank_file(&trn_memo("F1", "20261005", "-5.00", written, written));
        assert_matches(
            &Value::Array(c.txns(&file)),
            &json!([{"name": want, "memo": want}]),
            &format!("the value {written:?}"),
        );
    }
    // In every value 17.4 reads.
    let file = bank_file(&stmttrn(&[
        ("TRNTYPE", "D&#69;BIT"),
        ("DTPOSTED", "&#50;0261005"),
        ("TRNAMT", "&#45;5.00"),
        ("FITID", "A&amp;B&#49;"),
    ]));
    assert_matches(
        &Value::Array(c.txns(&file)),
        &json!([{"type": "DEBIT", "date": "2026-10-05", "amount": -5000, "import_id": "A&B1"}]),
        "references in the type, date, amount and FITID",
    );
}

#[test]
fn spec_17_3_values_are_trimmed_of_unicode_white_space() {
    let c = Ctx::new();
    let cases = [
        ("  SHOP\t", "SHOP"),
        (
            "\u{3000}\u{a0}ACME\u{2003}CO\u{2028}\u{85}",
            "ACME\u{2003}CO",
        ),
        ("&nbsp;SHOP&#32;&#x9;", "SHOP"),
        ("&#x85;SHOP&#x2029;", "SHOP"),
        // Not white space.
        ("\u{200b}SHOP\u{feff}", "\u{200b}SHOP\u{feff}"),
    ];
    for (written, want) in cases {
        let file = with_name(SGML_UTF8_HEADER.as_bytes(), written.as_bytes());
        assert_eq!(name_read(&c, &file), want, "the name {written:?}");
    }
    let file = bank_file(&stmttrn(&[
        ("TRNTYPE", "  DEBIT  "),
        ("DTPOSTED", " \n20261005\n "),
        ("TRNAMT", "\t-5.00 "),
        ("FITID", " F1 "),
    ]));
    assert_matches(
        &Value::Array(c.txns(&file)),
        &json!([{"type": "DEBIT", "date": "2026-10-05", "amount": -5000, "import_id": "F1"}]),
        "white space around the type, date, amount and FITID",
    );
}

#[test]
fn spec_17_3_a_value_left_empty_counts_as_absent() {
    let c = Ctx::new();
    let file = bank_file(&stmttrn(&[
        ("TRNTYPE", "  "),
        ("DTPOSTED", "20261005"),
        ("TRNAMT", "-5.00"),
        ("FITID", " "),
        ("NAME", "&#32;"),
        ("MEMO", "&nbsp;"),
    ]));
    assert_matches(
        &Value::Array(c.txns(&file)),
        &json!([{"type": null, "import_id": "-5000:2026-10-05:1", "name": null, "memo": null}]),
        "empty TRNTYPE, FITID, NAME and MEMO",
    );
    let stmt = "<STMTRS><CURDEF> <BANKACCTFROM><BANKID> <ACCTID>1234<ACCTTYPE></ACCTTYPE></BANKACCTFROM>\n\
                <BANKTRANLIST><DTSTART> <DTEND></DTEND></BANKTRANLIST>\n\
                <LEDGERBAL><BALAMT> <DTASOF></LEDGERBAL></STMTRS>\n";
    assert_matches(
        &c.first(&sgml(&format!("<OFX>{stmt}</OFX>"))),
        &json!({"currency_code": null, "bank_id": null, "account_number": "1234",
                "account_type": null, "start_date": null, "end_date": null,
                "ledger_balance": null, "ledger_balance_date": null}),
        "empty optional values in a statement",
    );
    // Empty required values are absent.
    for (what, file) in [
        (
            "an empty DTPOSTED",
            bank_file(&stmttrn(&[("DTPOSTED", " "), ("TRNAMT", "-5.00")])),
        ),
        (
            "an empty TRNAMT",
            bank_file("<STMTTRN><DTPOSTED>20261005<TRNAMT></TRNAMT></STMTTRN>\n"),
        ),
        (
            "an empty ACCTID",
            ofx1(&[bank_stmt("  ", &trn("F1", "20261005", "-5.00", "SHOP"))]),
        ),
        (
            "an empty ACCTID in a credit card statement",
            ofx1(&[card_stmt("", &trn("F1", "20261005", "-5.00", "SHOP"))]),
        ),
    ] {
        c.rejects(&file, what);
    }
}

#[test]
fn spec_17_3_elements_17_4_does_not_name_are_ignored_with_everything_inside() {
    let c = Ctx::new();
    let trns = "<STMTTRN><TRNTYPE>XFER<DTPOSTED>20261005<DTUSER>whenever<DTAVAIL>never\
                <XNAMES><NAME>WRONG NAME<MEMO>WRONG MEMO<TRNAMT>-1.00</XNAMES>\
                <TRNAMT>-5.00<FITID>F1<CHECKNUM>ABC<REFNUM>X<SIC>Y\
                <BANKACCTTO><BANKID>9<ACCTID>999<ACCTTYPE>SAVINGS</BANKACCTTO>\
                <CCACCTTO><ACCTID>777</CCACCTTO>\
                <CURRENCY><CURRATE>abc<CURSYM>EUR</CURRENCY>\
                <NAME>RIGHT NAME<MEMO>RIGHT MEMO</STMTTRN>\n\
                <XWRAP><STMTTRN><DTPOSTED>20261006<TRNAMT>-6.00<FITID>HIDDEN</STMTTRN></XWRAP>\n\
                <STMTTRN><DTPOSTED>20261007<TRNAMT>-7.00<FITID>F2</STMTTRN>\n";
    let stmt = format!(
        "<STMTRS><XACCT><ACCTID>WRONG</XACCT><CURDEF>EUR\
         <BANKACCTFROM><BANKID>021000021<BRANCHID>12<ACCTID>1234<ACCTTYPE>SAVINGS<ACCTKEY>K</BANKACCTFROM>\n\
         <BANKTRANLIST><DTSTART>20261001<DTEND>20261031\n{trns}</BANKTRANLIST>\n\
         <LEDGERBAL><BALAMT>10.00<DTASOF>20261031</LEDGERBAL>\n\
         <AVAILBAL><BALAMT>garbage<DTASOF>garbage</AVAILBAL>\n\
         <BALLIST><BAL><NAME>x<BALTYPE>DOLLAR<VALUE>abc</BAL></BALLIST>\n\
         <MKTGINFO>buy now</STMTRS>\n"
    );
    let file = sgml(&format!(
        "<OFX><SIGNONMSGSRSV1><SONRS><STATUS><CODE>0<SEVERITY>INFO</STATUS>\
         <DTSERVER>not a date<LANGUAGE>ENG</SONRS></SIGNONMSGSRSV1>\n\
         <BANKMSGSRSV1><STMTTRNRS><TRNUID>1{stmt}</STMTTRNRS></BANKMSGSRSV1></OFX>\n"
    ));
    let first = c.first(&file);
    assert_matches(
        &first,
        &json!({"type": "bank", "bank_id": "021000021", "account_number": "1234",
                "account_type": "SAVINGS", "currency_code": "EUR",
                "ledger_balance": 10000, "ledger_balance_date": "2026-10-31",
                "transactions": [
                    {"import_id": "F1", "type": "XFER", "date": "2026-10-05", "amount": -5000,
                     "name": "RIGHT NAME", "memo": "RIGHT MEMO"},
                    {"import_id": "F2", "type": null, "date": "2026-10-07", "amount": -7000,
                     "name": null, "memo": null}]}),
        "a statement with elements 17.4 doesn't name",
    );
}

#[test]
fn spec_17_3_when_an_element_appears_more_than_once_the_first_counts() {
    let c = Ctx::new();
    let stmt = "<STMTRS><CURDEF>CAD<CURDEF>USD\
                <BANKACCTFROM><BANKID>1<BANKID>2<ACCTID>FIRST<ACCTID>SECOND<ACCTTYPE>CHECKING<ACCTTYPE>SAVINGS</BANKACCTFROM>\
                <BANKACCTFROM><BANKID>3<ACCTID>THIRD<ACCTTYPE>CREDITLINE</BANKACCTFROM>\n\
                <BANKTRANLIST><DTSTART>20261001<DTSTART>20261002<DTEND>20261030<DTEND>20261031\n\
                <STMTTRN><TRNTYPE>DEBIT<TRNTYPE>CREDIT<DTPOSTED>20261005<DTPOSTED>20261006\
                <TRNAMT>-5.00<TRNAMT>-6.00<FITID>A<FITID>B<NAME>N1<NAME>N2<MEMO>M1<MEMO>M2</STMTTRN>\n\
                </BANKTRANLIST>\n\
                <BANKTRANLIST><STMTTRN><DTPOSTED>20261009<TRNAMT>-9.00<FITID>C</STMTTRN></BANKTRANLIST>\n\
                <LEDGERBAL><BALAMT>1.00<BALAMT>2.00<DTASOF>20261029<DTASOF>20261030</LEDGERBAL>\
                <LEDGERBAL><BALAMT>3.00<DTASOF>20261031</LEDGERBAL></STMTRS>\n";
    let first = c.first(&sgml(&format!("<OFX>{stmt}</OFX>")));
    assert_matches(
        &first,
        &json!({"bank_id": "1", "account_number": "FIRST", "account_type": "CHECKING",
                "currency_code": "CAD", "start_date": "2026-10-01", "end_date": "2026-10-30",
                "ledger_balance": 1000, "ledger_balance_date": "2026-10-29",
                "transactions": [{"import_id": "A", "type": "DEBIT", "date": "2026-10-05",
                                  "amount": -5000, "name": "N1", "memo": "M1"}]}),
        "repeated elements",
    );
    // A NAME inside PAYEE isn't a second NAME of the STMTTRN.
    let file = bank_file(
        "<STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<PAYEE><NAME>FROM PAYEE</PAYEE><NAME>OWN NAME</STMTTRN>\n",
    );
    assert_eq!(name_read(&c, &file), "OWN NAME", "NAME after PAYEE");
}

#[test]
fn spec_17_3_of_a_repeated_element_the_first_that_is_not_absent_counts() {
    let c = Ctx::new();
    let file = bank_file(&stmttrn(&[
        ("TRNTYPE", ""),
        ("TRNTYPE", "CREDIT"),
        ("TRNTYPE", "DEBIT"),
        ("DTPOSTED", " "),
        ("DTPOSTED", "20261006"),
        ("DTPOSTED", "20261007"),
        ("TRNAMT", ""),
        ("TRNAMT", "-6.00"),
        ("TRNAMT", "-7.00"),
        ("FITID", "&#32;"),
        ("FITID", "B"),
        ("FITID", "C"),
        ("NAME", "</NAME>"),
        ("NAME", "<!-- x -->"),
        ("NAME", "N3"),
        ("NAME", "N4"),
        ("MEMO", "&nbsp;"),
        ("MEMO", "M2"),
        ("MEMO", "M3"),
    ]));
    assert_matches(
        &Value::Array(c.txns(&file)),
        &json!([{"import_id": "B", "type": "CREDIT", "date": "2026-10-06", "amount": -6000,
                 "name": "N3", "memo": "M2"}]),
        "repeated elements, the first ones empty",
    );
    let stmt = "<STMTRS><CURDEF><CURDEF> <CURDEF>EUR<CURDEF>USD\
                <BANKACCTFROM><BANKID><BANKID>9<BANKID>8<ACCTID> <ACCTID>5678<ACCTID>1234\
                <ACCTTYPE></ACCTTYPE><ACCTTYPE>SAVINGS<ACCTTYPE>CHECKING</BANKACCTFROM>\n\
                <BANKTRANLIST><DTSTART> <DTSTART>20261002<DTSTART>20261001\
                <DTEND></DTEND><DTEND>20261030<DTEND>20261031</BANKTRANLIST>\n\
                <LEDGERBAL><BALAMT> <BALAMT>2.00<BALAMT>3.00<DTASOF><DTASOF>20261030<DTASOF>20261031\
                </LEDGERBAL></STMTRS>\n";
    assert_matches(
        &c.first(&sgml(&format!("<OFX>{stmt}</OFX>"))),
        &json!({"currency_code": "EUR", "bank_id": "9", "account_number": "5678",
                "account_type": "SAVINGS", "start_date": "2026-10-02", "end_date": "2026-10-30",
                "ledger_balance": 2000, "ledger_balance_date": "2026-10-30"}),
        "a statement's repeated elements, the first ones empty",
    );
    let card = "<CCSTMTRS><CCACCTFROM><ACCTID><ACCTID>CARD-2<ACCTID>CARD-3</CCACCTFROM></CCSTMTRS>";
    assert_matches(
        &c.first(&sgml(&format!("<OFX>{card}</OFX>"))),
        &json!({"type": "credit_card", "account_number": "CARD-2"}),
        "a credit card's repeated ACCTID, the first empty",
    );
    // The NAME inside PAYEE, when the STMTTRN's own NAME is absent.
    let file = bank_file(
        "<STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<NAME> <PAYEE><NAME><NAME>P2<NAME>P3</PAYEE></STMTTRN>\n",
    );
    assert_eq!(name_read(&c, &file), "P2", "PAYEE's repeated NAME");
    // The first that isn't absent counts even when it isn't valid.
    for (what, fields) in [
        (
            "an invalid DTPOSTED before a valid one",
            [
                ("DTPOSTED", "garbage"),
                ("DTPOSTED", "20261005"),
                ("TRNAMT", "-5.00"),
            ],
        ),
        (
            "an invalid TRNAMT before a valid one",
            [
                ("DTPOSTED", "20261005"),
                ("TRNAMT", "1,234.56"),
                ("TRNAMT", "-5.00"),
            ],
        ),
    ] {
        c.rejects(&bank_file(&stmttrn(&fields)), what);
    }
}

#[test]
fn spec_17_3_a_value_holding_only_other_elements_is_empty_so_absent() {
    // A value is only the text an element holds directly, and an element 17.4 doesn't name
    // is ignored with everything inside it. So a NAME (or any other element 17.4 reads a
    // value from) holding nothing but such an element has an empty value: it is absent, and
    // the next one counts.
    let c = Ctx::new();
    let file = bank_file(
        "<STMTTRN><TRNTYPE><XT>CREDIT</XT></TRNTYPE><TRNTYPE>DEBIT\
         <DTPOSTED><XD>20261009</XD></DTPOSTED><DTPOSTED>20261005\
         <TRNAMT><XA>-9.00</XA></TRNAMT><TRNAMT>-5.00\
         <FITID><XF>WRONG</XF></FITID><FITID>F1\
         <NAME><XN>WRONG NAME</XN></NAME><NAME>SHOP\
         <MEMO> <XM>WRONG MEMO</XM> </MEMO><MEMO>LUNCH</STMTTRN>\n",
    );
    assert_matches(
        &Value::Array(c.txns(&file)),
        &json!([{"import_id": "F1", "type": "DEBIT", "date": "2026-10-05", "amount": -5000,
                 "name": "SHOP", "memo": "LUNCH"}]),
        "values holding only elements 17.4 doesn't name, then real ones",
    );
    let stmt = "<STMTRS><CURDEF><XC>CAD</XC></CURDEF><CURDEF>USD\
                <BANKACCTFROM><BANKID><XB>9</XB></BANKID><BANKID>021000021\
                <ACCTID><XI>WRONG</XI></ACCTID><ACCTID>1234\
                <ACCTTYPE><XY>SAVINGS</XY></ACCTTYPE><ACCTTYPE>CHECKING</BANKACCTFROM>\n\
                <BANKTRANLIST><DTSTART><XS>20260901</XS></DTSTART><DTSTART>20261001\
                <DTEND><XE>20260930</XE></DTEND><DTEND>20261031</BANKTRANLIST>\n\
                <LEDGERBAL><BALAMT><XL>9.00</XL></BALAMT><BALAMT>2.00\
                <DTASOF><XO>20260930</XO></DTASOF><DTASOF>20261031</LEDGERBAL></STMTRS>\n";
    assert_matches(
        &c.first(&sgml(&format!("<OFX>{stmt}</OFX>"))),
        &json!({"currency_code": "USD", "bank_id": "021000021", "account_number": "1234",
                "account_type": "CHECKING", "start_date": "2026-10-01", "end_date": "2026-10-31",
                "ledger_balance": 2000, "ledger_balance_date": "2026-10-31"}),
        "a statement's values holding only elements 17.4 doesn't name, then real ones",
    );
    // With nothing after it, such an element is simply absent.
    let file = bank_file(
        "<STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1<NAME><XN>WRONG</XN></NAME></STMTTRN>\n",
    );
    assert_eq!(
        name_read(&c, &file),
        Value::Null,
        "a NAME holding only an XN"
    );
    c.rejects(
        &bank_file("<STMTTRN><DTPOSTED>20261005<TRNAMT><XA>-5.00</XA></TRNAMT></STMTTRN>\n"),
        "a TRNAMT holding only an element 17.4 doesn't name",
    );
}

#[test]
fn spec_17_3_a_value_is_the_text_the_element_holds_directly() {
    let c = Ctx::new();
    let cases = [
        // With its own end tag, a NAME holds the text on both sides of an ignored element.
        (
            "<NAME>CORNER <XN>junk</XN>SHOP</NAME><MEMO>M",
            json!("CORNER SHOP"),
            json!("M"),
        ),
        (
            " <NAME> AB <XN>x</XN> CD </NAME><MEMO>M",
            json!("AB  CD"),
            json!("M"),
        ),
        // An ignored element with no end tag holds only its own text up to the next tag.
        (
            "<NAME>SHOP<XN>junk</NAME><MEMO>M",
            json!("SHOP"),
            json!("M"),
        ),
        // A NAME with no end tag holds only the text before the next tag.
        (
            "<NAME>SHOP<XN>junk</XN>MORE<MEMO>M",
            json!("SHOP"),
            json!("M"),
        ),
    ];
    for (written, name, memo) in cases {
        let file = bank_file(&format!(
            "<STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1{written}</STMTTRN>\n"
        ));
        assert_matches(
            &Value::Array(c.txns(&file)),
            &json!([{"name": name, "memo": memo, "amount": -5000}]),
            &format!("the STMTTRN ending {written:?}"),
        );
    }
    // The same in an amount, which is still valid.
    let file = bank_file(
        "<STMTTRN><DTPOSTED>20261005</DTPOSTED><TRNAMT>-64<XA>1</XA>.99</TRNAMT><FITID>F1</STMTTRN>\n",
    );
    assert_matches(
        &Value::Array(c.txns(&file)),
        &json!([{"amount": -64990}]),
        "a TRNAMT split by an ignored element",
    );
}

// ---- 17.4 ----

#[test]
fn spec_17_4_statements_are_found_wherever_they_are_in_order() {
    let c = Ctx::new();
    let t = |id: &str| trn(id, "20261005", "-5.00", "SHOP");
    let body = format!(
        "<OFX>\n{SIGNON}\
         <CREDITCARDMSGSRSV1><CCSTMTTRNRS><TRNUID>1{}</CCSTMTTRNRS></CREDITCARDMSGSRSV1>\n\
         <BANKMSGSRSV1><STMTTRNRS><TRNUID>2{}</STMTTRNRS><STMTTRNRS><TRNUID>3{}</STMTTRNRS></BANKMSGSRSV1>\n\
         {}\
         <XWRAPPER><XINNER>{}</XINNER></XWRAPPER>\n\
         <creditcardmsgsrsv1><ccstmttrnrs>{}</ccstmttrnrs></creditcardmsgsrsv1>\n</OFX>\n",
        card_stmt("CARD-1", &t("C1")),
        bank_stmt("BANK-2", &t("B2")),
        bank_stmt("BANK-3", &t("B3")),
        bank_stmt("BANK-4", &t("B4")),
        card_stmt("CARD-5", &t("C5")),
        recase(&card_stmt("CARD-6", &t("C6")), |_, ch| ch
            .to_ascii_lowercase()),
    );
    let body = c.preview(&sgml(&body));
    let stmts = body["statements"].as_array().expect("statements");
    let got: Vec<(Value, Value, Value)> = stmts
        .iter()
        .map(|s| {
            (
                s["type"].clone(),
                s["account_number"].clone(),
                s["transactions"][0]["import_id"].clone(),
            )
        })
        .collect();
    let want: Vec<(Value, Value, Value)> = [
        ("credit_card", "CARD-1", "C1"),
        ("bank", "BANK-2", "B2"),
        ("bank", "BANK-3", "B3"),
        ("bank", "BANK-4", "B4"),
        ("credit_card", "CARD-5", "C5"),
        ("credit_card", "CARD-6", "C6"),
    ]
    .iter()
    .map(|(a, b, c)| (json!(a), json!(b), json!(c)))
    .collect();
    assert_eq!(got, want, "statements found: {body}");
}

#[test]
fn spec_17_4_a_file_without_statements_returns_400() {
    let c = Ctx::new();
    let cases = [
        ("only a sign-on", sgml(&format!("<OFX>\n{SIGNON}</OFX>\n"))),
        (
            "an empty message set",
            sgml(&format!(
                "<OFX>\n{SIGNON}<BANKMSGSRSV1><STMTTRNRS><TRNUID>1<STATUS><CODE>0<SEVERITY>INFO</STATUS></STMTTRNRS></BANKMSGSRSV1></OFX>\n"
            )),
        ),
        (
            "statements only in a comment",
            sgml(&format!(
                "<OFX>\n{SIGNON}<!-- {} --></OFX>\n",
                bank_stmt("1234", &trn("F1", "20261005", "-5.00", "SHOP"))
            )),
        ),
        (
            "transactions outside any statement",
            sgml(&format!(
                "<OFX>\n{SIGNON}<BANKTRANLIST>{}</BANKTRANLIST></OFX>\n",
                trn("F1", "20261005", "-5.00", "SHOP")
            )),
        ),
        (
            "an investment statement",
            sgml(&format!(
                "<OFX>\n{SIGNON}<INVSTMTMSGSRSV1><INVSTMTTRNRS><INVSTMTRS><CURDEF>USD\
                 <INVACCTFROM><BROKERID>b.com<ACCTID>1</INVACCTFROM></INVSTMTRS></INVSTMTTRNRS></INVSTMTMSGSRSV1></OFX>\n"
            )),
        ),
        (
            "an OFX 2.x file with only a sign-on",
            xml("<OFX><SIGNONMSGSRSV1></SIGNONMSGSRSV1></OFX>\n"),
        ),
    ];
    for (what, file) in cases {
        c.rejects(&file, what);
    }
}

#[test]
fn spec_17_4_each_statement_needs_its_account_number() {
    let c = Ctx::new();
    let t = trn("F1", "20261005", "-5.00", "SHOP");
    let tl = format!("<BANKTRANLIST>{t}</BANKTRANLIST>");
    let cases = [
        (
            "a bank statement without BANKACCTFROM",
            format!("<STMTRS><CURDEF>USD{tl}</STMTRS>"),
        ),
        (
            "a bank statement without ACCTID",
            format!(
                "<STMTRS><BANKACCTFROM><BANKID>1<ACCTTYPE>CHECKING</BANKACCTFROM>{tl}</STMTRS>"
            ),
        ),
        (
            "a bank statement with only CCACCTFROM",
            format!("<STMTRS><CCACCTFROM><ACCTID>1234</CCACCTFROM>{tl}</STMTRS>"),
        ),
        (
            "a bank statement whose ACCTID is outside BANKACCTFROM",
            format!("<STMTRS><ACCTID>1234<BANKACCTFROM><BANKID>1</BANKACCTFROM>{tl}</STMTRS>"),
        ),
        (
            "a credit card statement without CCACCTFROM",
            format!("<CCSTMTRS><CURDEF>USD{tl}</CCSTMTRS>"),
        ),
        (
            "a credit card statement without ACCTID",
            format!("<CCSTMTRS><CCACCTFROM><ACCTKEY>1</CCACCTFROM>{tl}</CCSTMTRS>"),
        ),
        (
            "a credit card statement with only BANKACCTFROM",
            format!("<CCSTMTRS><BANKACCTFROM><BANKID>1<ACCTID>1234</BANKACCTFROM>{tl}</CCSTMTRS>"),
        ),
    ];
    for (what, stmt) in cases {
        c.rejects(&sgml(&format!("<OFX>{stmt}</OFX>")), what);
        // Beside a valid statement, too.
        let file = sgml(&format!(
            "<OFX>{}{stmt}</OFX>",
            bank_stmt("5678", &trn("F2", "20261006", "-6.00", "SHOP"))
        ));
        c.rejects(&file, &format!("{what}, after a valid statement"));
    }
}

#[test]
fn spec_17_4_optional_elements_may_be_absent() {
    let c = Ctx::new();
    let file = sgml(
        "<OFX><STMTRS><BANKACCTFROM><ACCTID>1</BANKACCTFROM></STMTRS>\
         <CCSTMTRS><CCACCTFROM><ACCTID>2</CCACCTFROM>\
         <BANKTRANLIST><STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00</STMTTRN></BANKTRANLIST></CCSTMTRS>\
         <STMTRS><BANKACCTFROM><ACCTID>3</BANKACCTFROM><LEDGERBAL><BALAMT>-1.5</LEDGERBAL></STMTRS>\
         <STMTRS><BANKACCTFROM><ACCTID>4</BANKACCTFROM><LEDGERBAL><DTASOF>20261031</LEDGERBAL><BANKTRANLIST></BANKTRANLIST></STMTRS></OFX>",
    );
    let nothing = json!({"bank_id": null, "account_type": null, "currency_code": null,
                         "start_date": null, "end_date": null,
                         "ledger_balance": null, "ledger_balance_date": null});
    let body = c.preview(&file);
    assert_matches(
        &body,
        &json!({"statements": [
            merged(&nothing, &json!({"type": "bank", "account_number": "1", "transactions": []})),
            merged(&nothing, &json!({"type": "credit_card", "account_number": "2", "transactions": [
                {"import_id": "-5000:2026-10-05:1", "type": null, "date": "2026-10-05",
                 "amount": -5000, "name": null, "memo": null}]})),
            merged(&nothing, &json!({"type": "bank", "account_number": "3", "ledger_balance": -1500,
                                     "transactions": []})),
            merged(&nothing, &json!({"type": "bank", "account_number": "4",
                                     "ledger_balance_date": "2026-10-31", "transactions": []})),
        ]}),
        "statements with only what 17.4 requires",
    );
    // Importing a statement with no transactions works and imports nothing.
    let res = c.s.import_ok(
        &c.plan,
        &file,
        json!([{"account_id": c.checking}, null, null, null]),
    );
    assert_matches(
        &res,
        &json!({"statements": [
            {"account_id": c.checking, "imported": [], "matched": [], "duplicates": []},
            null, null, null]}),
        "importing a statement with no transactions",
    );
}

#[test]
fn spec_17_4_dtposted_and_trnamt_are_required() {
    let c = Ctx::new();
    for (what, fields) in [
        (
            "no DTPOSTED",
            vec![("TRNAMT", "-5.00"), ("FITID", "F1"), ("NAME", "SHOP")],
        ),
        (
            "no TRNAMT",
            vec![("DTPOSTED", "20261005"), ("FITID", "F1"), ("NAME", "SHOP")],
        ),
        ("nothing", vec![]),
        (
            "DTUSER instead of DTPOSTED",
            vec![("DTUSER", "20261005"), ("TRNAMT", "-5.00")],
        ),
    ] {
        let trns = format!(
            "{}{}",
            trn("OK", "20261004", "-4.00", "FINE"),
            stmttrn(&fields)
        );
        c.rejects(&bank_file(&trns), &format!("a STMTTRN with {what}"));
    }
}

#[test]
fn spec_17_4_without_name_the_name_comes_from_payee() {
    let c = Ctx::new();
    let cases = [
        (
            "<PAYEE><NAME>FROM PAYEE<ADDR1>1 MAIN ST<CITY>TOWN</PAYEE>",
            json!("FROM PAYEE"),
        ),
        ("<NAME>OWN<PAYEE><NAME>FROM PAYEE</PAYEE>", json!("OWN")),
        ("<PAYEE><ADDR1>1 MAIN ST</PAYEE>", json!(null)),
        (
            "<NAME>  </NAME><PAYEE><NAME>FROM PAYEE</NAME></PAYEE>",
            json!("FROM PAYEE"),
        ),
        ("<XOTHER><NAME>NOT IT</XOTHER>", json!(null)),
    ];
    for (inside, want) in cases {
        let file = bank_file(&format!(
            "<STMTTRN><DTPOSTED>20261005<TRNAMT>-5.00<FITID>F1{inside}</STMTTRN>\n"
        ));
        assert_eq!(name_read(&c, &file), want, "a STMTTRN holding {inside}");
    }
}

#[test]
fn spec_17_4_trntype_is_read_as_written() {
    let c = Ctx::new();
    let trns: String = ["DEBIT", "debit", "POS", "WHATEVER", "X Y"]
        .iter()
        .enumerate()
        .map(|(i, ty)| {
            stmttrn(&[
                ("TRNTYPE", ty),
                ("DTPOSTED", "20261005"),
                ("TRNAMT", "-5.00"),
                ("FITID", &format!("F{i}")),
            ])
        })
        .collect();
    let types: Vec<Value> = c
        .txns(&bank_file(&trns))
        .iter()
        .map(|t| t["type"].clone())
        .collect();
    assert_eq!(
        types,
        vec![
            json!("DEBIT"),
            json!("debit"),
            json!("POS"),
            json!("WHATEVER"),
            json!("X Y")
        ]
    );
}

#[test]
fn spec_17_4_dates_and_amounts_in_statements_must_be_valid() {
    let c = Ctx::new();
    let base = bank_stmt("1234", &trn("F1", "20261005", "-5.00", "SHOP"));
    for (what, from, to) in [
        ("DTSTART", "<DTSTART>20261001", "<DTSTART>2026-10-01"),
        ("DTEND", "<DTEND>20261031", "<DTEND>20261331"),
        ("BALAMT", "<BALAMT>0.00", "<BALAMT>1,234.56"),
        ("DTASOF", "<DTASOF>20261031", "<DTASOF>soon"),
        (
            "BALAMT out of range",
            "<BALAMT>0.00",
            "<BALAMT>1000000000.001",
        ),
    ] {
        assert!(base.contains(from), "test premise: {from}");
        c.rejects(
            &ofx1(&[base.replace(from, to)]),
            &format!("an invalid {what}"),
        );
    }
}

#[test]
fn spec_17_4_an_invalid_statement_fails_the_import_even_when_skipped() {
    let c = Ctx::new();
    let bad = bank_stmt(
        "1111",
        &stmttrn(&[("DTPOSTED", "20261005"), ("FITID", "X")]),
    );
    let good = bank_stmt("2222", &trn("F1", "20261005", "-5.00", "SHOP"));
    let file = ofx1(&[bad, good]);
    let res =
        c.s.import(&c.plan, &file, json!([null, {"account_id": c.checking}]));
    assert_error(&res, 400, "import skipping the invalid statement");
    assert!(
        c.s.transactions(&c.plan).is_empty(),
        "transactions were imported"
    );
    assert_eq!(
        c.s.payees(&c.plan).len(),
        1,
        "payees were made: {:?}",
        c.s.payees(&c.plan)
    );
}

// ---- 17.5 ----

#[test]
fn spec_17_5_a_date_is_its_first_eight_digits() {
    let c = Ctx::new();
    let cases = [
        ("20261005", "2026-10-05"),
        ("20261005120000", "2026-10-05"),
        ("20261005120000.000[-5:EST]", "2026-10-05"),
        ("20261005235959.999[+13:NZDT]", "2026-10-05"),
        ("20261005000000[-12:XYZ]", "2026-10-05"),
        ("202610051", "2026-10-05"),
        ("20261005 anything", "2026-10-05"),
        ("20261005T", "2026-10-05"),
        ("19000101", "1900-01-01"),
        ("29991231", "2999-12-31"),
        ("20280229", "2028-02-29"),
        ("20000229", "2000-02-29"),
    ];
    let trns: String = cases
        .iter()
        .enumerate()
        .map(|(i, (date, _))| trn(&format!("F{i}"), date, "-5.00", "SHOP"))
        .collect();
    let file = ofx1(&[bank_stmt("1234", &trns)
        .replace("<DTSTART>20261001", "<DTSTART>20261001000000[-5:EST]")
        .replace("<DTASOF>20261031", "<DTASOF>20261031235959.000[+9:JST]")]);
    let first = c.first(&file);
    let dates: Vec<Value> = first["transactions"]
        .as_array()
        .expect("transactions")
        .iter()
        .map(|t| t["date"].clone())
        .collect();
    let want: Vec<Value> = cases.iter().map(|(_, d)| json!(d)).collect();
    assert_eq!(dates, want, "dates read");
    assert_eq!(first["start_date"], "2026-10-01");
    assert_eq!(first["ledger_balance_date"], "2026-10-31");
}

#[test]
fn spec_17_5_an_invalid_date_returns_400() {
    let c = Ctx::new();
    for date in [
        "2026100",
        "2026-10-05",
        "2026/10/05",
        "20261305",
        "20261000",
        "20261032",
        "20260230",
        "20250229",
        "21000229",
        "18991231",
        "30000101",
        "00000000",
        "abcdefgh",
        "2026 1005",
        "20261O05",
        "+20261005",
        "-20261005",
        "10/05/2026",
    ] {
        let trns = format!(
            "{}{}",
            trn("OK", "20261004", "-4.00", "FINE"),
            trn("F1", date, "-5.00", "SHOP")
        );
        c.rejects(&bank_file(&trns), &format!("DTPOSTED {date:?}"));
    }
}

#[test]
fn spec_17_5_a_date_with_characters_other_than_digits_returns_400() {
    // Characters that aren't ASCII, anywhere in the first eight, in both encodings. Each
    // file is rejected, and the server goes on answering.
    let c = Ctx::new();
    for date in [
        "202é1005",
        "20261é05",
        "2026é1005",
        "202€1005",
        "20261€05",
        "2026\u{a0}1005",
        "٢٠٢٦١٠٠٥",
        "２０２６１００５",
        "2026100é",
        "₂0₂61005",
    ] {
        let trns = format!(
            "{}{}",
            trn("OK", "20261004", "-4.00", "FINE"),
            trn("F1", date, "-5.00", "SHOP")
        );
        let body = ofx_body(&[bank_stmt("1234", &trns)]);
        c.rejects(&sgml_utf8(&body), &format!("DTPOSTED {date:?} in UTF-8"));
        if let Some(bytes) = windows_1252(&body) {
            c.rejects(
                &sgml_bytes(&bytes),
                &format!("DTPOSTED {date:?} in Windows-1252"),
            );
        }
    }
    for (from, to) in [
        ("<DTSTART>20261001", "<DTSTART>202é1001"),
        ("<DTEND>20261031", "<DTEND>20261é31"),
        ("<DTASOF>20261031", "<DTASOF>202€1031"),
    ] {
        let body = ofx_body(&[bank_stmt("1234", "").replace(from, to)]);
        c.rejects(&sgml_utf8(&body), &format!("{to:?} in UTF-8"));
    }
    assert_eq!(c.s.get("/health").status, 200, "health after the files");
}

/// `text` in Windows-1252, or `None` if it has a character Windows-1252 can't write. Only
/// the characters these tests use are known.
fn windows_1252(text: &str) -> Option<Vec<u8>> {
    text.chars()
        .map(|ch| match ch {
            '\0'..='\u{7f}' => Some(ch as u8),
            '€' => Some(0x80),
            '\u{a0}'..='\u{ff}' => Some(ch as u32 as u8),
            _ => None,
        })
        .collect()
}

#[test]
fn spec_17_5_amounts_become_milliunits() {
    let c = Ctx::new();
    let cases: [(&str, i64); 29] = [
        ("-64.99", -64990),
        ("+1800", 1800000),
        ("12,5", 12500),
        (".5", 500),
        ("5.", 5000),
        ("-5,", -5000),
        ("+12.", 12000),
        ("0.", 0),
        ("-.5", -500),
        ("+,25", 250),
        ("-1,5", -1500),
        ("0", 0),
        ("-0", 0),
        ("-0.00", 0),
        ("007.50", 7500),
        ("1.2345", 1235),
        ("-1.2345", -1235),
        ("0.0005", 1),
        ("-0.0005", -1),
        ("0.00049", 0),
        ("0.0015", 2),
        ("2.0025", 2003),
        ("1.23449999", 1234),
        ("0.12345678901234567890123", 123),
        ("1000000000", 1_000_000_000_000),
        ("-1000000000.000", -1_000_000_000_000),
        ("1000000000.0004", 1_000_000_000_000),
        ("-999999999.9995", -1_000_000_000_000),
        ("00000000000000000000000000012,5", 12500),
    ];
    let trns: String = cases
        .iter()
        .enumerate()
        .map(|(i, (amount, _))| trn(&format!("F{i}"), "20261005", amount, "SHOP"))
        .collect();
    let amounts: Vec<Value> = c
        .txns(&bank_file(&trns))
        .iter()
        .map(|t| t["amount"].clone())
        .collect();
    for (i, (written, want)) in cases.iter().enumerate() {
        assert_eq!(amounts[i], json!(want), "TRNAMT {written:?}");
    }
    let first = c.first(&ofx1(&[
        bank_stmt("1234", "").replace("<BALAMT>0.00", "<BALAMT>-4115,0105")
    ]));
    assert_eq!(first["ledger_balance"], -4115011, "BALAMT -4115,0105");
}

#[test]
fn spec_17_5_an_invalid_amount_returns_400() {
    let c = Ctx::new();
    for amount in [
        "1,234.56",
        "1.234,56",
        "1.2.3",
        "1,2,3",
        "-",
        "+",
        ".",
        ",",
        "-.",
        "--5",
        "+-5",
        "-+5",
        "5-",
        "1e3",
        "1E3",
        "0x10",
        "$5.00",
        "5.00 USD",
        "5 00",
        "- 5",
        "(5.00)",
        "NaN",
        "Infinity",
        "5.-",
        "1000000000.001",
        "-1000000000.0005",
        "1000000000.0005",
        "10000000000",
        "99999999999999999999999999",
    ] {
        let trns = format!(
            "{}{}",
            trn("OK", "20261004", "-4.00", "FINE"),
            trn("F1", "20261005", amount, "SHOP")
        );
        c.rejects(&bank_file(&trns), &format!("TRNAMT {amount:?}"));
    }
}
