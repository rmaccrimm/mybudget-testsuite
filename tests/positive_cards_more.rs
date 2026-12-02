//! SPEC section 20 where a card's lines change through other sections: a reconciliation
//! adjustment (14.2) is a line dated by its own date, so 20.1 cuts it in date order, and
//! reassigning a category (13.3) moves both parts of a card line with it.
//!
//! Amounts are in thousandths, as in the spec's examples: 50000 is 50.00.

use mybudget_testsuite::{
    Card, CreditBudget, Server, assert_matches, assert_month_identity, assert_status,
    credit_entry as e, id_of, json, zero_entry as zero,
};

const RTA: &str = "ready_to_assign";

#[test]
fn spec_20_1_a_reconciliation_adjustment_is_cut_by_its_date() {
    // 14.2 dates the adjustment the 5th, though it's made after the spending on the 10th, and
    // 20.1 takes lines in date order. Visa's debt is uncleared (8.1), so its cleared balance
    // is 0 and reconciling to 150.00 adds 150.00. In date order the adjustment takes Visa from
    // 0 to 150.00, all of it above 0: income. The spending then takes Visa from 150.00 to
    // 50.00, all of it cash, so Groceries spends its own money and Visa owes nothing. Taken in
    // the order they were made, the spending would put 100.00 on Visa first, and the
    // adjustment's 100.00 credit part would pay that off, leaving 50.00 of income instead.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    b.assign(&server, "2026-10", &b.groceries, 100000);
    b.txn(&server, &b.visa, "2026-10-10", -100000, &b.groceries);
    let path = format!("/plans/{}/accounts/{}/reconcile", b.plan, b.visa.id);
    let res = server.post(&path, &json!({"balance": 150000, "date": "2026-10-05"}));
    assert_status(&res, 200, "POST reconcile");
    assert_eq!(res.json()["adjustment"]["amount"], 150000, "the adjustment");
    assert_eq!(
        server.balances(&b.plan, &b.visa.id).0,
        50000,
        "Visa's balance"
    );

    let october = b.check(
        &server,
        "2026-10",
        [
            zero(&b.visa_payment),
            zero(&b.line_payment),
            e(&b.groceries, 100000, -100000, 0, 0, 0),
            zero(&b.household),
        ],
        "a reconciliation dated before the spending",
    );
    assert_matches(
        &october,
        &json!({"income": 150000, "assigned": 100000, "activity": -100000,
                "left_over_from_last_month": 0, "assigned_in_future": 0,
                "ready_to_assign": 50000}),
        "October",
    );

    let november = b.check(
        &server,
        "2026-11",
        [
            zero(&b.visa_payment),
            zero(&b.line_payment),
            zero(&b.groceries),
            zero(&b.household),
        ],
        "a reconciliation dated before the spending",
    );
    assert_matches(
        &november,
        &json!({"left_over_from_last_month": 50000, "ready_to_assign": 50000}),
        "November",
    );
}

#[test]
fn spec_20_2_a_reconciliation_that_takes_a_card_below_zero_is_income_only_above_zero() {
    // Visa's 50.00 statement credit is income (8.2). Its cleared balance is 0 (8.1), so
    // reconciling to -80.00 adds -80.00 on the 15th (14.2), taking Visa to -30.00. 20.1 cuts
    // that adjustment at 0: -50.00 of it is a cash part, which is negative income (20.2), and
    // -30.00 is a credit part, which changes nothing (12.6). October's income is therefore 0:
    // not -30.00, as if all of the adjustment were cash, and not 50.00, as if none of it were.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    b.txn(&server, &b.visa, "2026-10-01", 50000, RTA);
    let path = format!("/plans/{}/accounts/{}/reconcile", b.plan, b.visa.id);
    let res = server.post(&path, &json!({"balance": -80000, "date": "2026-10-15"}));
    assert_status(&res, 200, "POST reconcile");
    assert_eq!(res.json()["adjustment"]["amount"], -80000, "the adjustment");
    assert_eq!(
        server.balances(&b.plan, &b.visa.id).0,
        -30000,
        "Visa's balance"
    );

    let october = b.check(
        &server,
        "2026-10",
        [
            zero(&b.visa_payment),
            zero(&b.line_payment),
            zero(&b.groceries),
            zero(&b.household),
        ],
        "a reconciliation taking a card below 0",
    );
    assert_matches(
        &october,
        &json!({"income": 0, "assigned": 0, "activity": 0,
                "left_over_from_last_month": 0, "assigned_in_future": 0,
                "ready_to_assign": 0}),
        "October",
    );
}

#[test]
fn spec_13_3_reassigning_a_card_line_moves_both_of_its_parts() {
    // Visa is at 50.00 after a 50.00 statement credit (8.2). Its 80.00 of Dining spending on
    // the 5th is cut into 50.00 of cash and 30.00 of credit (20.1). Dining has 40.00 assigned,
    // and its cash spending leaves it at -10.00, so none of the 30.00 is funded (12.2): it's
    // credit overspending, and 10.00 is cash overspending (12.3). Deleting Dining with
    // reassign_to Groceries (13.3) moves both parts to Groceries and adds its 40.00 there. So
    // Groceries shows the same figures Dining had. October's Ready to Assign is 10.00. The
    // 10.00 of cash overspending comes out of November (11.6, 11.7), which leaves 0.
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let dining = id_of(&server.create_category(&b.plan, &b.group, "Dining"));
    b.assign(&server, "2026-10", &dining, 40000);
    b.txn(&server, &b.visa, "2026-10-01", 50000, RTA);
    b.txn(&server, &b.visa, "2026-10-05", -80000, &dining);
    let path = format!(
        "/plans/{}/categories/{}?reassign_to={}",
        b.plan, dining, b.groceries
    );
    let res = server.delete(&path);
    assert_status(&res, 204, "DELETE Dining, reassigning to Groceries");

    let october = b.check(
        &server,
        "2026-10",
        [
            zero(&b.visa_payment),
            zero(&b.line_payment),
            e(&b.groceries, 40000, -80000, -40000, 10000, 30000),
            zero(&b.household),
        ],
        "Dining reassigned to Groceries",
    );
    assert_matches(
        &october,
        &json!({"income": 50000, "assigned": 40000, "activity": -80000,
                "cash_overspending_last_month": 0, "left_over_from_last_month": 0,
                "assigned_in_future": 0, "ready_to_assign": 10000}),
        "October",
    );

    let november = b.check(
        &server,
        "2026-11",
        [
            zero(&b.visa_payment),
            zero(&b.line_payment),
            zero(&b.groceries),
            zero(&b.household),
        ],
        "Dining reassigned to Groceries",
    );
    assert_matches(
        &november,
        &json!({"cash_overspending_last_month": 10000, "left_over_from_last_month": 10000,
                "ready_to_assign": 0}),
        "November",
    );
}

#[test]
fn spec_20_1_a_starting_balance_is_cut_in_date_order_with_the_other_lines() {
    // Visa starts with 100.00 dated the 15th (5.3), made when the account is, before anything
    // else. On the 5th it spends 80.00 on Groceries. 20.1 takes the lines in date order, so the
    // spending comes first: Visa goes to -80.00, all of it credit. Then the starting balance
    // takes Visa to 20.00: 20.00 of it is above 0, which is income (20.2), and the rest is a
    // credit part that changes nothing (12.6). Taken in the order they were made, the starting
    // balance would come first as cash: 100.00 of income, and the spending would be cash
    // overspending of 80.00 rather than credit.
    let server = Server::start();
    let plan = server.plan_id("Household");
    let everyday = id_of(&server.create_group(&plan, "Everyday"));
    let groceries = id_of(&server.create_category(&plan, &everyday, "Groceries"));
    let visa = Card::from(&server.create_account(
        &plan,
        &json!({"name": "Visa", "type": "creditCard", "starting_balance": 100000,
                "starting_date": "2026-10-15"}),
    ));
    server.create_transaction(
        &plan,
        &json!({"account_id": visa.id, "date": "2026-10-05", "amount": -80000,
                "category_id": groceries}),
    );

    let october = server.month(&plan, "2026-10");
    assert_matches(
        &october,
        &json!({"income": 20000, "assigned": 0, "activity": -80000,
                "left_over_from_last_month": 0, "assigned_in_future": 0,
                "ready_to_assign": 20000,
                "categories": [
                    zero(&visa.payment),
                    e(&groceries, 0, -80000, -80000, 0, 80000)]}),
        "October",
    );
    assert_month_identity(&october);
    assert_eq!(server.balances(&plan, &visa.id).0, 20000, "Visa's balance");
}
