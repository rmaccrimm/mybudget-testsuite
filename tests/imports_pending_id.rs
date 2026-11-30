//! SPEC 17.1 and 17.7 for `pending_import_id`: the preview and the import take the file of one
//! of the plan's pending imports (19) in place of `file`, and exactly one of the two.

use mybudget_testsuite::*;

/// A server with a plan named Household holding Checking, and a pending import of the
/// example for Checking.
struct Ctx {
    s: Server,
    plan: String,
    checking: String,
    pending: String,
}

impl Ctx {
    fn new() -> Ctx {
        let s = Server::start();
        let plan = s.plan_id("Household");
        let checking = id_of(&s.add_account(&plan, "Checking", "checking", 0));
        let pending = id_of(&s.add_pending(&plan, &example_file(), "October.ofx", json!(checking)));
        Ctx {
            s,
            plan,
            checking,
            pending,
        }
    }

    fn previews(&self) -> String {
        format!("/plans/{}/imports/preview", self.plan)
    }

    fn imports(&self) -> String {
        format!("/plans/{}/imports", self.plan)
    }
}

const MISSING: &str = "3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37";

#[test]
fn spec_17_1_the_preview_reads_a_pending_import_as_its_file() {
    let c = Ctx::new();
    let want = c.s.preview_ok(&c.plan, &example_file());
    let res = c.s.preview_pending(&c.plan, &c.pending);
    assert_status(&res, 200, "the preview by pending_import_id");
    assert_eq!(res.json(), want, "the preview of its file");
}

#[test]
fn spec_17_1_a_body_with_neither_file_nor_pending_import_id_returns_400() {
    // No pending import: this test only needs an account.
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = id_of(&s.add_account(&plan, "Checking", "checking", 0));
    let c = Ctx {
        s,
        plan,
        checking,
        pending: String::new(),
    };
    let entry = json!([{ "account_id": c.checking }]);
    assert_error(
        &c.s.post(&c.previews(), &json!({})),
        400,
        "a preview with no input",
    );
    assert_error(
        &c.s.post(&c.previews(), &json!({"statements": entry})),
        400,
        "a preview of statements alone",
    );
    assert_error(
        &c.s.post(&c.imports(), &json!({"statements": entry})),
        400,
        "an import without file or pending_import_id",
    );
    assert!(
        c.s.transactions(&c.plan).is_empty(),
        "the refused import created transactions"
    );
}

#[test]
fn spec_17_1_exactly_one_of_file_and_pending_import_id_may_be_given() {
    let c = Ctx::new();
    let entry = json!([{ "account_id": c.checking }]);
    assert_error(
        &c.s.post(
            &c.previews(),
            &json!({"file": base64(&example_file()), "pending_import_id": c.pending}),
        ),
        400,
        "a preview given both",
    );
    assert_error(
        &c.s.post(
            &c.imports(),
            &json!({"file": base64(&example_file()), "pending_import_id": c.pending,
                    "statements": entry}),
        ),
        400,
        "an import given both",
    );
    assert!(
        c.s.transactions(&c.plan).is_empty(),
        "the refused import created transactions"
    );
    assert_eq!(
        ids_of(&c.s.pending_list(&c.plan)),
        vec![c.pending.clone()],
        "the pending import after the refused requests"
    );
}

#[test]
fn spec_17_1_a_pending_import_id_must_be_one_of_the_plans_pending_imports() {
    let c = Ctx::new();
    let other = c.s.plan_id("Other");
    let other_pending =
        id_of(&c.s.add_pending(&other, &numbered_file(7), "elsewhere.ofx", Value::Null));
    let entry = json!([{ "account_id": c.checking }]);
    for id in [
        json!(MISSING),
        json!(other_pending),
        json!(5),
        json!(""),
        json!([c.pending.clone()]),
        json!(c.pending.to_uppercase()),
    ] {
        assert_error(
            &c.s.post(&c.previews(), &json!({ "pending_import_id": id })),
            400,
            &format!("a preview of pending_import_id {id}"),
        );
        assert_error(
            &c.s.post(
                &c.imports(),
                &json!({"pending_import_id": id, "statements": entry}),
            ),
            400,
            &format!("an import of pending_import_id {id}"),
        );
    }
    assert!(c.s.transactions(&c.plan).is_empty());
    assert_eq!(
        ids_of(&c.s.pending_list(&c.plan)),
        vec![c.pending.clone()],
        "the pending import after the refused requests"
    );
}

#[test]
fn spec_17_7_the_statement_options_apply_to_a_pending_import() {
    let c = Ctx::new();
    // A statement whose MEMO holds the merchant, as some banks write it, and whose amount is
    // positive for spending.
    let file = bank_file(&trn_memo(
        "S1",
        "20261005",
        "5.00",
        "REF 123",
        "CORNER SHOP",
    ));
    let id = id_of(&c.s.add_pending(&c.plan, &file, "spend.ofx", json!(c.checking)));
    let res = c.s.import_pending(
        &c.plan,
        &id,
        json!([{"account_id": c.checking, "swap_payee_memo": true, "invert_amounts": true}]),
    );
    assert_status(&res, 200, "the import of the pending import");
    let imported = listed_in(&res.json()["statements"][0], "imported");
    assert_eq!(imported.len(), 1, "{}", res.text());
    let txn = &imported[0];
    assert_eq!(txn["amount"], -5000, "{txn}");
    assert_eq!(
        txn["payee_id"],
        json!(payee_named(&c.s, &c.plan, "CORNER SHOP")),
        "{txn}"
    );
    assert_eq!(txn["memo"], "REF 123", "{txn}");
}

#[test]
fn spec_17_1_a_null_file_or_pending_import_id_is_present_and_refused() {
    let c = Ctx::new();
    let entry = json!([{ "account_id": c.checking }]);
    let file = base64(&example_file());
    let cases = [
        ("a preview with file null", c.previews(), json!({"file": null})),
        (
            "a preview with pending_import_id null",
            c.previews(),
            json!({"pending_import_id": null}),
        ),
        (
            "a preview with a null pending_import_id beside file",
            c.previews(),
            json!({"file": file, "pending_import_id": null}),
        ),
        (
            "an import with file null",
            c.imports(),
            json!({"file": null, "statements": entry.clone()}),
        ),
        (
            "an import with pending_import_id null",
            c.imports(),
            json!({"pending_import_id": null, "statements": entry.clone()}),
        ),
        (
            "an import with file null beside pending_import_id",
            c.imports(),
            json!({"file": null, "pending_import_id": c.pending, "statements": entry.clone()}),
        ),
    ];
    for (what, path, body) in cases {
        assert_error(&c.s.post(&path, &body), 400, what);
    }
    assert!(
        c.s.transactions(&c.plan).is_empty(),
        "a refused import created transactions"
    );
    assert_eq!(
        ids_of(&c.s.pending_list(&c.plan)),
        vec![c.pending.clone()],
        "the pending import after the refused requests"
    );
}

#[test]
fn spec_17_1_file_and_pending_import_id_must_be_of_the_right_type() {
    let c = Ctx::new();
    let entry = json!([{ "account_id": c.checking }]);
    for (what, body) in [
        (
            "a file that is a number",
            json!({"file": 5, "statements": entry.clone()}),
        ),
        (
            "a file that is an array",
            json!({"file": [base64(&example_file())], "statements": entry.clone()}),
        ),
        (
            "a pending_import_id that is a number",
            json!({"pending_import_id": 5, "statements": entry.clone()}),
        ),
        (
            "a pending_import_id that is an object",
            json!({"pending_import_id": {"id": c.pending}, "statements": entry.clone()}),
        ),
    ] {
        assert_error(
            &c.s.post(&c.imports(), &body),
            400,
            &format!("an import with {what}"),
        );
        assert_error(
            &c.s.post(&c.previews(), &body),
            400,
            &format!("a preview with {what}"),
        );
    }
    assert!(
        c.s.transactions(&c.plan).is_empty(),
        "a refused import created transactions"
    );
    assert_eq!(
        ids_of(&c.s.pending_list(&c.plan)),
        vec![c.pending.clone()],
        "the pending import after the refused requests"
    );
}

#[test]
fn spec_17_1_a_pending_import_id_that_is_no_longer_pending_returns_400() {
    let c = Ctx::new();
    let entry = json!([{ "account_id": c.checking }]);
    // Dismissed (19.3): it is no longer one of the plan's pending imports.
    let dismissed = id_of(&c.s.add_pending(
        &c.plan,
        &numbered_file(3),
        "gone.ofx",
        json!(c.checking),
    ));
    assert_status(
        &c.s.dismiss_pending(&c.plan, &dismissed),
        204,
        "the dismissal",
    );
    assert_error(
        &c.s.preview_pending(&c.plan, &dismissed),
        400,
        "a preview of a dismissed pending import",
    );
    assert_error(
        &c.s.import_pending(&c.plan, &dismissed, entry.clone()),
        400,
        "an import of a dismissed pending import",
    );
    // Imported (19.3): the import deleted it.
    assert_status(
        &c.s.import_pending(&c.plan, &c.pending, entry.clone()),
        200,
        "the import of the example",
    );
    let before = c.s.transactions(&c.plan).len();
    assert_error(
        &c.s.preview_pending(&c.plan, &c.pending),
        400,
        "a preview of an imported pending import",
    );
    assert_error(
        &c.s.import_pending(&c.plan, &c.pending, entry),
        400,
        "an import of an imported pending import",
    );
    assert_eq!(
        c.s.transactions(&c.plan).len(),
        before,
        "a refused import created transactions"
    );
}
