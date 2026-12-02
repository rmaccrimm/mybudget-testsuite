//! SPEC 16.2: uncategorized lines in credit accounts that come from transfers, the card half
//! of a transfer with a tracking account, and a card half left behind when a payment or a
//! cash advance stops being a transfer (9.5).

use mybudget_testsuite::*;

const RTA: &str = "ready_to_assign";

/// Uncategorized's month entry (16.3).
fn uncat(activity: i64, available: i64, cash_overspending: i64, credit_overspending: i64) -> Value {
    json!({"category_id": null, "assigned": 0, "activity": activity, "available": available,
           "cash_overspending": cash_overspending, "credit_overspending": credit_overspending})
}

/// Asserts the month's `uncategorized` entry and 11.7's identity; returns the month.
fn check_uncat(b: &CreditBudget, server: &Server, month: &str, want: Value, what: &str) -> Value {
    let got = b.month(server, month);
    let entry = got
        .get("uncategorized")
        .unwrap_or_else(|| panic!("{what}: {month} has no `uncategorized`: {got}"));
    assert_fields(
        entry,
        &MONTH_ENTRY_FIELDS,
        &format!("{what}: {month}'s uncategorized"),
    );
    assert_matches(entry, &want, &format!("{what}: {month}'s uncategorized"));
    assert_month_identity(&got);
    got
}

#[test]
fn spec_16_2_card_halves_of_tracking_transfers_are_uncategorized_card_lines() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    // Credit Line owes 10.00 from the start, so its refund below is a credit refund (section 20).
    b.txn(&server, &b.line, "2026-10-01", -10000, RTA);
    // Uncategorized money: 50.00 comes into Checking.
    let inflow = server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-02", "amount": 50000}),
    );
    // Visa pays 30.00 into House: Visa's half is uncategorized card spending.
    let visa_half = server.create_transaction(
        p,
        &json!({"account_id": b.visa.id, "date": "2026-10-05", "amount": -30000, "payee_id": b.house.payee}),
    );
    let house_half = str_field(&visa_half, "transfer_transaction_id");
    // Mortgage pays 10.00 into Credit Line: the card's half is an uncategorized refund.
    let mortgage_half = server.create_transaction(
        p,
        &json!({"account_id": b.mortgage.id, "date": "2026-10-06", "amount": -10000, "payee_id": b.line.payee}),
    );
    let line_half = str_field(&mortgage_half, "transfer_transaction_id");
    for id in [id_of(&visa_half), line_half.clone()] {
        assert_eq!(
            server.transaction(p, &id)["category_id"],
            Value::Null,
            "the card half {id}"
        );
    }
    // Only the on-budget halves are uncategorized (16.1), in the list's order (8.5).
    assert_eq!(
        ids_of(&server.transactions_where(p, "uncategorized=true")),
        vec![id_of(&inflow), id_of(&visa_half), line_half],
        "the uncategorized transactions"
    );

    // Funds: 50.00 in cash plus Credit Line's 10.00 refund, which fund all of Visa's 30.00.
    let oct = check_uncat(
        &b,
        &server,
        "2026-10",
        uncat(30000, 30000, 0, 0),
        "tracking transfers",
    );
    assert_matches(
        &oct,
        &json!({"income": 0, "cash_advances": 0, "activity": 30000}),
        "October",
    );
    b.check(
        &server,
        "2026-10",
        [
            credit_entry(&b.visa_payment, 0, 30000, 30000, 0, 0),
            credit_entry(&b.line_payment, 0, -10000, -10000, 10000, 0),
            zero_entry(&b.groceries),
            zero_entry(&b.household),
        ],
        "tracking transfers",
    );

    // Changing the House half's amount changes Visa's half to match (9.4).
    server.patch_transaction_ok(p, &house_half, &json!({"amount": 45000}));
    assert_eq!(
        server.transaction(p, &id_of(&visa_half))["amount"],
        -45000,
        "Visa's half after the House half's change"
    );
    check_uncat(
        &b,
        &server,
        "2026-10",
        uncat(15000, 15000, 0, 0),
        "after the amount change",
    );
    b.check(
        &server,
        "2026-10",
        [
            credit_entry(&b.visa_payment, 0, 45000, 45000, 0, 0),
            credit_entry(&b.line_payment, 0, -10000, -10000, 10000, 0),
            zero_entry(&b.groceries),
            zero_entry(&b.household),
        ],
        "after the amount change",
    );

    // A category given on the House half goes on Visa's half (9.3), out of Uncategorized.
    server.patch_transaction_ok(p, &house_half, &json!({"category_id": b.groceries}));
    check_uncat(
        &b,
        &server,
        "2026-10",
        uncat(60000, 60000, 0, 0),
        "after categorizing Visa's half",
    );
    b.check(
        &server,
        "2026-10",
        [
            zero_entry(&b.visa_payment),
            credit_entry(&b.line_payment, 0, -10000, -10000, 10000, 0),
            credit_entry(&b.groceries, 0, -45000, -45000, 0, 45000),
            zero_entry(&b.household),
        ],
        "after categorizing Visa's half",
    );
    let nov = check_uncat(
        &b,
        &server,
        "2026-11",
        uncat(0, 60000, 0, 0),
        "after categorizing Visa's half",
    );
    assert_matches(
        &nov,
        &json!({"cash_overspending_last_month": 10000}),
        "November",
    );
}

#[test]
fn spec_16_2_card_half_left_without_a_transfer_is_an_uncategorized_card_line() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    b.txn(&server, &b.checking, "2026-10-01", 100000, RTA);
    // Visa owes 40.00 from the start, so the 40.00 payment below is a payment (section 20).
    b.txn(&server, &b.visa, "2026-10-01", -40000, RTA);
    // A 40.00 payment to Visa, and a 25.00 cash advance from it.
    let payment = b.transfer(&server, &b.checking, &b.visa, "2026-10-05", -40000);
    let payment_visa = str_field(&payment, "transfer_transaction_id");
    let advance = b.transfer(&server, &b.visa, &b.checking, "2026-10-08", -25000);
    let oct = check_uncat(
        &b,
        &server,
        "2026-10",
        uncat(0, 0, 0, 0),
        "a payment and an advance",
    );
    assert_matches(
        &oct,
        &json!({"income": 100000, "cash_advances": 25000, "activity": 0}),
        "October",
    );

    // Visa's half of the payment loses its payee (9.5): Checking's half goes, and Visa's
    // stays, a 40.00 uncategorized refund (8.6 keeps its null category).
    let got = server.patch_transaction_ok(p, &payment_visa, &json!({"payee_id": null}));
    assert_eq!(got["category_id"], Value::Null, "{got}");
    assert_eq!(got["transfer_account_id"], Value::Null, "{got}");
    let oct = check_uncat(
        &b,
        &server,
        "2026-10",
        uncat(40000, 40000, 0, 0),
        "after the payment's change",
    );
    assert_matches(
        &oct,
        &json!({"income": 100000, "cash_advances": 25000, "activity": 40000}),
        "October after the payment's change",
    );
    b.check(
        &server,
        "2026-10",
        [
            credit_entry(&b.visa_payment, 0, -40000, -40000, 40000, 0),
            zero_entry(&b.line_payment),
            zero_entry(&b.groceries),
            zero_entry(&b.household),
        ],
        "after the payment's change",
    );

    // The advance's Visa half loses its payee too: 25.00 of uncategorized spending in Visa,
    // which nets against the 40.00 refund there (12.2's net(K)), leaving a 15.00 refund.
    let got = server.patch_transaction_ok(p, &id_of(&advance), &json!({"payee_id": null}));
    assert_eq!(got["category_id"], Value::Null, "{got}");
    let oct = check_uncat(
        &b,
        &server,
        "2026-10",
        uncat(15000, 15000, 0, 0),
        "after the advance's change",
    );
    assert_matches(
        &oct,
        &json!({"income": 100000, "cash_advances": 0, "activity": 15000, "ready_to_assign": 100000}),
        "October after the advance's change",
    );
    b.check(
        &server,
        "2026-10",
        [
            credit_entry(&b.visa_payment, 0, -15000, -15000, 15000, 0),
            zero_entry(&b.line_payment),
            zero_entry(&b.groceries),
            zero_entry(&b.household),
        ],
        "after the advance's change",
    );
    let nov = check_uncat(
        &b,
        &server,
        "2026-11",
        uncat(0, 15000, 0, 0),
        "after the advance's change",
    );
    assert_matches(
        &nov,
        &json!({"cash_overspending_last_month": 15000, "ready_to_assign": 85000}),
        "November",
    );
    let mut want = vec![payment_visa, id_of(&advance)];
    want.sort();
    let mut listed = ids_of(&server.transactions_where(p, "uncategorized=true"));
    listed.sort();
    assert_eq!(listed, want, "the uncategorized transactions");
}
