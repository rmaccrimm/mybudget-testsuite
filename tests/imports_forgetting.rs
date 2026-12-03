//! SPEC 17.9's forgetting rule: deleting a transaction forgets its import id in its account
//! unless another transaction there still has it, and an import id stays had while a
//! transaction holds it. Each case is one way a server could forget too little or too much.
//! 17.16's preview is checked against the import that follows it.

use mybudget_testsuite::*;

/// A plan with empty accounts, made fresh for each case.
struct Ctx {
    s: Server,
    plan: String,
}

impl Ctx {
    fn new() -> Ctx {
        let s = Server::start();
        let plan = s.plan_id("Household");
        Ctx { s, plan }
    }

    /// A new empty checking account named `name`; returns its id.
    fn account(&self, name: &str) -> String {
        id_of(&self.s.add_account(&self.plan, name, "checking", 0))
    }

    /// Imports `trns` as one bank statement into `account`; returns the statement's entry.
    fn import(&self, account: &str, trns: &str) -> Value {
        self.s.import_into(&self.plan, &bank_file(trns), account)
    }

    /// Creates a transaction by hand in `account`; returns it.
    fn hand(&self, account: &str, date: &str, amount: i64) -> Value {
        self.s.create_transaction(
            &self.plan,
            &json!({"account_id": account, "date": date, "amount": amount}),
        )
    }

    /// Deletes the transaction `id`, asserting `204`.
    fn delete(&self, id: &str) {
        assert_status(&self.s.delete_transaction(&self.plan, id), 204, "DELETE");
    }
}

/// The ids of a statement's `matched` transactions.
fn matched_ids(stmt: &Value) -> Vec<String> {
    ids_of(&listed_in(stmt, "matched"))
}

/// A statement's duplicates as (bank import id, transaction id) pairs, sorted.
fn dup_pairs(stmt: &Value) -> Vec<(Value, Value)> {
    let mut pairs: Vec<(Value, Value)> = listed_in(stmt, "duplicates")
        .iter()
        .map(|d| (d["id"].clone(), d["transaction_id"].clone()))
        .collect();
    pairs.sort_by_key(|(id, _)| id.to_string());
    pairs
}

/// A duplicate pair: bank import id `id` and the transaction `txn` it duplicates.
fn dup(id: &str, txn: &Value) -> (Value, Value) {
    (json!(id), txn["id"].clone())
}

/// A transfer of 50.00 from Checking to Savings on 2026-10-05, and Savings' bank transaction
/// `U` (+5.00 on 2026-10-06), which matches Savings' half (17.10). Returns Checking's half and
/// Savings' half's id.
fn transfer_with_matched_savings_half(b: &Budget, s: &Server) -> (Value, String) {
    let out = s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -5000,
                "payee_id": b.savings.payee}),
    );
    let in_id = str_field(&out, "transfer_transaction_id");
    let stmt = s.import_into(
        &b.plan,
        &bank_file(&trn("U", "20261006", "5.00", "XFER IN")),
        &b.savings.id,
    );
    assert_eq!(
        matched_ids(&stmt),
        vec![in_id.clone()],
        "test premise: {stmt}"
    );
    (out, in_id)
}

#[test]
fn spec_17_9_deleting_a_transfer_half_forgets_the_import_id_of_the_other_half() {
    let s = Server::start();
    let b = Budget::new(&s);
    let (out, in_id) = transfer_with_matched_savings_half(&b, &s);
    assert_status(
        &s.delete_transaction(&b.plan, &id_of(&out)),
        204,
        "DELETE Checking's half",
    );
    // Deleting either half deletes both (9.6), so Savings' half, which held U, is gone.
    assert_status(
        &s.get_transaction(&b.plan, &in_id),
        404,
        "Savings' half after deleting the other",
    );
    // Nothing in Savings holds U any more, so U is created again rather than skipped.
    let stmt = s.import_into(
        &b.plan,
        &bank_file(&trn("U", "20261006", "5.00", "XFER IN")),
        &b.savings.id,
    );
    assert_matches(
        &stmt,
        &json!({"imported": [{"account_id": b.savings.id, "import": {"id": "U", "matched": false}}],
                "matched": [], "duplicates": []}),
        "U into Savings after the transfer's other half was deleted",
    );
}

#[test]
fn spec_17_9_changing_a_transfers_payee_to_null_forgets_the_import_id_of_the_deleted_half() {
    let s = Server::start();
    let b = Budget::new(&s);
    let (out, in_id) = transfer_with_matched_savings_half(&b, &s);
    // Changing the payee to null deletes the other half (9.5).
    s.patch_transaction_ok(&b.plan, &id_of(&out), &json!({"payee_id": null}));
    assert_status(
        &s.get_transaction(&b.plan, &in_id),
        404,
        "Savings' half after its partner's payee became null",
    );
    let stmt = s.import_into(
        &b.plan,
        &bank_file(&trn("U", "20261006", "5.00", "XFER IN")),
        &b.savings.id,
    );
    assert_matches(
        &stmt,
        &json!({"imported": [{"account_id": b.savings.id, "import": {"id": "U", "matched": false}}],
                "matched": [], "duplicates": []}),
        "U into Savings after the transfer's payee was cleared",
    );
}

#[test]
fn spec_17_9_deleting_a_transaction_forgets_its_id_only_in_its_own_account() {
    let c = Ctx::new();
    let (a, b) = (c.account("A"), c.account("B"));
    let trns = trn("M", "20261005", "-3.00", "X");
    let made_a = listed_in(&c.import(&a, &trns), "imported");
    let made_b = listed_in(&c.import(&b, &trns), "imported");
    assert_eq!(made_a.len(), 1, "test premise: M into A");
    assert_eq!(made_b.len(), 1, "test premise: M into B");
    c.delete(&id_of(&made_a[0]));
    // A forgot M, so it's created there again; B still holds M, so it's a duplicate there.
    let stmt_a = c.import(&a, &trns);
    assert_matches(
        &stmt_a,
        &json!({"imported": [{"import": {"id": "M", "matched": false}}]}),
        "M into A after A's holder was deleted",
    );
    assert!(dup_pairs(&stmt_a).is_empty(), "{stmt_a}");
    let stmt_b = c.import(&b, &trns);
    assert_eq!(
        dup_pairs(&stmt_b),
        vec![dup("M", &made_b[0])],
        "M into B: {stmt_b}"
    );
    assert!(listed_in(&stmt_b, "imported").is_empty(), "{stmt_b}");
}

#[test]
fn spec_17_9_deleting_a_transaction_that_was_unmatched_keeps_the_id_the_new_one_holds() {
    let c = Ctx::new();
    let a = c.account("A");
    let hand = c.hand(&a, "2026-10-05", -5000);
    let stmt = c.import(&a, &trn("M", "20261005", "-5.00", ""));
    assert_eq!(
        matched_ids(&stmt),
        vec![id_of(&hand)],
        "test premise: {stmt}"
    );
    let res = c.s.unmatch(&c.plan, &id_of(&hand));
    assert_status(&res, 200, "unmatch");
    let created = res.json()["imported"].clone();
    // The hand-entered transaction holds nothing once unmatched, so deleting it forgets
    // nothing: the transaction unmatch created still holds M (17.14).
    c.delete(&id_of(&hand));
    let stmt = c.import(&a, &trn("M", "20261005", "-5.00", ""));
    assert_eq!(dup_pairs(&stmt), vec![dup("M", &created)], "{stmt}");
    assert!(listed_in(&stmt, "imported").is_empty(), "{stmt}");
    assert!(matched_ids(&stmt).is_empty(), "{stmt}");
}

#[test]
fn spec_17_9_a_forgotten_import_id_stays_forgotten_after_a_restart() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let plan = s.plan_id("Household");
    let a = id_of(&s.add_account(&plan, "Checking", "checking", 0));
    let trns = trn("F1", "20261005", "-1.00", "ONE") + &trn("F2", "20261020", "-2.00", "TWO");
    let made = listed_in(&s.import_into(&plan, &bank_file(&trns), &a), "imported");
    assert_eq!(made.len(), 2, "test premise");
    assert_status(
        &s.delete_transaction(&plan, &id_of(&made[0])),
        204,
        "DELETE F1's transaction",
    );
    s.restart();
    let stmt = s.import_into(&plan, &bank_file(&trns), &a);
    assert_matches(
        &stmt,
        &json!({"imported": [{"import": {"id": "F1", "matched": false}}],
                "duplicates": [{"id": "F2", "transaction_id": made[1]["id"]}]}),
        "importing again after a restart, F1 forgotten before it",
    );
}

#[test]
fn spec_17_9_a_deleted_imported_transaction_is_no_longer_a_second_check_candidate() {
    let c = Ctx::new();
    let a = c.account("A");
    let made = listed_in(
        &c.import(&a, &trn("OLD", "20261005", "-5.00", "")),
        "imported",
    );
    assert_eq!(made.len(), 1, "test premise");
    c.delete(&id_of(&made[0]));
    // Nothing in the account is imported or matched now, so the second check finds nothing,
    // though NEW's amount and date are within 2 days of the deleted transaction's.
    let stmt = c.import(&a, &trn("NEW", "20261006", "-5.00", ""));
    assert!(dup_pairs(&stmt).is_empty(), "{stmt}");
    assert_matches(
        &stmt,
        &json!({"imported": [{"import": {"id": "NEW", "matched": false}}]}),
        "NEW after OLD was deleted",
    );
}

#[test]
fn spec_17_9_editing_an_imported_transaction_keeps_its_import_id() {
    let c = Ctx::new();
    let a = c.account("A");
    let made = listed_in(
        &c.import(&a, &trn("F1", "20261005", "-5.00", "")),
        "imported",
    );
    assert_eq!(made.len(), 1, "test premise");
    c.s.patch_transaction_ok(
        &c.plan,
        &id_of(&made[0]),
        &json!({"date": "2026-10-20", "amount": -7000, "memo": "edited"}),
    );
    // Only deleting forgets an id, so F1 is still had: a duplicate of the edited transaction.
    let stmt = c.import(&a, &trn("F1", "20261005", "-5.00", ""));
    assert_eq!(dup_pairs(&stmt), vec![dup("F1", &made[0])], "{stmt}");
    assert!(listed_in(&stmt, "imported").is_empty(), "{stmt}");
    assert!(matched_ids(&stmt).is_empty(), "{stmt}");
}

#[test]
fn spec_17_16_a_preview_after_a_deletion_gives_the_outcome_the_import_then_gives() {
    let c = Ctx::new();
    let a = c.account("A");
    let trns = trn("F1", "20261005", "-1.00", "ONE") + &trn("F2", "20261020", "-2.00", "TWO");
    let made = listed_in(&c.import(&a, &trns), "imported");
    assert_eq!(made.len(), 2, "test premise");
    c.delete(&id_of(&made[0]));
    let body =
        c.s.dry_run_ok(&c.plan, &bank_file(&trns), json!([{"account_id": a}]));
    let outcomes = outcomes_of(&body["statements"][0]);
    assert_eq!(outcomes.len(), 2, "{body}");
    assert_matches(
        &outcomes[0],
        &json!({"status": "new", "transaction_id": null}),
        "F1 after its transaction was deleted",
    );
    assert_matches(
        &outcomes[1],
        &json!({"status": "duplicate", "transaction_id": made[1]["id"]}),
        "F2, which still has its transaction",
    );
    // The import then does what the preview said.
    let stmt = c.import(&a, &trns);
    assert_matches(
        &stmt,
        &json!({"imported": [{"import": {"id": "F1", "matched": false}}]}),
        "F1 when imported after the preview",
    );
    assert_eq!(dup_pairs(&stmt), vec![dup("F2", &made[1])], "{stmt}");
}

#[test]
fn spec_17_9_deleting_a_transfer_half_forgets_the_import_id_of_a_matched_other_half() {
    let s = Server::start();
    let b = Budget::new(&s);
    // This time the matched half is Checking's, and the one deleted is Savings'.
    let out = s.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -5000,
                "payee_id": b.savings.payee}),
    );
    let in_id = str_field(&out, "transfer_transaction_id");
    let stmt = s.import_into(
        &b.plan,
        &bank_file(&trn("V", "20261006", "-5.00", "XFER OUT")),
        &b.checking.id,
    );
    assert_eq!(
        matched_ids(&stmt),
        vec![id_of(&out)],
        "test premise: {stmt}"
    );
    assert_status(
        &s.delete_transaction(&b.plan, &in_id),
        204,
        "DELETE Savings' half",
    );
    // Deleting either half deletes both (9.6), so Checking's half, which held V, is gone.
    assert_status(
        &s.get_transaction(&b.plan, &id_of(&out)),
        404,
        "Checking's half after deleting the other",
    );
    let stmt = s.import_into(
        &b.plan,
        &bank_file(&trn("V", "20261006", "-5.00", "XFER OUT")),
        &b.checking.id,
    );
    assert_matches(
        &stmt,
        &json!({"imported": [{"account_id": b.checking.id, "import": {"id": "V", "matched": false}}],
                "matched": [], "duplicates": []}),
        "V into Checking after the transfer's other half was deleted",
    );
}

#[test]
fn spec_17_9_changing_a_transfers_payee_to_another_account_forgets_the_deleted_half_id() {
    let s = Server::start();
    let b = Budget::new(&s);
    let (out, in_id) = transfer_with_matched_savings_half(&b, &s);
    // Changing the payee to another account's transfer payee deletes the other half and
    // creates a new one in that account (9.5).
    s.patch_transaction_ok(&b.plan, &id_of(&out), &json!({"payee_id": b.wallet.payee}));
    assert_status(
        &s.get_transaction(&b.plan, &in_id),
        404,
        "Savings' half after its partner moved to Wallet",
    );
    let stmt = s.import_into(
        &b.plan,
        &bank_file(&trn("U", "20261006", "5.00", "XFER IN")),
        &b.savings.id,
    );
    assert_matches(
        &stmt,
        &json!({"imported": [{"account_id": b.savings.id, "import": {"id": "U", "matched": false}}],
                "matched": [], "duplicates": []}),
        "U into Savings after the transfer moved to Wallet",
    );
}

#[test]
fn spec_17_9_a_generated_import_id_is_forgotten_with_its_transaction() {
    let c = Ctx::new();
    let a = c.account("A");
    let row = trn("", "20261005", "-3.00", "");
    let made = listed_in(&c.import(&a, &row), "imported");
    assert_eq!(made.len(), 1, "test premise");
    assert_matches(
        &made[0],
        &json!({"import": {"id": "-3000:2026-10-05:1"}}),
        "test premise: the generated id",
    );
    c.delete(&id_of(&made[0]));
    let stmt = c.import(&a, &row);
    assert_matches(
        &stmt,
        &json!({"imported": [{"import": {"id": "-3000:2026-10-05:1", "matched": false}}],
                "duplicates": []}),
        "the same row after its transaction was deleted",
    );
}

#[test]
fn spec_17_9_after_a_deletion_a_repeated_import_id_is_a_duplicate_of_the_new_transaction() {
    let c = Ctx::new();
    let a = c.account("A");
    let made = listed_in(
        &c.import(&a, &trn("F1", "20261005", "-1.00", "ONE")),
        "imported",
    );
    assert_eq!(made.len(), 1, "test premise");
    c.delete(&id_of(&made[0]));
    let trns = trn("F1", "20261005", "-1.00", "ONE") + &trn("F1", "20261025", "-9.00", "AGAIN");
    let stmt = c.import(&a, &trns);
    let created = listed_in(&stmt, "imported");
    assert_eq!(created.len(), 1, "{stmt}");
    assert_eq!(dup_pairs(&stmt), vec![dup("F1", &created[0])], "{stmt}");
}
