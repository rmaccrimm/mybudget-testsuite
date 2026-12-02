//! SPEC section 20: a credit account in credit is cash. Each line in a credit account is cut
//! where its running balance crosses 0 (20.1); the part above 0 is a line in a cash account
//! (20.2), so a transfer with a cash account (20.3) and a transfer between two cards (20.4)
//! move money as the part above 0 says. Section 20's example is 20.5. Section 8.2 says a
//! `ready_to_assign` line in a credit account is accepted, which is what the 8.2 test checks.

use mybudget_testsuite::{
    Card, CreditBudget, Server, Value, assert_matches, assert_month_identity, assert_status,
    credit_entry as e, id_of, json, zero_entry as zero,
};

const RTA: &str = "ready_to_assign";

/// Uncategorized's month entry (16.3): `activity`, `available`, cash and credit overspending.
fn uncat(activity: i64, available: i64, cash: i64, credit: i64) -> Value {
    json!({"category_id": null, "assigned": 0, "activity": activity, "available": available,
           "cash_overspending": cash, "credit_overspending": credit})
}

/// The month must have `expected`'s fields and satisfy 11.7's identity.
fn check_totals(b: &CreditBudget, server: &Server, expected: &Value, what: &str) {
    let month = expected["month"].as_str().unwrap();
    let got = b.month(server, month);
    assert_matches(&got, expected, &format!("{what}: {month}"));
    assert_month_identity(&got);
}

// ---- 20.1: the cut ----

#[test]
fn spec_20_1_a_payment_is_cut_where_the_card_balance_crosses_zero() {
    // 20.1's first example: Visa at -100.00 is paid 150.00. The cash part is 50.00, which
    // changes nothing (20.3), and the credit part is the 100.00 payment.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.txn(&server, &b.visa, "2026-10-01", -100000, RTA);
    b.assign(&server, "2026-10", vp, 100000);
    b.transfer(&server, &b.checking, &b.visa, "2026-10-05", -150000);
    assert_eq!(
        server.balances(&b.plan, &b.visa.id).0,
        50000,
        "Visa's balance"
    );
    let october = b.check(
        &server,
        "2026-10",
        [e(vp, 100000, -100000, 0, 0, 0), zero(lp), zero(g), zero(h)],
        "example 1",
    );
    assert_matches(
        &october,
        &json!({"income": 1000000, "cash_advances": 0, "assigned": 100000, "activity": 0,
                "ready_to_assign": 900000}),
        "October",
    );
}

#[test]
fn spec_20_1_a_spend_that_puts_a_card_back_in_debt_is_cut_at_zero() {
    // 20.1's second example: Visa at 50.00 spends 80.00. The cash part is -50.00, which
    // Groceries pays from its own money, and the credit part is -30.00, which the payment
    // category covers.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.txn(&server, &b.visa, "2026-10-01", -100000, RTA);
    b.assign(&server, "2026-10", vp, 100000);
    b.assign(&server, "2026-10", g, 100000);
    b.transfer(&server, &b.checking, &b.visa, "2026-10-05", -150000);
    b.txn(&server, &b.visa, "2026-10-10", -80000, g);
    assert_eq!(
        server.balances(&b.plan, &b.visa.id).0,
        -30000,
        "Visa's balance"
    );
    let october = b.check(
        &server,
        "2026-10",
        [
            e(vp, 100000, -70000, 30000, 0, 0),
            zero(lp),
            e(g, 100000, -80000, 20000, 0, 0),
            zero(h),
        ],
        "example 2",
    );
    assert_matches(
        &october,
        &json!({"income": 1000000, "assigned": 200000, "activity": -80000, "ready_to_assign": 800000}),
        "October",
    );
}

#[test]
fn spec_20_1_a_refund_on_a_card_in_debt_is_cut_at_zero_too() {
    // 20.1's third example: Visa at -30.00 gets a 10.00 refund. Its balance stays below 0,
    // so there's no cash part, and the refund is a credit part of 10.00.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.visa, "2026-10-01", -30000, RTA);
    b.txn(&server, &b.visa, "2026-10-05", 10000, g);
    let october = b.check(
        &server,
        "2026-10",
        [
            e(vp, 0, -10000, -10000, 10000, 0),
            zero(lp),
            e(g, 0, 10000, 10000, 0, 0),
            zero(h),
        ],
        "example 3",
    );
    assert_matches(&october, &json!({"ready_to_assign": 0}), "October");
    assert_eq!(
        server.balances(&b.plan, &b.visa.id).0,
        -20000,
        "Visa's balance"
    );
}

#[test]
fn spec_20_1_lines_are_cut_in_date_order_not_in_the_order_they_were_entered() {
    // Entered first, dated later: the spend on the 10th is after the payment on the 3rd, so
    // the payment's 100.00 is all cash when the spend comes off it.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.txn(&server, &b.visa, "2026-10-10", -80000, g);
    b.transfer(&server, &b.checking, &b.visa, "2026-10-03", -100000);
    assert_eq!(
        server.balances(&b.plan, &b.visa.id).0,
        20000,
        "Visa's balance"
    );
    b.check(
        &server,
        "2026-10",
        [
            zero(vp),
            zero(lp),
            e(g, 0, -80000, -80000, 80000, 0),
            zero(h),
        ],
        "by date",
    );
}

#[test]
fn spec_20_1_lines_on_one_date_are_cut_in_the_order_they_were_entered() {
    // 8.5 lists a date's transactions oldest first. The spend was entered first, so it's cut
    // first, while Visa owes it nothing back: all 80.00 is credit, and the 100.00 payment is
    // cut after it, 80.00 credit and 20.00 cash.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.txn(&server, &b.visa, "2026-10-05", -80000, g);
    b.transfer(&server, &b.checking, &b.visa, "2026-10-05", -100000);
    assert_eq!(
        server.balances(&b.plan, &b.visa.id).0,
        20000,
        "Visa's balance"
    );
    b.check(
        &server,
        "2026-10",
        [
            e(vp, 0, -80000, -80000, 80000, 0),
            zero(lp),
            e(g, 0, -80000, -80000, 0, 80000),
            zero(h),
        ],
        "entered order",
    );
}

#[test]
fn spec_20_1_a_splits_subtransactions_are_cut_in_the_order_given() {
    // 10.3 lists subtransactions in the order given, and 20.1 cuts a split's lines in that
    // order. Visa at 0.00 takes +30.00 and then -50.00: the first is all cash, and the
    // second is -30.00 cash and -20.00 credit. Reversed, Groceries would be refunded on credit.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    server.create_transaction(
        &b.plan,
        &json!({"account_id": b.visa.id, "date": "2026-10-05", "amount": -20000,
                "subtransactions": [{"amount": 30000, "category_id": g},
                                    {"amount": -50000, "category_id": h}]}),
    );
    assert_eq!(
        server.balances(&b.plan, &b.visa.id).0,
        -20000,
        "Visa's balance"
    );
    b.check(
        &server,
        "2026-10",
        [
            zero(vp),
            zero(lp),
            e(g, 0, 30000, 30000, 0, 0),
            e(h, 0, -50000, -50000, 30000, 20000),
        ],
        "split order",
    );
}

// ---- 20.2: the part above 0 is a line in a cash account ----

#[test]
fn spec_20_2_cash_spending_a_category_cant_cover_is_cash_overspending() {
    // Visa is at 50.00, so the 80.00 spend on Groceries, which has nothing, is 50.00 of cash
    // spending (cash overspending, which comes out of next month's Ready to Assign) and 30.00
    // of credit spending. Only the credit part is debt, and the payment category has no
    // money to pay it from, so it's the card's debt rather than a payment.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.txn(&server, &b.visa, "2026-10-01", -100000, RTA);
    b.assign(&server, "2026-10", vp, 100000);
    b.transfer(&server, &b.checking, &b.visa, "2026-10-05", -150000);
    b.txn(&server, &b.visa, "2026-10-10", -80000, g);
    let october = b.check(
        &server,
        "2026-10",
        [
            e(vp, 100000, -100000, 0, 0, 0),
            zero(lp),
            e(g, 0, -80000, -80000, 50000, 30000),
            zero(h),
        ],
        "cash overspending",
    );
    assert_matches(
        &october,
        &json!({"income": 1000000, "assigned": 100000, "activity": -80000, "ready_to_assign": 900000}),
        "October",
    );
    check_totals(
        &b,
        &server,
        &json!({"month": "2026-11", "cash_overspending_last_month": 50000,
                "left_over_from_last_month": 900000, "ready_to_assign": 850000}),
        "cash overspending",
    );
}

#[test]
fn spec_20_2_a_refund_that_puts_a_card_in_credit_is_cash_for_its_category() {
    // The refund takes Visa from 0.00 to 30.00, so all of it is cash for Groceries: it isn't
    // a refund on the card, and the payment category has nothing to give back.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.txn(&server, &b.visa, "2026-10-05", 30000, g);
    let october = b.check(
        &server,
        "2026-10",
        [zero(vp), zero(lp), e(g, 0, 30000, 30000, 0, 0), zero(h)],
        "refund",
    );
    assert_matches(
        &october,
        &json!({"income": 1000000, "ready_to_assign": 1000000}),
        "October",
    );
}

#[test]
fn spec_20_2_a_ready_to_assign_part_above_zero_is_income() {
    // A 25.00 statement credit on a card at 0.00 is all above 0, so all of it is income.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.txn(&server, &b.visa, "2026-10-25", 25000, RTA);
    let october = b.check(
        &server,
        "2026-10",
        [zero(vp), zero(lp), zero(g), zero(h)],
        "statement credit",
    );
    assert_matches(
        &october,
        &json!({"income": 1025000, "ready_to_assign": 1025000}),
        "October",
    );
    assert_eq!(
        server.balances(&b.plan, &b.visa.id).0,
        25000,
        "Visa's balance"
    );
}

#[test]
fn spec_20_2_only_the_part_above_zero_of_a_ready_to_assign_line_is_income() {
    // Visa owes 10.00, and a 25.00 statement credit takes it to 15.00 in credit: 15.00 is
    // income and the 10.00 that paid the debt is not.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.txn(&server, &b.visa, "2026-10-01", -10000, RTA);
    b.txn(&server, &b.visa, "2026-10-25", 25000, RTA);
    let october = b.check(
        &server,
        "2026-10",
        [zero(vp), zero(lp), zero(g), zero(h)],
        "part above zero",
    );
    assert_matches(
        &october,
        &json!({"income": 1015000, "ready_to_assign": 1015000}),
        "October",
    );
    assert_eq!(
        server.balances(&b.plan, &b.visa.id).0,
        15000,
        "Visa's balance"
    );
}

#[test]
fn spec_20_2_an_uncategorized_part_above_zero_is_uncategorized_cash() {
    // Visa is at 0.00 and gets 40.00 with no category. The part above 0 is an inflow in
    // Uncategorized, which waits there (16.2) rather than being income.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    server.create_transaction(
        &b.plan,
        &json!({"account_id": b.visa.id, "date": "2026-10-05", "amount": 40000}),
    );
    let october = b.check(
        &server,
        "2026-10",
        [zero(vp), zero(lp), zero(g), zero(h)],
        "uncategorized inflow",
    );
    assert_matches(
        &october,
        &json!({"income": 1000000, "ready_to_assign": 1000000, "uncategorized": uncat(40000, 40000, 0, 0)}),
        "October",
    );
    check_totals(
        &b,
        &server,
        &json!({"month": "2026-11", "left_over_from_last_month": 1000000, "ready_to_assign": 1000000,
                "uncategorized": uncat(0, 40000, 0, 0)}),
        "uncategorized inflow",
    );
}

#[test]
fn spec_20_2_a_starting_balance_in_credit_is_income_above_zero() {
    // A card created with 500.00 in credit: its starting balance (5.3) is income, as the
    // part above 0 of a Ready to Assign line.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let store = Card::from(&server.create_account(
        &b.plan,
        &json!({"name": "Store Card", "type": "creditCard", "starting_balance": 50000,
                "starting_date": "2026-10-15"}),
    ));
    assert_eq!(
        server.balances(&b.plan, &store.id).0,
        50000,
        "Store Card's balance"
    );
    check_totals(
        &b,
        &server,
        &json!({"month": "2026-10", "income": 50000, "assigned": 0, "ready_to_assign": 50000}),
        "starting balance",
    );
    check_totals(
        &b,
        &server,
        &json!({"month": "2026-11", "income": 0, "left_over_from_last_month": 50000, "ready_to_assign": 50000}),
        "starting balance",
    );
}

#[test]
fn spec_20_2_a_reconciliation_adjustment_above_zero_on_a_card_in_credit_is_income() {
    // Visa is at 50.00 after a payment. Its cleared balance is -100.00 (the opening debt is
    // cleared, and the payment isn't: 8.1 leaves a credit account's transactions uncleared),
    // so reconciling to -70.00 adds 30.00 on the 31st (14.2), taking it from 50.00 to 80.00:
    // all of it above 0, so it's income as it would be in a checking account.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    let opening = json!({"account_id": b.visa.id, "date": "2026-10-01", "amount": -100000,
                         "category_id": RTA, "cleared": "cleared"});
    server.create_transaction(&b.plan, &opening);
    b.transfer(&server, &b.checking, &b.visa, "2026-10-05", -150000);
    let path = format!("/plans/{}/accounts/{}/reconcile", b.plan, b.visa.id);
    let res = server.post(&path, &json!({"balance": -70000, "date": "2026-10-31"}));
    assert_status(&res, 200, "POST reconcile");
    assert_eq!(
        res.json()["adjustment"]["amount"],
        30000,
        "the adjustment"
    );
    assert_eq!(
        server.balances(&b.plan, &b.visa.id).0,
        80000,
        "Visa's balance"
    );
    check_totals(
        &b,
        &server,
        &json!({"month": "2026-10", "income": 1030000, "ready_to_assign": 1030000}),
        "reconciled",
    );
}

#[test]
fn spec_8_2_ready_to_assign_is_accepted_on_a_card_in_credit() {
    // 8.2: a `ready_to_assign` line in a credit account is accepted, and the category stays
    // `ready_to_assign` for the part above 0 (20.2).
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let res = server.post_transaction(
        &b.plan,
        &json!({"account_id": b.visa.id, "date": "2026-10-05", "amount": 25000, "category_id": RTA}),
    );
    assert_status(&res, 201, "POST a statement credit");
    assert_eq!(res.json()["category_id"], json!(RTA), "{}", res.text());
}

// ---- 20.3: transfers with a cash account ----

#[test]
fn spec_20_3_paying_a_card_more_than_it_owes_pays_only_what_it_owed() {
    // Visa owes 50.00 and Checking pays it 100.00. The payment is 50.00 (the credit part);
    // the other 50.00 is the plan's money in the card (20.3), so it isn't income, and the
    // payment category is overspent by 20.00 after its 30.00.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.txn(&server, &b.visa, "2026-10-01", -50000, RTA);
    b.assign(&server, "2026-10", vp, 30000);
    b.transfer(&server, &b.checking, &b.visa, "2026-10-20", -100000);
    assert_eq!(
        server.balances(&b.plan, &b.visa.id).0,
        50000,
        "Visa's balance"
    );
    b.check(
        &server,
        "2026-10",
        [e(vp, 30000, -50000, -20000, 20000, 0), zero(lp), zero(g), zero(h)],
        "overpaid",
    );
    check_totals(
        &b,
        &server,
        &json!({"month": "2026-10", "income": 1000000, "assigned": 30000, "activity": 0,
                "cash_overspending_last_month": 0, "left_over_from_last_month": 0,
                "ready_to_assign": 970000}),
        "overpaid",
    );
    check_totals(
        &b,
        &server,
        &json!({"month": "2026-11", "cash_overspending_last_month": 20000,
                "left_over_from_last_month": 970000, "ready_to_assign": 950000}),
        "overpaid",
    );
}

#[test]
fn spec_20_3_paying_a_card_that_owes_nothing_changes_nothing_in_the_plan() {
    // Visa is at 0.00, so all 100.00 of the payment is the plan's money in the card: no
    // payment, no income, and the payment category keeps its 30.00.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.assign(&server, "2026-10", vp, 30000);
    b.transfer(&server, &b.checking, &b.visa, "2026-10-20", -100000);
    assert_eq!(
        server.balances(&b.plan, &b.visa.id).0,
        100000,
        "Visa's balance"
    );
    b.check(
        &server,
        "2026-10",
        [e(vp, 30000, 0, 30000, 0, 0), zero(lp), zero(g), zero(h)],
        "owes nothing",
    );
    check_totals(
        &b,
        &server,
        &json!({"month": "2026-10", "income": 1000000, "assigned": 30000, "ready_to_assign": 970000}),
        "owes nothing",
    );
    check_totals(
        &b,
        &server,
        &json!({"month": "2026-11", "left_over_from_last_month": 970000, "ready_to_assign": 970000}),
        "owes nothing",
    );
}

#[test]
fn spec_20_3_taking_money_out_of_a_card_in_credit_is_an_advance_only_below_zero() {
    // Visa is at 50.00 and sends 80.00 back to Checking. Only the part that takes it below 0
    // (30.00 of it) is a cash advance; the rest comes out of the plan's money in the card.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.txn(&server, &b.visa, "2026-10-01", -100000, RTA);
    b.assign(&server, "2026-10", vp, 100000);
    b.transfer(&server, &b.checking, &b.visa, "2026-10-05", -150000);
    b.transfer(&server, &b.visa, &b.checking, "2026-10-08", -80000);
    assert_eq!(
        server.balances(&b.plan, &b.visa.id).0,
        -30000,
        "Visa's balance"
    );
    let october = b.check(
        &server,
        "2026-10",
        [e(vp, 100000, -100000, 0, 0, 0), zero(lp), zero(g), zero(h)],
        "advance below zero",
    );
    assert_matches(
        &october,
        &json!({"income": 1000000, "cash_advances": 30000, "assigned": 100000, "activity": 0,
                "ready_to_assign": 930000}),
        "October",
    );
}

// ---- 20.4: transfers between two credit accounts ----

#[test]
fn spec_20_4_money_moved_from_debt_into_credit_is_a_cash_advance() {
    // Visa owes 200.00 and sends 50.00 to Credit Line, which is at 0.00. The new 50.00 of
    // debt on Visa and the 50.00 in credit on Credit Line net to n = 50.00 (20.4): a cash
    // advance, which adds to Ready to Assign.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.txn(&server, &b.visa, "2026-10-01", -200000, RTA);
    b.transfer(&server, &b.visa, &b.line, "2026-10-05", -50000);
    assert_eq!(server.balances(&b.plan, &b.visa.id).0, -250000, "Visa");
    assert_eq!(server.balances(&b.plan, &b.line.id).0, 50000, "Credit Line");
    let october = b.check(
        &server,
        "2026-10",
        [zero(vp), zero(lp), zero(g), zero(h)],
        "debt into credit",
    );
    assert_matches(
        &october,
        &json!({"income": 1000000, "cash_advances": 50000, "ready_to_assign": 1050000}),
        "October",
    );
}

#[test]
fn spec_20_4_a_payment_from_money_in_credit_comes_off_the_other_cards_payment_category() {
    // Credit Line has 50.00 in credit and sends it to Visa, which owes 200.00. The Line half's
    // cash part is -50.00 and the Visa half is all credit, so n = -50.00: a payment into Visa
    // of 50.00, which comes off Visa's payment category (12.4).
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.txn(&server, &b.visa, "2026-10-01", -200000, RTA);
    b.assign(&server, "2026-10", vp, 100000);
    b.transfer(&server, &b.checking, &b.line, "2026-10-02", -50000);
    b.transfer(&server, &b.line, &b.visa, "2026-10-05", -50000);
    assert_eq!(server.balances(&b.plan, &b.visa.id).0, -150000, "Visa");
    assert_eq!(server.balances(&b.plan, &b.line.id).0, 0, "Credit Line");
    let october = b.check(
        &server,
        "2026-10",
        [e(vp, 100000, -50000, 50000, 0, 0), zero(lp), zero(g), zero(h)],
        "payment from credit",
    );
    assert_matches(
        &october,
        &json!({"income": 1000000, "cash_advances": 0, "assigned": 100000, "ready_to_assign": 900000}),
        "October",
    );
}

#[test]
fn spec_20_4_money_in_credit_moved_between_cards_changes_nothing() {
    // Visa and Credit Line are both in credit (80.00 and 70.00 after the moves). Moving
    // 30.00 from Line to Visa is 30.00 of cash out of one and 30.00 of cash into the other,
    // so n = 0 and nothing changes.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let (vp, lp, g, h) = (&b.visa_payment, &b.line_payment, &b.groceries, &b.household);
    b.txn(&server, &b.checking, "2026-10-01", 1000000, RTA);
    b.transfer(&server, &b.checking, &b.visa, "2026-10-02", -50000);
    b.transfer(&server, &b.checking, &b.line, "2026-10-03", -100000);
    b.transfer(&server, &b.line, &b.visa, "2026-10-05", -30000);
    assert_eq!(server.balances(&b.plan, &b.visa.id).0, 80000, "Visa");
    assert_eq!(server.balances(&b.plan, &b.line.id).0, 70000, "Credit Line");
    let october = b.check(
        &server,
        "2026-10",
        [zero(vp), zero(lp), zero(g), zero(h)],
        "credit moved",
    );
    assert_matches(
        &october,
        &json!({"income": 1000000, "cash_advances": 0, "ready_to_assign": 1000000}),
        "October",
    );
}

// ---- 20.5: the example ----

/// 20.5's plan: Checking starts with 1000.00 on 2026-10-01, Visa (created with no starting
/// balance) and Groceries, the plan's only user category, with 200.00 assigned to it in
/// October. Returns the plan, Visa's id, its payment category and Groceries.
fn example(server: &Server) -> (String, String, String, String) {
    let plan = server.plan_id("Household");
    let checking = server.create_account(
        &plan,
        &json!({"name": "Checking", "type": "checking", "starting_balance": 1000000, "starting_date": "2026-10-01"}),
    );
    let visa = Card::from(&server.create_account(
        &plan,
        &json!({"name": "Visa", "type": "creditCard"}),
    ));
    let group = id_of(&server.create_group(&plan, "Everyday"));
    let groceries = id_of(&server.create_category(&plan, &group, "Groceries"));
    server.assign(&plan, "2026-10", &groceries, 200000);
    let post = |body: Value| {
        server.create_transaction(&plan, &body);
    };
    post(json!({"account_id": visa.id, "date": "2026-10-05", "amount": -100000, "category_id": groceries}));
    post(json!({"account_id": id_of(&checking), "date": "2026-10-20", "amount": -150000, "payee_id": visa.payee}));
    post(json!({"account_id": visa.id, "date": "2026-10-25", "amount": 25000, "category_id": RTA}));
    post(json!({"account_id": visa.id, "date": "2026-11-03", "amount": -120000, "category_id": groceries}));
    (plan, visa.id, visa.payment, groceries)
}

#[test]
fn spec_20_5_example_matches_october() {
    let server = Server::start();
    let (plan, _, vp, g) = example(&server);
    let got = server.month(&plan, "2026-10");
    assert_matches(
        &got,
        &json!({"month": "2026-10", "income": 1025000, "cash_advances": 0, "assigned": 200000,
                "activity": -100000, "cash_overspending_last_month": 0, "left_over_from_last_month": 0,
                "assigned_in_future": 0, "ready_to_assign": 825000,
                "categories": [e(&vp, 0, 0, 0, 0, 0), e(&g, 200000, -100000, 100000, 0, 0)]}),
        "20.5's October",
    );
    assert_month_identity(&got);
}

#[test]
fn spec_20_5_example_matches_november() {
    let server = Server::start();
    let (plan, _, vp, g) = example(&server);
    let got = server.month(&plan, "2026-11");
    assert_matches(
        &got,
        &json!({"month": "2026-11", "income": 0, "cash_advances": 0, "assigned": 0,
                "activity": -120000, "cash_overspending_last_month": 0, "left_over_from_last_month": 825000,
                "assigned_in_future": 0, "ready_to_assign": 825000,
                "categories": [e(&vp, 0, 25000, 25000, 0, 0), e(&g, 0, -120000, -20000, 0, 20000)]}),
        "20.5's November",
    );
    assert_month_identity(&got);
}

#[test]
fn spec_20_5_visa_owes_45_and_its_payment_category_holds_25() {
    let server = Server::start();
    let (plan, visa, vp, _) = example(&server);
    assert_eq!(server.balances(&plan, &visa).0, -45000, "Visa's balance");
    assert_matches(
        &server.month_entry(&plan, "2026-12", &vp),
        &e(&vp, 0, 0, 25000, 0, 0),
        "December's payment entry",
    );
}
