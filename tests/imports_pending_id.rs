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
