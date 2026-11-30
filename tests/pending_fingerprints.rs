//! SPEC 19.4: a plan's file fingerprints (the SHA-256 of a file's bytes), which keep it from
//! taking the same file twice, however the file came in. Only adding a pending import
//! refuses a file for its fingerprint (19.1); an import never does.

use mybudget_testsuite::*;

/// A server with a plan named Household holding Checking.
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

    /// Tries to add the example file as a pending import, whatever the outcome.
    fn try_add_example(&self) -> Response {
        self.s.pending_attempt(
            &self.plan,
            &example_file(),
            "October.ofx",
            json!(self.checking),
        )
    }
}

const MISSING: &str = "3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37";

#[test]
fn spec_19_4_the_fingerprint_is_the_sha256_of_the_bytes_as_given() {
    let c = Ctx::new();
    let bom = [b"\xEF\xBB\xBF".as_slice(), &example_file()[..]].concat();
    let leading_newline = [b"\n".as_slice(), &example_file()[..]].concat();
    for (what, file) in [
        ("the example", example_file()),
        ("the example with a byte order mark", bom),
        (
            "the example with a newline before its header",
            leading_newline,
        ),
    ] {
        let added = c.s.add_pending(&c.plan, &file, what, json!(c.checking));
        assert_eq!(
            added["sha256"],
            json!(sha256_hex(&file)),
            "the fingerprint of {what}"
        );
    }
}

#[test]
fn spec_19_4_a_failed_import_records_no_fingerprint() {
    let c = Ctx::new();
    let res =
        c.s.import(&c.plan, &example_file(), json!([{"account_id": MISSING}]));
    assert_error(&res, 400, "an import into a missing account");
    assert_status(
        &c.try_add_example(),
        201,
        "the example as pending afterwards",
    );
}

#[test]
fn spec_19_4_an_import_that_skips_every_statement_records_the_fingerprint() {
    let c = Ctx::new();
    assert_status(
        &c.s.import(&c.plan, &example_file(), json!([null])),
        200,
        "an import that skips the statement",
    );
    assert_error(
        &c.try_add_example(),
        409,
        "the example as pending afterwards",
    );
}

#[test]
fn spec_19_4_an_import_of_a_file_records_its_fingerprint() {
    let c = Ctx::new();
    c.s.import_into(&c.plan, &example_file(), &c.checking);
    assert_error(
        &c.try_add_example(),
        409,
        "the example as pending afterwards",
    );
    assert!(
        c.s.pending_list(&c.plan).is_empty(),
        "a refused file was listed"
    );
}

#[test]
fn spec_19_4_a_preview_records_no_fingerprint() {
    let c = Ctx::new();
    c.s.preview_ok(&c.plan, &example_file());
    assert_status(
        &c.s.dry_run(
            &c.plan,
            &example_file(),
            json!([{"account_id": c.checking}]),
        ),
        200,
        "the dry run",
    );
    assert_status(
        &c.try_add_example(),
        201,
        "the example as pending after previews",
    );
}

#[test]
fn spec_19_4_a_dismissed_pending_import_keeps_its_fingerprint() {
    let c = Ctx::new();
    let id = id_of(&c.s.add_pending(&c.plan, &example_file(), "October.ofx", json!(c.checking)));
    assert_status(&c.s.dismiss_pending(&c.plan, &id), 204, "the dismissal");
    assert_error(&c.try_add_example(), 409, "the example after its dismissal");
}

#[test]
fn spec_19_4_an_imported_pending_import_keeps_its_fingerprint() {
    let c = Ctx::new();
    let id = id_of(&c.s.add_pending(&c.plan, &numbered_file(1), "one.ofx", json!(c.checking)));
    assert_status(
        &c.s.import_pending(&c.plan, &id, json!([{"account_id": c.checking}])),
        200,
        "the import of the pending import",
    );
    assert_error(
        &c.s.pending_attempt(
            &c.plan,
            &numbered_file(1),
            "one again.ofx",
            json!(c.checking),
        ),
        409,
        "the same file after its import",
    );
}

#[test]
fn spec_19_4_fingerprints_outlive_the_transactions_and_accounts_they_came_with() {
    let c = Ctx::new();
    c.s.import_into(&c.plan, &example_file(), &c.checking);
    for t in c.s.transactions(&c.plan) {
        assert_status(
            &c.s.delete_transaction(&c.plan, &id_of(&t)),
            204,
            "DELETE of an imported transaction",
        );
    }
    assert_status(
        &c.s.delete(&format!("/plans/{}/accounts/{}", c.plan, c.checking)),
        204,
        "DELETE of the account",
    );
    // The account is gone, so the file comes with none: 3.4 would refuse a deleted account
    // before 19.1 checks the fingerprint.
    assert_error(
        &c.s.pending_attempt(&c.plan, &example_file(), "October (1).ofx", Value::Null),
        409,
        "the example after its account is gone",
    );
}

#[test]
fn spec_19_4_a_direct_import_is_never_refused_for_its_fingerprint() {
    let c = Ctx::new();
    let id = id_of(&c.add_example_pending());
    let first = c.s.import_into(&c.plan, &example_file(), &c.checking);
    assert_eq!(listed_in(&first, "imported").len(), 3, "{first}");
    let again = c.s.import_into(&c.plan, &example_file(), &c.checking);
    assert_eq!(listed_in(&again, "duplicates").len(), 3, "{again}");
    assert_eq!(
        ids_of(&c.s.pending_list(&c.plan)),
        vec![id],
        "a direct import leaves the pending import"
    );
}

#[test]
fn spec_19_4_fingerprints_belong_to_their_plan() {
    let c = Ctx::new();
    c.add_example_pending();
    let other = c.s.plan_id("Other");
    let added =
        c.s.add_pending(&other, &example_file(), "October.ofx", Value::Null);
    assert_eq!(added["sha256"], json!(sha256_hex(&example_file())));
    let imported = c.s.plan_id("Imported");
    let account = id_of(&c.s.add_account(&imported, "Checking", "checking", 0));
    c.s.import_into(&imported, &example_file(), &account);
    assert_status(
        &c.s.pending_attempt(&c.plan, &numbered_file(2), "two.ofx", Value::Null),
        201,
        "another file in the first plan",
    );
}

impl Ctx {
    /// Adds the example as a pending import for Checking, asserting `201`.
    fn add_example_pending(&self) -> Value {
        self.s.add_pending(
            &self.plan,
            &example_file(),
            "October.ofx",
            json!(self.checking),
        )
    }
}
