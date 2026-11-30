//! SPEC section 19: pending imports, the files a client hands the server to review before
//! importing them, or dismissing them. Fingerprints (19.4) are in pending_fingerprints.rs;
//! persistence (19.6) in pending_persistence.rs; section 17's `pending_import_id` in
//! imports_pending_id.rs.

use mybudget_testsuite::*;

/// A server with a plan named Household holding Checking (today is the default date).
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

    /// Adds `file` as a pending import named `name` for Checking, asserting `201`.
    fn add(&self, file: &[u8], name: &str) -> Value {
        self.s
            .add_pending(&self.plan, file, name, json!(self.checking))
    }
}

const MISSING: &str = "3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37";

// ---- 19.1 ----

#[test]
fn spec_19_1_adds_a_pending_import_with_the_fields_it_lists() {
    let c = Ctx::new();
    let res =
        c.s.pending_attempt(&c.plan, &example_file(), "October.ofx", json!(c.checking));
    assert_status(&res, 201, "adding the example");
    let body = res.json();
    assert_fields(
        &body,
        &[
            "id",
            "file_name",
            "account_id",
            "received",
            "sha256",
            "transaction_count",
        ],
        "the new pending import",
    );
    assert!(
        is_lowercase_v4_uuid(&str_field(&body, "id")),
        "the id: {body}"
    );
    assert_eq!(body["file_name"], "October.ofx", "{body}");
    assert_eq!(body["account_id"], json!(c.checking), "{body}");
    assert_eq!(body["received"], "2026-11-05", "today, by default: {body}");
    assert_eq!(body["sha256"], json!(sha256_hex(&example_file())), "{body}");
    assert_eq!(body["transaction_count"], 3, "{body}");
}

#[test]
fn spec_19_1_received_is_the_date_it_was_added_which_is_today() {
    let s = Launch::new().today("2026-11-20").start();
    let plan = s.plan_id("Household");
    let added = s.add_pending(&plan, &example_file(), "October.ofx", Value::Null);
    assert_eq!(added["received"], "2026-11-20", "{added}");
}

#[test]
fn spec_19_1_transaction_count_counts_the_transactions_of_every_statement() {
    let c = Ctx::new();
    let card = card_stmt(
        "9999",
        &(trn("C1", "20261008", "12.50", "CAFE") + &trn("C2", "20261009", "3.00", "")),
    );
    let two = ofx1(&[
        bank_stmt("1234", &trn("B1", "20261005", "-5.00", "A")),
        card,
    ]);
    assert_eq!(c.add(&two, "two statements.ofx")["transaction_count"], 3);
    let none = ofx1(&[bank_stmt("1235", "")]);
    assert_eq!(c.add(&none, "no transactions.ofx")["transaction_count"], 0);
}

#[test]
fn spec_19_1_account_id_is_optional_nullable_and_may_be_any_kind_of_account() {
    let c = Ctx::new();
    let savings = id_of(&c.s.add_account(&c.plan, "Savings", "savings", 0));
    let house = id_of(&c.s.add_account(&c.plan, "House", "otherAsset", 0));
    let old = id_of(&c.s.add_account(&c.plan, "Old", "savings", 0));
    c.s.patch_ok(
        &format!("/plans/{}/accounts/{old}", c.plan),
        &json!({"closed": true}),
    );
    let absent = c.s.add_pending_body(
        &c.plan,
        &json!({"file": base64(&numbered_file(1)), "file_name": "absent.ofx"}),
    );
    assert_status(&absent, 201, "without account_id");
    assert_eq!(absent.json()["account_id"], Value::Null);
    let none =
        c.s.pending_attempt(&c.plan, &numbered_file(2), "none.ofx", Value::Null);
    assert_status(&none, 201, "with account_id null");
    assert_eq!(none.json()["account_id"], Value::Null);
    for (n, account) in [(3, &savings), (4, &house), (5, &old)] {
        let added = c.s.add_pending(
            &c.plan,
            &numbered_file(n),
            &format!("{n}.ofx"),
            json!(account),
        );
        assert_eq!(added["account_id"], json!(account), "account {account}");
    }
}

#[test]
fn spec_19_1_account_id_must_be_one_of_the_plans_accounts() {
    let c = Ctx::new();
    let other = c.s.plan_id("Other");
    let elsewhere = id_of(&c.s.add_account(&other, "Elsewhere", "checking", 0));
    for account in [
        json!(MISSING),
        json!(elsewhere),
        json!(5),
        json!(""),
        json!([c.checking]),
    ] {
        let res =
            c.s.pending_attempt(&c.plan, &numbered_file(1), "x.ofx", account.clone());
        assert_error(&res, 400, &format!("account_id {account}"));
    }
    assert!(
        c.s.pending_list(&c.plan).is_empty(),
        "a refused pending import was listed"
    );
}

#[test]
fn spec_19_1_file_name_is_1_to_255_characters_stored_as_given() {
    let c = Ctx::new();
    let names = [
        "x".to_owned(),
        " Oct \u{e9} ".to_owned(),
        "\u{e9}".repeat(255),
        "\u{1F600}".repeat(255),
    ];
    for (i, name) in names.iter().enumerate() {
        let added = c.s.add_pending(
            &c.plan,
            &numbered_file(10 + i as u32),
            name,
            json!(c.checking),
        );
        assert_eq!(added["file_name"], json!(name), "{added}");
    }
    let listed: Vec<Value> =
        c.s.pending_list(&c.plan)
            .iter()
            .map(|p| p["file_name"].clone())
            .collect();
    assert_eq!(
        listed,
        names.iter().map(|n| json!(n)).collect::<Vec<_>>(),
        "the names in the list"
    );
    for (n, name) in [
        (20, json!("")),
        (21, json!("x".repeat(256))),
        (22, json!("\u{1F600}".repeat(256))),
        (23, json!(5)),
    ] {
        let res = c.s.add_pending_body(
            &c.plan,
            &json!({"file": base64(&numbered_file(n)), "file_name": name, "account_id": c.checking}),
        );
        assert_error(&res, 400, &format!("file_name {name}"));
    }
    let res = c.s.add_pending_body(
        &c.plan,
        &json!({"file": base64(&numbered_file(24)), "account_id": c.checking}),
    );
    assert_error(&res, 400, "a body with no file_name");
}

#[test]
fn spec_19_1_two_pending_imports_may_share_a_file_name() {
    let c = Ctx::new();
    c.add(&numbered_file(1), "October.ofx");
    c.add(&numbered_file(2), "October.ofx");
    assert_eq!(c.s.pending_list(&c.plan).len(), 2);
}

#[test]
fn spec_19_1_a_missing_or_bad_file_returns_400_and_adds_nothing() {
    let c = Ctx::new();
    let path = format!("/plans/{}/pending-imports", c.plan);
    let res = c.s.post(
        &path,
        &json!({"file_name": "x.ofx", "account_id": c.checking}),
    );
    assert_error(&res, 400, "a body with no file");
    let res =
        c.s.post(&path, &json!({"file": "not base64!", "file_name": "x.ofx"}));
    assert_error(&res, 400, "a file that isn't base64");
    for (what, file) in [
        ("an empty file", Vec::new()),
        ("plain text", b"hello, bank".to_vec()),
        (
            "a CSV file",
            b"Date,Amount,Name\n2026-10-05,-5.00,SHOP\n".to_vec(),
        ),
    ] {
        let res =
            c.s.pending_attempt(&c.plan, &file, "bad.ofx", json!(c.checking));
        assert_error(&res, 400, what);
    }
    assert!(
        c.s.pending_list(&c.plan).is_empty(),
        "a refused file was listed"
    );
    // A refused file leaves no fingerprint behind (19.4): the example is still accepted.
    c.add(&example_file(), "October.ofx");
}

#[test]
fn spec_19_1_a_file_the_plan_has_had_returns_409_and_adds_nothing() {
    let c = Ctx::new();
    let first = c.add(&example_file(), "October.ofx");
    let res =
        c.s.pending_attempt(&c.plan, &example_file(), "October (1).ofx", Value::Null);
    assert_error(&res, 409, "the same file again");
    assert_eq!(
        ids_of(&c.s.pending_list(&c.plan)),
        vec![id_of(&first)],
        "the list after the refusal"
    );
}

#[test]
fn spec_19_1_takes_a_body_of_up_to_16_mib() {
    let c = Ctx::new();
    // 17.6's example with a comment that brings the request body close to 16 MiB, as
    // 17.1's test of the import endpoints does.
    let target = 16 * 1024 * 1024 - 4096;
    let raw_len = (target - 200) / 4 * 3;
    let filler = raw_len - EXAMPLE_OFX.len() - "<!--  -->\n".len();
    let file = EXAMPLE_OFX.replace(
        "<OFX>\n",
        &format!("<OFX>\n<!-- {} -->\n", "x".repeat(filler)),
    );
    let body = json!({"file": base64(file.as_bytes()), "file_name": "big.ofx",
                      "account_id": c.checking})
    .to_string();
    assert!(
        body.len() > 16 * 1024 * 1024 - 8192 && body.len() < 16 * 1024 * 1024 - 1024,
        "test premise: the body is {} bytes",
        body.len()
    );
    let res =
        c.s.request_raw("POST", &format!("/plans/{}/pending-imports", c.plan), &body);
    assert_status(&res, 201, "a body just under 16 MiB");
    assert_eq!(res.json()["transaction_count"], 3, "{}", res.text());
}

#[test]
fn spec_19_1_the_file_is_kept_as_given_for_later_previews() {
    let c = Ctx::new();
    let id = id_of(&c.add(&example_file(), "October.ofx"));
    let want = c.s.preview_ok(&c.plan, &example_file());
    let res = c.s.preview_pending(&c.plan, &id);
    assert_status(&res, 200, "the preview of the pending import");
    assert_eq!(res.json(), want, "its preview, against the file's");
}

// ---- 19.2 ----

#[test]
fn spec_19_2_lists_pending_imports_oldest_first() {
    let c = Ctx::new();
    let a = c.add(&numbered_file(1), "a.ofx");
    let b = c.add(&numbered_file(2), "b.ofx");
    let d = c.add(&numbered_file(3), "c.ofx");
    assert_eq!(
        ids_of(&c.s.pending_list(&c.plan)),
        vec![id_of(&a), id_of(&b), id_of(&d)]
    );
}

#[test]
fn spec_19_2_each_listed_pending_import_has_the_fields_19_1_returns() {
    let c = Ctx::new();
    let added = c.add(&example_file(), "October.ofx");
    let listed = c.s.pending_list(&c.plan);
    assert_eq!(listed.len(), 1, "the list: {listed:?}");
    assert_matches(&listed[0], &added, "the listed pending import");
    let one = c.s.pending_get(&c.plan, &id_of(&added));
    assert_status(&one, 200, "GET one");
    assert_eq!(one.json(), listed[0], "GET one and the list agree");
}

#[test]
fn spec_19_2_neither_the_list_nor_one_pending_import_returns_the_file() {
    let c = Ctx::new();
    let added = c.add(&example_file(), "October.ofx");
    let encoded = base64(&example_file());
    let list = c.s.get(&format!("/plans/{}/pending-imports", c.plan));
    assert_status(&list, 200, "the list");
    assert!(!list.text().contains(&encoded), "the list returns the file");
    let one = c.s.pending_get(&c.plan, &id_of(&added));
    assert_status(&one, 200, "GET one");
    assert!(!one.text().contains(&encoded), "GET one returns the file");
    assert!(one.json().get("file").is_none(), "GET one has a `file`");
}

#[test]
fn spec_19_2_gets_one_pending_import_and_404s_for_others() {
    let c = Ctx::new();
    let id = id_of(&c.add(&example_file(), "October.ofx"));
    assert_status(&c.s.pending_get(&c.plan, &id), 200, "GET one");
    assert_error(&c.s.pending_get(&c.plan, MISSING), 404, "an unknown id");
    assert_error(
        &c.s.pending_get(&c.plan, "not-an-id"),
        404,
        "an id that isn't one",
    );
    let other = c.s.plan_id("Other");
    assert_error(
        &c.s.pending_get(&other, &id),
        404,
        "another plan's pending import",
    );
    assert_error(
        &c.s.get(&format!("/plans/{MISSING}/pending-imports")),
        404,
        "the list of a missing plan",
    );
}

// ---- 19.3 ----

#[test]
fn spec_19_3_an_import_given_its_pending_import_id_deletes_it() {
    let c = Ctx::new();
    let id = id_of(&c.add(&example_file(), "October.ofx"));
    let res =
        c.s.import_pending(&c.plan, &id, json!([{"account_id": c.checking}]));
    assert_status(&res, 200, "the import of the pending import");
    let stmt = res.json()["statements"][0].clone();
    assert_eq!(listed_in(&stmt, "imported").len(), 3, "{stmt}");
    assert!(
        c.s.pending_list(&c.plan).is_empty(),
        "pending imports after the import"
    );
    assert_error(
        &c.s.pending_get(&c.plan, &id),
        404,
        "the pending import after its import",
    );
    assert_eq!(c.s.transactions(&c.plan).len(), 3, "the transactions");
}

#[test]
fn spec_19_3_an_import_that_skips_every_statement_still_deletes_it() {
    let c = Ctx::new();
    let id = id_of(&c.add(&example_file(), "October.ofx"));
    let res = c.s.import_pending(&c.plan, &id, json!([null]));
    assert_status(&res, 200, "the import that skips the statement");
    assert_eq!(res.json()["statements"], json!([null]));
    assert!(c.s.pending_list(&c.plan).is_empty());
    assert!(c.s.transactions(&c.plan).is_empty());
}

#[test]
fn spec_19_3_an_import_that_fails_leaves_the_pending_import_as_it_was() {
    let c = Ctx::new();
    let id = id_of(&c.add(&example_file(), "October.ofx"));
    let res =
        c.s.import_pending(&c.plan, &id, json!([{"account_id": MISSING}]));
    assert_error(&res, 400, "an import into a missing account");
    let res = c.s.import_pending(&c.plan, &id, json!([]));
    assert_error(&res, 400, "an import with the wrong number of statements");
    assert_eq!(
        ids_of(&c.s.pending_list(&c.plan)),
        vec![id.clone()],
        "after the failed imports"
    );
    assert!(
        c.s.transactions(&c.plan).is_empty(),
        "after the failed imports"
    );
    assert_status(
        &c.s.import_pending(&c.plan, &id, json!([{"account_id": c.checking}])),
        200,
        "the import once it is right",
    );
}

#[test]
fn spec_19_3_a_preview_leaves_the_pending_import_as_it_was() {
    let c = Ctx::new();
    let id = id_of(&c.add(&example_file(), "October.ofx"));
    let before = (c.s.pending_list(&c.plan), c.s.plan_snapshot(&c.plan));
    assert_status(&c.s.preview_pending(&c.plan, &id), 200, "the preview");
    assert_status(
        &c.s.dry_run_pending(&c.plan, &id, json!([{"account_id": c.checking}])),
        200,
        "the dry run",
    );
    assert_eq!(
        (c.s.pending_list(&c.plan), c.s.plan_snapshot(&c.plan)),
        before,
        "after the previews"
    );
}

#[test]
fn spec_19_3_dismissing_deletes_the_pending_import_and_changes_nothing_else() {
    let c = Ctx::new();
    let id = id_of(&c.add(&example_file(), "October.ofx"));
    let other = id_of(&c.add(&numbered_file(1), "other.ofx"));
    let before = c.s.plan_snapshot(&c.plan);
    let res = c.s.dismiss_pending(&c.plan, &id);
    assert_status(&res, 204, "DELETE");
    assert!(res.body.is_empty(), "a 204 has a body");
    assert_eq!(
        c.s.plan_snapshot(&c.plan),
        before,
        "the plan after dismissing"
    );
    assert_eq!(
        ids_of(&c.s.pending_list(&c.plan)),
        vec![other],
        "the other pending import"
    );
    assert_error(
        &c.s.pending_get(&c.plan, &id),
        404,
        "the dismissed pending import",
    );
}

#[test]
fn spec_19_3_dismissing_a_pending_import_that_is_not_there_returns_404() {
    let c = Ctx::new();
    let id = id_of(&c.add(&example_file(), "October.ofx"));
    let other = c.s.plan_id("Other");
    assert_error(&c.s.dismiss_pending(&c.plan, MISSING), 404, "an unknown id");
    assert_error(
        &c.s.dismiss_pending(&other, &id),
        404,
        "another plan's pending import",
    );
    assert_eq!(
        ids_of(&c.s.pending_list(&c.plan)),
        vec![id],
        "after the refused DELETEs"
    );
}

#[test]
fn spec_19_3_an_import_given_the_file_instead_leaves_the_pending_import() {
    let c = Ctx::new();
    let id = id_of(&c.add(&example_file(), "October.ofx"));
    let res = c.s.import(
        &c.plan,
        &example_file(),
        json!([{"account_id": c.checking}]),
    );
    assert_status(&res, 200, "the import given the file");
    assert_eq!(
        ids_of(&c.s.pending_list(&c.plan)),
        vec![id],
        "the pending import after the import of its file"
    );
}

// ---- 19.5 ----

#[test]
fn spec_19_5_deleting_an_account_clears_the_account_id_of_its_pending_imports() {
    let c = Ctx::new();
    let savings = id_of(&c.s.add_account(&c.plan, "Savings", "savings", 0));
    let a = c.add(&numbered_file(1), "a.ofx");
    let b =
        c.s.add_pending(&c.plan, &numbered_file(2), "b.ofx", json!(savings));
    let none =
        c.s.add_pending(&c.plan, &numbered_file(3), "c.ofx", Value::Null);
    assert_status(
        &c.s.delete(&format!("/plans/{}/accounts/{}", c.plan, c.checking)),
        204,
        "DELETE Checking",
    );
    let listed = c.s.pending_list(&c.plan);
    assert_eq!(
        ids_of(&listed),
        vec![id_of(&a), id_of(&b), id_of(&none)],
        "the pending imports after the deletion"
    );
    assert!(listed[0]["account_id"].is_null(), "{}", listed[0]);
    assert_eq!(listed[1]["account_id"], json!(savings), "{}", listed[1]);
    assert!(listed[2]["account_id"].is_null(), "{}", listed[2]);
}

#[test]
fn spec_19_5_a_refused_account_deletion_changes_no_pending_import() {
    let c = Ctx::new();
    c.s.import_into(&c.plan, &example_file(), &c.checking);
    c.add(&numbered_file(1), "a.ofx");
    let before = c.s.pending_list(&c.plan);
    assert_error(
        &c.s.delete(&format!("/plans/{}/accounts/{}", c.plan, c.checking)),
        409,
        "DELETE of an account with transactions",
    );
    assert_eq!(
        c.s.pending_list(&c.plan),
        before,
        "the pending imports after the refused deletion"
    );
}

// ---- 3.4 on the paths section 19 adds ----

#[test]
fn spec_3_4_pending_import_paths_return_405_for_methods_they_do_not_define() {
    let c = Ctx::new();
    let id = id_of(&c.add(&example_file(), "October.ofx"));
    let list = format!("/plans/{}/pending-imports", c.plan);
    let one = format!("{list}/{id}");
    for method in ["PATCH", "PUT", "DELETE"] {
        let body = (method != "DELETE").then(|| b"{}".to_vec());
        assert_error(
            &c.s.request_bytes(method, &list, body),
            405,
            &format!("{method} {list}"),
        );
    }
    for method in ["PATCH", "PUT", "POST"] {
        let body = (method != "POST").then(|| b"{}".to_vec());
        assert_error(
            &c.s.request_bytes(method, &one, body),
            405,
            &format!("{method} {one}"),
        );
    }
    for path in [&list, &one] {
        let res = c.s.head(path);
        assert_status(&res, 200, &format!("HEAD {path}"));
        assert!(res.body.is_empty(), "HEAD {path} has a body");
    }
}

#[test]
fn spec_3_4_pending_import_paths_return_404_for_a_missing_plan() {
    let c = Ctx::new();
    let list = format!("/plans/{MISSING}/pending-imports");
    assert_error(&c.s.get(&list), 404, "GET of a missing plan's list");
    assert_error(
        &c.s.post(&list, &json!({"file": "", "file_name": "x"})),
        404,
        "POST to a missing plan's list",
    );
    assert_error(
        &c.s.get(&format!("{list}/{MISSING}")),
        404,
        "GET of a pending import in a missing plan",
    );
    assert_error(
        &c.s.dismiss_pending(MISSING, MISSING),
        404,
        "DELETE in a missing plan",
    );
}

#[test]
fn spec_3_4_a_pending_import_body_must_be_a_json_object() {
    let c = Ctx::new();
    let path = format!("/plans/{}/pending-imports", c.plan);
    for body in ["", "[]", "null", "\"file\"", "{\"file\": "] {
        assert_error(
            &c.s.request_raw("POST", &path, body),
            400,
            &format!("POST with body {body:?}"),
        );
    }
    assert!(c.s.pending_list(&c.plan).is_empty());
}

#[test]
fn spec_19_1_a_null_file_or_file_name_returns_400_and_adds_nothing() {
    let c = Ctx::new();
    let path = format!("/plans/{}/pending-imports", c.plan);
    let file = base64(&example_file());
    for (what, body) in [
        (
            "a null file",
            json!({"file": null, "file_name": "x.ofx", "account_id": c.checking}),
        ),
        (
            "a null file_name",
            json!({"file": file, "file_name": null, "account_id": c.checking}),
        ),
    ] {
        assert_error(&c.s.post(&path, &body), 400, what);
    }
    assert!(
        c.s.pending_list(&c.plan).is_empty(),
        "a refused pending import was listed"
    );
    // No fingerprint was left behind (19.4): the example is still accepted.
    c.add(&example_file(), "October.ofx");
}

#[test]
fn spec_3_4_a_missing_account_returns_400_before_the_409_for_a_repeated_file() {
    let c = Ctx::new();
    c.add(&example_file(), "October.ofx");
    let res = c.s.pending_attempt(
        &c.plan,
        &example_file(),
        "October (1).ofx",
        json!(MISSING),
    );
    assert_error(
        &res,
        400,
        "a file the plan has had, for an account the plan doesn't have",
    );
    assert_eq!(
        c.s.pending_list(&c.plan).len(),
        1,
        "the list after the refusal"
    );
}

#[test]
fn spec_3_5_pending_import_ids_are_lowercase_v4_uuids_never_reused() {
    let c = Ctx::new();
    let first = id_of(&c.add(&numbered_file(1), "a.ofx"));
    assert!(
        is_lowercase_v4_uuid(&first),
        "{first:?} isn't a lowercase version 4 UUID"
    );
    assert_status(
        &c.s.dismiss_pending(&c.plan, &first),
        204,
        "the dismissal",
    );
    let second = id_of(&c.add(&numbered_file(2), "b.ofx"));
    assert!(
        is_lowercase_v4_uuid(&second),
        "{second:?} isn't a lowercase version 4 UUID"
    );
    assert_status(
        &c.s.import_pending(&c.plan, &second, json!([{"account_id": c.checking}])),
        200,
        "the import of the second pending import",
    );
    let third = id_of(&c.add(&numbered_file(3), "c.ofx"));
    assert!(
        is_lowercase_v4_uuid(&third),
        "{third:?} isn't a lowercase version 4 UUID"
    );
    assert!(
        first != second && second != third && first != third,
        "ids reused: {first}, {second}, {third}"
    );
}
