//! SPEC 17.17: a bank transaction dated before its account's start is skipped and listed in
//! `before_start` (17.7), with the same bank data as `duplicates` but without
//! `transaction_id`. The start is the account's `Starting Balance` transaction, so editing or
//! deleting it moves or removes the start at the next import, after a restart too. Also the
//! rules that keep a skipped transaction out of 17.9 and 17.10, and 17.9's exception for a
//! repeated import id.

use mybudget_testsuite::*;

/// A checking account whose starting balance is `balance` (milliunits), dated `date`.
fn checking_from(s: &Server, plan: &str, balance: i64, date: &str) -> String {
    id_of(&s.create_account(
        plan,
        &json!({"name": "Checking", "type": "checking", "starting_balance": balance,
                "starting_date": date}),
    ))
}

/// The starting balance transaction (5.3) of a plan: the first transaction in list order
/// whose payee is `Starting Balance`.
fn start_txn(s: &Server, plan: &str) -> Value {
    let payee = payee_named(s, plan, "Starting Balance");
    s.transactions(plan)
        .into_iter()
        .find(|t| t["payee_id"] == json!(payee))
        .unwrap_or_else(|| panic!("the plan has no Starting Balance transaction"))
}

/// The `id`s of a list of bank transactions as `before_start` gives them (their import ids).
fn bank_ids(list: &[Value]) -> Vec<Value> {
    list.iter().map(|t| t["id"].clone()).collect()
}

/// The import ids of the transactions a statement created, in order.
fn created_import_ids(stmt: &Value) -> Vec<Value> {
    listed_in(stmt, "imported")
        .iter()
        .map(|t| t["import"]["id"].clone())
        .collect()
}

/// 17.17's example: Checking's start is moved to 2026-10-15, so the Corner Shop transaction
/// (2026-10-05) is skipped, though the hand-entered one it would otherwise match stays.
#[test]
fn spec_17_17_the_example_skips_the_corner_shop_transaction_before_the_start() {
    let s = Server::start();
    let e = ExamplePlan::new(&s);
    let start = start_txn(&s, &e.plan);
    s.patch_transaction_ok(&e.plan, &id_of(&start), &json!({"date": "2026-10-15"}));
    let shop_before = s.transaction(&e.plan, &e.shop_txn);
    let stmt = e.import_example(&s);
    assert_eq!(
        listed_in(&stmt, "before_start"),
        vec![
            json!({"id": "202610050001", "date": "2026-10-05", "amount": -120000,
                    "payee_name": "CORNER SHOP #42", "memo": "POS PURCHASE"})
        ],
        "before_start: {stmt}"
    );
    assert!(listed_in(&stmt, "matched").is_empty(), "matched: {stmt}");
    assert!(
        listed_in(&stmt, "duplicates").is_empty(),
        "duplicates: {stmt}"
    );
    assert_eq!(
        created_import_ids(&stmt),
        vec![json!("202610150001"), json!("202610200001")],
        "imported: {stmt}"
    );
    assert_eq!(
        s.transaction(&e.plan, &e.shop_txn),
        shop_before,
        "the hand-entered Corner Shop transaction, which the skipped one would have matched"
    );
}

/// A transaction dated the day before the start is skipped; one dated on the start is not.
#[test]
fn spec_17_17_a_transaction_dated_on_the_start_is_kept_and_the_day_before_is_skipped() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    let file = bank_file(
        &(trn("DAY_BEFORE", "20261014", "-6.00", "BEFORE")
            + &trn("ON_START", "20261015", "-5.00", "ON START")),
    );
    let stmt = s.import_into(&plan, &file, &checking);
    assert_eq!(
        bank_ids(&listed_in(&stmt, "before_start")),
        vec![json!("DAY_BEFORE")],
        "{stmt}"
    );
    assert_eq!(created_import_ids(&stmt), vec![json!("ON_START")], "{stmt}");
}

/// The skipped transactions are listed in file order, each as its bank data (17.8) with its
/// import id as `id`, and no `transaction_id`.
#[test]
fn spec_17_17_skipped_transactions_are_listed_in_file_order_as_bank_data() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    let file = bank_file(
        &(trn_memo("LATE", "20261012", "-1.00", "SHOP A", "MEMO A")
            + &trn("EARLY", "20261003", "-2.00", "SHOP B")
            + &trn("KEPT", "20261020", "-3.00", "SHOP C")),
    );
    let stmt = s.import_into(&plan, &file, &checking);
    assert_eq!(
        listed_in(&stmt, "before_start"),
        vec![
            json!({"id": "LATE", "date": "2026-10-12", "amount": -1000,
                   "payee_name": "SHOP A", "memo": "MEMO A"}),
            json!({"id": "EARLY", "date": "2026-10-03", "amount": -2000,
                   "payee_name": "SHOP B", "memo": null}),
        ],
        "{stmt}"
    );
    assert_eq!(created_import_ids(&stmt), vec![json!("KEPT")], "{stmt}");
}

/// An account with no starting balance has no start, so nothing is skipped.
#[test]
fn spec_17_17_an_account_with_no_starting_balance_has_no_start() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = id_of(&s.add_account(&plan, "Checking", "checking", 0));
    let file = bank_file(
        &(trn("OLD", "20250601", "-6.00", "OLD SHOP")
            + &trn("NEW", "20261005", "-5.00", "NEW SHOP")),
    );
    let stmt = s.import_into(&plan, &file, &checking);
    assert!(listed_in(&stmt, "before_start").is_empty(), "{stmt}");
    assert_eq!(
        created_import_ids(&stmt),
        vec![json!("OLD"), json!("NEW")],
        "{stmt}"
    );
}

/// An imported transaction named `Starting Balance` is an ordinary transaction, not a start.
#[test]
fn spec_17_17_a_starting_balance_named_transaction_from_an_import_is_not_a_start() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = id_of(&s.add_account(&plan, "Checking", "checking", 0));
    let first = s.import_into(
        &plan,
        &bank_file(&trn("SB", "20260901", "-1.00", "Starting Balance")),
        &checking,
    );
    assert_eq!(
        created_import_ids(&first),
        vec![json!("SB")],
        "test premise: {first}"
    );
    let stmt = s.import_into(
        &plan,
        &bank_file(&trn("EARLY", "20260815", "-2.00", "EARLY SHOP")),
        &checking,
    );
    assert!(listed_in(&stmt, "before_start").is_empty(), "{stmt}");
    assert_eq!(created_import_ids(&stmt), vec![json!("EARLY")], "{stmt}");
}

/// The start is the earliest `Starting Balance` transaction that isn't imported, whatever
/// order they were entered in.
#[test]
fn spec_17_17_the_start_is_the_earliest_starting_balance_transaction_entered_by_hand() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = id_of(&s.add_account(&plan, "Checking", "checking", 0));
    for (date, amount) in [("2026-10-15", 2000), ("2026-09-20", 1000)] {
        s.create_transaction(
            &plan,
            &json!({"account_id": checking, "date": date, "amount": amount,
                    "payee_name": "Starting Balance"}),
        );
    }
    let file = bank_file(
        &(trn("EARLIER", "20260910", "-3.00", "OLD SHOP")
            + &trn("LATER", "20260925", "-4.00", "NEW SHOP")),
    );
    let stmt = s.import_into(&plan, &file, &checking);
    assert_eq!(
        bank_ids(&listed_in(&stmt, "before_start")),
        vec![json!("EARLIER")],
        "{stmt}"
    );
    assert_eq!(created_import_ids(&stmt), vec![json!("LATER")], "{stmt}");
}

/// Deleting the starting balance leaves the account with no start, so the next import creates
/// what the start skipped before.
#[test]
fn spec_17_17_deleting_the_starting_balance_removes_the_start_at_the_next_import() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    let shop = bank_file(&trn("SHOP", "20261005", "-120.00", "CORNER SHOP"));
    let first = s.import_into(&plan, &shop, &checking);
    assert_eq!(
        bank_ids(&listed_in(&first, "before_start")),
        vec![json!("SHOP")],
        "test premise: {first}"
    );
    assert_status(
        &s.delete_transaction(&plan, &id_of(&start_txn(&s, &plan))),
        204,
        "DELETE the starting balance",
    );
    let stmt = s.import_into(&plan, &shop, &checking);
    assert!(listed_in(&stmt, "before_start").is_empty(), "{stmt}");
    assert_eq!(created_import_ids(&stmt), vec![json!("SHOP")], "{stmt}");
}

/// A deleted starting balance stays deleted across a restart: the next import has no start.
#[test]
fn spec_17_17_a_deleted_starting_balance_has_no_start_after_a_restart() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    assert_status(
        &s.delete_transaction(&plan, &id_of(&start_txn(&s, &plan))),
        204,
        "DELETE the starting balance",
    );
    s.restart();
    let stmt = s.import_into(
        &plan,
        &bank_file(&trn("SHOP", "20261005", "-120.00", "CORNER SHOP")),
        &checking,
    );
    assert!(
        listed_in(&stmt, "before_start").is_empty(),
        "after a restart: {stmt}"
    );
    assert_eq!(
        created_import_ids(&stmt),
        vec![json!("SHOP")],
        "after a restart: {stmt}"
    );
}

/// Moving the starting balance later skips more at the next import.
#[test]
fn spec_17_17_moving_the_start_later_skips_more_at_the_next_import() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-01");
    s.patch_transaction_ok(
        &plan,
        &id_of(&start_txn(&s, &plan)),
        &json!({"date": "2026-10-12"}),
    );
    let file = bank_file(
        &(trn("SHOP", "20261005", "-120.00", "CORNER SHOP")
            + &trn("PAY", "20261015", "1800.00", "ACME PAYROLL")),
    );
    let stmt = s.import_into(&plan, &file, &checking);
    assert_eq!(
        bank_ids(&listed_in(&stmt, "before_start")),
        vec![json!("SHOP")],
        "{stmt}"
    );
    assert_eq!(created_import_ids(&stmt), vec![json!("PAY")], "{stmt}");
}

/// Moving the starting balance earlier lets the next import create what the start skipped
/// before, since a skipped transaction's import id isn't kept.
#[test]
fn spec_17_17_moving_the_start_earlier_lets_a_skipped_transaction_in_at_the_next_import() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    let shop = bank_file(&trn("SHOP", "20261005", "-120.00", "CORNER SHOP"));
    let first = s.import_into(&plan, &shop, &checking);
    assert_eq!(
        bank_ids(&listed_in(&first, "before_start")),
        vec![json!("SHOP")],
        "test premise: {first}"
    );
    s.patch_transaction_ok(
        &plan,
        &id_of(&start_txn(&s, &plan)),
        &json!({"date": "2026-10-01"}),
    );
    let stmt = s.import_into(&plan, &shop, &checking);
    assert!(listed_in(&stmt, "before_start").is_empty(), "{stmt}");
    assert_eq!(created_import_ids(&stmt), vec![json!("SHOP")], "{stmt}");
    assert_eq!(
        s.transactions(&plan).len(),
        2,
        "the starting balance and the Corner Shop transaction"
    );
}

/// A start moved later, then earlier, each takes effect at the next import after a restart.
#[test]
fn spec_17_17_a_moved_start_takes_effect_at_the_next_import_after_restarts() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-01");
    let shop = bank_file(&trn("SHOP", "20261005", "-120.00", "CORNER SHOP"));
    s.patch_transaction_ok(
        &plan,
        &id_of(&start_txn(&s, &plan)),
        &json!({"date": "2026-10-12"}),
    );
    s.restart();
    let later = s.import_into(&plan, &shop, &checking);
    assert_eq!(
        bank_ids(&listed_in(&later, "before_start")),
        vec![json!("SHOP")],
        "after moving the start later and restarting: {later}"
    );
    s.patch_transaction_ok(
        &plan,
        &id_of(&start_txn(&s, &plan)),
        &json!({"date": "2026-09-01"}),
    );
    s.restart();
    let earlier = s.import_into(&plan, &shop, &checking);
    assert!(
        listed_in(&earlier, "before_start").is_empty(),
        "after moving the start earlier and restarting: {earlier}"
    );
    assert_eq!(
        created_import_ids(&earlier),
        vec![json!("SHOP")],
        "after moving the start earlier and restarting: {earlier}"
    );
}

/// A transaction the start skips is never a duplicate, even when the account already has its
/// import id from an import made while the start was earlier.
#[test]
fn spec_17_17_a_skipped_transaction_is_never_a_duplicate() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-01");
    let shop = bank_file(&trn("SHOP", "20261005", "-120.00", "CORNER SHOP"));
    let first = s.import_into(&plan, &shop, &checking);
    assert_eq!(
        created_import_ids(&first),
        vec![json!("SHOP")],
        "test premise: {first}"
    );
    let made = listed_in(&first, "imported")[0].clone();
    s.patch_transaction_ok(
        &plan,
        &id_of(&start_txn(&s, &plan)),
        &json!({"date": "2026-10-15"}),
    );
    let stmt = s.import_into(&plan, &shop, &checking);
    assert_eq!(
        bank_ids(&listed_in(&stmt, "before_start")),
        vec![json!("SHOP")],
        "{stmt}"
    );
    assert!(listed_in(&stmt, "duplicates").is_empty(), "{stmt}");
    assert!(listed_in(&stmt, "matched").is_empty(), "{stmt}");
    assert_eq!(
        s.transaction(&plan, &id_of(&made)),
        made,
        "the transaction it would have duplicated"
    );
}

/// A transaction the start skips never matches a hand-entered one that it would otherwise
/// match.
#[test]
fn spec_17_17_a_skipped_transaction_never_matches_a_hand_entered_one() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    let hand = s.create_transaction(
        &plan,
        &json!({"account_id": checking, "date": "2026-10-04", "amount": -120000,
                "payee_name": "Corner Shop"}),
    );
    let before = s.transaction(&plan, &id_of(&hand));
    let stmt = s.import_into(
        &plan,
        &bank_file(&trn_memo(
            "SHOP",
            "20261005",
            "-120.00",
            "CORNER SHOP #42",
            "POS PURCHASE",
        )),
        &checking,
    );
    assert_eq!(
        bank_ids(&listed_in(&stmt, "before_start")),
        vec![json!("SHOP")],
        "{stmt}"
    );
    assert!(listed_in(&stmt, "matched").is_empty(), "{stmt}");
    assert!(listed_in(&stmt, "imported").is_empty(), "{stmt}");
    assert_eq!(
        s.transaction(&plan, &id_of(&hand)),
        before,
        "the hand-entered transaction"
    );
}

/// Nothing is a duplicate of a transaction the start skips: a later one a day apart with the
/// same amount is imported.
#[test]
fn spec_17_17_nothing_is_a_duplicate_of_a_transaction_before_the_start() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    let file = bank_file(
        &(trn("EARLY", "20261014", "-50.00", "SHOP") + &trn("ON", "20261015", "-50.00", "SHOP")),
    );
    let stmt = s.import_into(&plan, &file, &checking);
    assert_eq!(
        bank_ids(&listed_in(&stmt, "before_start")),
        vec![json!("EARLY")],
        "{stmt}"
    );
    assert!(listed_in(&stmt, "duplicates").is_empty(), "{stmt}");
    assert_eq!(created_import_ids(&stmt), vec![json!("ON")], "{stmt}");
}

/// A hand-entered transaction dated before the start can still match a bank transaction dated
/// after it, since only the bank transaction is skipped.
#[test]
fn spec_17_10_a_hand_entered_transaction_before_the_start_can_match_a_later_bank_transaction() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    let hand = s.create_transaction(
        &plan,
        &json!({"account_id": checking, "date": "2026-10-12", "amount": -50000,
                "payee_name": "Cafe"}),
    );
    let stmt = s.import_into(
        &plan,
        &bank_file(&trn("LATER", "20261016", "-50.00", "CAFE")),
        &checking,
    );
    let matched = listed_in(&stmt, "matched");
    assert_eq!(matched.len(), 1, "{stmt}");
    assert_eq!(matched[0]["id"], json!(id_of(&hand)), "{stmt}");
    assert!(listed_in(&stmt, "before_start").is_empty(), "{stmt}");
    assert!(listed_in(&stmt, "imported").is_empty(), "{stmt}");
}

/// A repeated import id counts as a duplicate only of a bank transaction that wasn't skipped:
/// the first `X` is dated before the start, so the second `X` is created.
#[test]
fn spec_17_9_a_repeated_import_id_is_not_a_duplicate_of_one_skipped_before_the_start() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    let file = bank_file(
        &(trn("X", "20261005", "-10.00", "FIRST") + &trn("X", "20261020", "-11.00", "SECOND")),
    );
    let stmt = s.import_into(&plan, &file, &checking);
    assert_eq!(
        bank_ids(&listed_in(&stmt, "before_start")),
        vec![json!("X")],
        "{stmt}"
    );
    assert!(listed_in(&stmt, "duplicates").is_empty(), "{stmt}");
    let created = listed_in(&stmt, "imported");
    assert_eq!(created.len(), 1, "{stmt}");
    assert_eq!(created[0]["import"]["id"], json!("X"), "{stmt}");
    assert_eq!(created[0]["amount"], json!(-11000), "{stmt}");
}

/// Importing the same file again skips the same transactions: the skipped one again, and the
/// created ones as duplicates of the transactions they made.
#[test]
fn spec_17_17_importing_the_same_file_again_skips_the_same_transactions() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    let file = bank_file(
        &(trn("SHOP", "20261005", "-120.00", "CORNER SHOP")
            + &trn("PAY", "20261015", "1800.00", "ACME PAYROLL")
            + &trn("POWER", "20261020", "-64.99", "CITY POWER")),
    );
    let first = s.import_into(&plan, &file, &checking);
    assert_eq!(
        bank_ids(&listed_in(&first, "before_start")),
        vec![json!("SHOP")],
        "{first}"
    );
    let made: Vec<Value> = listed_in(&first, "imported")
        .iter()
        .map(|t| t["id"].clone())
        .collect();
    assert_eq!(made.len(), 2, "the first import's created transactions: {first}");
    let again = s.import_into(&plan, &file, &checking);
    assert_eq!(
        bank_ids(&listed_in(&again, "before_start")),
        vec![json!("SHOP")],
        "{again}"
    );
    assert!(listed_in(&again, "imported").is_empty(), "{again}");
    assert!(listed_in(&again, "matched").is_empty(), "{again}");
    let dups: Vec<(Value, Value)> = listed_in(&again, "duplicates")
        .iter()
        .map(|d| (d["id"].clone(), d["transaction_id"].clone()))
        .collect();
    assert_eq!(
        dups,
        vec![
            (json!("PAY"), made[0].clone()),
            (json!("POWER"), made[1].clone()),
        ],
        "{again}"
    );
}

/// 17.7: each statement that is imported has a `before_start` list, empty when nothing was
/// skipped, and a statement skipped with `null` stays `null`.
#[test]
fn spec_17_7_each_imported_statement_has_before_start_and_a_skipped_one_is_null() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let savings = id_of(&s.add_account(&plan, "Savings", "savings", 0));
    let file = ofx1(&[
        bank_stmt("1234", &trn("SHOP", "20261005", "-120.00", "CORNER SHOP")),
        bank_stmt("5678", &trn("PAY", "20261015", "1800.00", "ACME PAYROLL")),
    ]);
    let body = s.import_ok(&plan, &file, json!([null, {"account_id": savings}]));
    assert!(body["statements"][0].is_null(), "{body}");
    let stmt = &body["statements"][1];
    assert!(listed_in(stmt, "before_start").is_empty(), "{body}");
    assert_eq!(created_import_ids(stmt), vec![json!("PAY")], "{body}");
}

/// Each statement is skipped by its own account's start.
#[test]
fn spec_17_17_each_statement_is_skipped_by_its_own_accounts_start() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    let savings = id_of(&s.add_account(&plan, "Savings", "savings", 0));
    let file = ofx1(&[
        bank_stmt("1234", &trn("SHOP", "20261005", "-120.00", "CORNER SHOP")),
        bank_stmt("5678", &trn("OLD", "20250601", "-5.00", "OLD SHOP")),
    ]);
    let body = s.import_ok(
        &plan,
        &file,
        json!([{"account_id": checking}, {"account_id": savings}]),
    );
    assert_eq!(
        bank_ids(&listed_in(&body["statements"][0], "before_start")),
        vec![json!("SHOP")],
        "{body}"
    );
    assert!(
        listed_in(&body["statements"][1], "before_start").is_empty(),
        "{body}"
    );
    assert_eq!(
        created_import_ids(&body["statements"][1]),
        vec![json!("OLD")],
        "{body}"
    );
}

/// The skipped transactions show their bank data after the statement's options (17.8).
#[test]
fn spec_17_17_skipped_transactions_show_their_bank_data_after_the_options() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    let file = bank_file(&trn_memo(
        "SHOP",
        "20261005",
        "120.00",
        "CORNER SHOP",
        "POS PURCHASE",
    ));
    let stmt = s.import_with(
        &plan,
        &file,
        json!({"account_id": checking, "swap_payee_memo": true, "invert_amounts": true}),
    );
    assert_eq!(
        listed_in(&stmt, "before_start"),
        vec![
            json!({"id": "SHOP", "date": "2026-10-05", "amount": -120000,
                    "payee_name": "POS PURCHASE", "memo": "CORNER SHOP"})
        ],
        "{stmt}"
    );
}

/// A credit card's statement skips the transactions dated before the card's starting balance.
#[test]
fn spec_17_17_a_credit_card_statement_skips_transactions_before_its_start() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let visa = id_of(&s.create_account(
        &plan,
        &json!({"name": "Visa", "type": "creditCard", "starting_balance": -200000,
                "starting_date": "2026-10-15"}),
    ));
    let file = ofx1(&[card_stmt(
        "9999",
        &(trn("C1", "20261005", "-12.50", "CAFE") + &trn("C2", "20261016", "-3.00", "SHOP")),
    )]);
    let stmt = s.import_into(&plan, &file, &visa);
    assert_eq!(
        bank_ids(&listed_in(&stmt, "before_start")),
        vec![json!("C1")],
        "{stmt}"
    );
    assert_eq!(created_import_ids(&stmt), vec![json!("C2")], "{stmt}");
}

/// Importing a pending import skips the same transactions as importing its file (19.3 uses
/// 17.7).
#[test]
fn spec_17_17_a_pending_import_skips_the_transactions_before_the_start() {
    let s = Server::start();
    let plan = s.plan_id("Household");
    let checking = checking_from(&s, &plan, 2500000, "2026-10-15");
    let file = bank_file(
        &(trn("SHOP", "20261005", "-120.00", "CORNER SHOP")
            + &trn("PAY", "20261015", "1800.00", "ACME PAYROLL")),
    );
    let pending = s.add_pending(&plan, &file, "October.ofx", json!(checking));
    let res = s.import_pending(&plan, &id_of(&pending), json!([{"account_id": checking}]));
    assert_status(&res, 200, "the import of the pending import");
    let body = res.json();
    assert_eq!(
        bank_ids(&listed_in(&body["statements"][0], "before_start")),
        vec![json!("SHOP")],
        "{body}"
    );
    assert_eq!(
        created_import_ids(&body["statements"][0]),
        vec![json!("PAY")],
        "{body}"
    );
}
