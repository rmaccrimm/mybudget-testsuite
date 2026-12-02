//! SPEC section 16: uncategorized transactions, with what it changes in 10.2, 3.5 (the
//! `uncategorized` filter) and section 15 (they are saved like the rest, in version 1).

use mybudget_testsuite::*;

const RTA: &str = "ready_to_assign";

/// The month entry of Uncategorized (16.3).
fn uncat(
    assigned: i64,
    activity: i64,
    available: i64,
    cash_overspending: i64,
    credit_overspending: i64,
) -> Value {
    json!({"category_id": null, "assigned": assigned, "activity": activity, "available": available,
           "cash_overspending": cash_overspending, "credit_overspending": credit_overspending})
}

/// Asserts that the month's `uncategorized` entry is exactly `want` (with all six fields)
/// and that the month satisfies 11.7's identity. Returns the month.
fn check_uncat(server: &Server, plan: &str, month: &str, want: Value, what: &str) -> Value {
    let got = server.month(plan, month);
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

/// Creates a transaction in `account` with no `category_id` field; returns it.
fn bare(server: &Server, plan: &str, account: &Acct, date: &str, amount: i64) -> Value {
    server.create_transaction(
        plan,
        &json!({"account_id": account.id, "date": date, "amount": amount}),
    )
}

/// The ids listed by `GET /plans/{plan}/transactions?{query}`.
fn listed(server: &Server, plan: &str, query: &str) -> Vec<String> {
    ids_of(&server.transactions_where(plan, query))
}

// ---- 16.5's plan ----

struct Example {
    plan: String,
    checking: Acct,
    visa: Card,
    groceries: String,
    shop: String,
}

/// 16.5's example: Checking starts with 1000.00 and Visa with 0 on 2026-10-01, Groceries is
/// the only user category, October assigns 300.00 to it, and with no category Checking
/// spends 50.00 on the 10th, Visa spends 40.00 on the 12th and Checking receives 20.00 on
/// the 15th.
fn example(server: &Server) -> Example {
    let plan = server.plan_id("Household");
    let checking = Acct::from(&server.create_account(
        &plan,
        &json!({"name": "Checking", "type": "checking", "starting_balance": 1000000, "starting_date": "2026-10-01"}),
    ));
    let visa = Card::from(&server.create_account(
        &plan,
        &json!({"name": "Visa", "type": "creditCard", "starting_balance": 0, "starting_date": "2026-10-01"}),
    ));
    let group = id_of(&server.create_group(&plan, "Everyday"));
    let groceries = id_of(&server.create_category(&plan, &group, "Groceries"));
    server.assign(&plan, "2026-10", &groceries, 300000);
    let shop = id_of(&bare(server, &plan, &checking, "2026-10-10", -50000));
    bare(server, &plan, &visa.acct(), "2026-10-12", -40000);
    bare(server, &plan, &checking, "2026-10-15", 20000);
    Example {
        plan,
        checking,
        visa,
        groceries,
        shop,
    }
}

// ---- 16.5 ----

#[test]
fn spec_16_5_example_october_and_november() {
    let server = Server::start();
    let ex = example(&server);
    let oct = server.month(&ex.plan, "2026-10");
    assert_matches(
        &oct,
        &json!({"month": "2026-10", "income": 1000000, "cash_advances": 0, "assigned": 300000,
                "activity": -70000, "cash_overspending_last_month": 0, "left_over_from_last_month": 0,
                "assigned_in_future": 0, "ready_to_assign": 700000,
                "uncategorized": {"category_id": null, "assigned": 0, "activity": -70000, "available": -70000,
                                  "cash_overspending": 30000, "credit_overspending": 40000},
                "categories": [
                    {"category_id": ex.visa.payment, "assigned": 0, "activity": 0, "available": 0,
                     "cash_overspending": 0, "credit_overspending": 0},
                    {"category_id": ex.groceries, "assigned": 300000, "activity": 0, "available": 300000,
                     "cash_overspending": 0, "credit_overspending": 0}]}),
        "16.5's October",
    );
    let nov = server.month(&ex.plan, "2026-11");
    assert_matches(
        &nov,
        &json!({"month": "2026-11", "income": 0, "cash_advances": 0, "assigned": 0,
                "activity": 0, "cash_overspending_last_month": 30000, "left_over_from_last_month": 700000,
                "assigned_in_future": 0, "ready_to_assign": 670000,
                "uncategorized": {"category_id": null, "assigned": 0, "activity": 0, "available": 0,
                                  "cash_overspending": 0, "credit_overspending": 0},
                "categories": [
                    {"category_id": ex.visa.payment, "assigned": 0, "activity": 0, "available": 0,
                     "cash_overspending": 0, "credit_overspending": 0},
                    {"category_id": ex.groceries, "assigned": 0, "activity": 0, "available": 300000,
                     "cash_overspending": 0, "credit_overspending": 0}]}),
        "16.5's November",
    );
}

#[test]
fn spec_16_5_example_after_categorizing_the_shop() {
    let server = Server::start();
    let ex = example(&server);
    let got =
        server.patch_transaction_ok(&ex.plan, &ex.shop, &json!({"category_id": ex.groceries}));
    assert_eq!(got["category_id"], json!(ex.groceries), "{got}");
    let oct = check_uncat(
        &server,
        &ex.plan,
        "2026-10",
        uncat(0, -20000, -20000, 0, 20000),
        "after categorizing",
    );
    assert_matches(
        &oct,
        &json!({"categories": [
            {"category_id": ex.visa.payment, "assigned": 0, "activity": 20000, "available": 20000,
             "cash_overspending": 0, "credit_overspending": 0},
            {"category_id": ex.groceries, "assigned": 300000, "activity": -50000, "available": 250000,
             "cash_overspending": 0, "credit_overspending": 0}]}),
        "October after categorizing",
    );
    assert_matches(
        &server.month_entry(&ex.plan, "2026-10", &ex.visa.payment),
        &json!({"activity": 20000, "available": 20000}),
        "GET Visa's payment entry",
    );
    assert_matches(
        &server.month_entry(&ex.plan, "2026-10", &ex.groceries),
        &json!({"activity": -50000, "available": 250000}),
        "GET Groceries' entry",
    );
    let nov = server.month(&ex.plan, "2026-11");
    assert_matches(
        &nov,
        &json!({"cash_overspending_last_month": 0, "ready_to_assign": 700000}),
        "November after categorizing",
    );
    let _ = ex.checking;
}

// ---- 16.1 ----

#[test]
fn spec_16_1_only_on_budget_transactions_without_a_category_are_uncategorized() {
    let server = Server::start();
    let b = Budget::new(&server);
    let p = &b.plan;
    let mut yes = Vec::new();
    // Ordinary transactions in every on-budget account, with no category or a null one.
    for account in [&b.checking, &b.savings, &b.wallet, &b.visa, &b.loc] {
        yes.push(id_of(&bare(&server, p, account, "2026-10-04", -100)));
        yes.push(id_of(&server.create_transaction(
            p,
            &json!({"account_id": account.id, "date": "2026-10-04", "amount": 100, "category_id": null}),
        )));
    }
    // Tracking transactions have no category, but aren't uncategorized.
    for account in [&b.house, &b.mortgage] {
        bare(&server, p, account, "2026-10-04", 300);
    }
    // Categorized ones.
    server.create_transaction(p, &b.spend(-200));
    server.create_transaction(
        p,
        &json!({"account_id": b.visa.id, "date": "2026-10-04", "amount": -5, "category_id": RTA}),
    );
    // A split: its own category_id is null.
    let split = server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-04", "amount": -30,
                "subtransactions": [{"amount": -10, "category_id": b.groceries},
                                    {"amount": -20, "category_id": b.household}]}),
    );
    assert_eq!(split["category_id"], Value::Null);
    // A transfer between two on-budget accounts: both halves have a null category_id.
    let out = server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-04", "amount": -40, "payee_id": b.visa.payee}),
    );
    assert_eq!(out["category_id"], Value::Null);
    // A transfer between two tracking accounts.
    server.create_transaction(
        p,
        &json!({"account_id": b.house.id, "date": "2026-10-04", "amount": -50, "payee_id": b.mortgage.payee}),
    );
    // A transfer to a tracking account with a category.
    server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-04", "amount": -60,
                "payee_id": b.house.payee, "category_id": b.groceries}),
    );

    let all = ids_of(&server.transactions(p));
    let want_yes: Vec<String> = all.iter().filter(|id| yes.contains(id)).cloned().collect();
    let want_no: Vec<String> = all.iter().filter(|id| !yes.contains(id)).cloned().collect();
    assert_eq!(want_yes.len(), yes.len());
    assert_eq!(
        listed(&server, p, "uncategorized=true"),
        want_yes,
        "uncategorized=true"
    );
    assert_eq!(
        listed(&server, p, "uncategorized=false"),
        want_no,
        "uncategorized=false"
    );
}

#[test]
fn spec_16_1_on_budget_half_of_a_tracking_transfer_can_be_uncategorized() {
    let server = Server::start();
    let b = Budget::new(&server);
    let p = &b.plan;
    for (from, to) in [(&b.checking, &b.house), (&b.mortgage, &b.visa)] {
        let first = server.create_transaction(
            p,
            &json!({"account_id": from.id, "date": "2026-10-05", "amount": -100, "payee_id": to.payee}),
        );
        let second = server.transaction(p, &str_field(&first, "transfer_transaction_id"));
        let first = server.transaction(p, &id_of(&first));
        assert_eq!(first["category_id"], Value::Null, "{first}");
        assert_eq!(second["category_id"], Value::Null, "{second}");
    }
    // Only the on-budget halves are uncategorized.
    let on_budget: Vec<String> = server
        .transactions(p)
        .iter()
        .filter(|t| t["account_id"] == json!(b.checking.id) || t["account_id"] == json!(b.visa.id))
        .map(id_of)
        .collect();
    assert_eq!(on_budget.len(), 2);
    assert_eq!(listed(&server, p, "uncategorized=true"), on_budget);
}

#[test]
fn spec_16_1_splits_and_on_budget_transfers_change_nothing_in_uncategorized() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    b.txn(&server, &b.checking, "2026-10-01", 100000, RTA);
    server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-04", "amount": -3000,
                "subtransactions": [{"amount": -1000, "category_id": b.groceries},
                                    {"amount": -2000, "category_id": RTA}]}),
    );
    b.transfer(&server, &b.checking, &b.savings, "2026-10-05", -5000);
    b.transfer(&server, &b.checking, &b.visa, "2026-10-06", -7000);
    b.transfer(&server, &b.line, &b.visa, "2026-10-07", -9000);
    for month in ["2026-10", "2026-11"] {
        check_uncat(
            &server,
            p,
            month,
            uncat(0, 0, 0, 0, 0),
            "splits and transfers",
        );
    }
}

// ---- 16.2 ----

#[test]
fn spec_16_2_uncategorized_cash_spending_comes_out_of_next_months_ready_to_assign() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    b.txn(&server, &b.checking, "2026-10-01", 100000, RTA);
    bare(&server, p, &b.checking, "2026-10-05", -30000);
    bare(&server, p, &b.wallet, "2026-10-06", -5000);
    let oct = check_uncat(
        &server,
        p,
        "2026-10",
        uncat(0, -35000, -35000, 35000, 0),
        "cash spending",
    );
    assert_matches(
        &oct,
        &json!({"income": 100000, "assigned": 0, "activity": -35000, "cash_overspending_last_month": 0,
                "ready_to_assign": 100000}),
        "October",
    );
    let nov = check_uncat(&server, p, "2026-11", uncat(0, 0, 0, 0, 0), "cash spending");
    assert_matches(
        &nov,
        &json!({"income": 0, "activity": 0, "cash_overspending_last_month": 35000,
                "left_over_from_last_month": 100000, "ready_to_assign": 65000}),
        "November",
    );
    let dec = server.month(p, "2026-12");
    assert_matches(
        &dec,
        &json!({"cash_overspending_last_month": 0, "left_over_from_last_month": 65000, "ready_to_assign": 65000}),
        "December",
    );
}

#[test]
fn spec_16_2_uncategorized_inflow_carries_over_and_is_not_income() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    b.txn(&server, &b.checking, "2026-10-01", 100000, RTA);
    let inflow = id_of(&bare(&server, p, &b.checking, "2026-10-15", 20000));
    let oct = check_uncat(
        &server,
        p,
        "2026-10",
        uncat(0, 20000, 20000, 0, 0),
        "inflow",
    );
    assert_matches(
        &oct,
        &json!({"income": 100000, "activity": 20000, "ready_to_assign": 100000}),
        "October",
    );
    for month in ["2026-11", "2026-12", "2027-03"] {
        let m = check_uncat(
            &server,
            p,
            month,
            uncat(0, 0, 20000, 0, 0),
            "inflow carried",
        );
        assert_matches(
            &m,
            &json!({"income": 0, "activity": 0, "cash_overspending_last_month": 0, "ready_to_assign": 100000}),
            month,
        );
    }
    check_uncat(
        &server,
        p,
        "2026-09",
        uncat(0, 0, 0, 0, 0),
        "before the inflow",
    );

    // Spending more than it holds in November overspends it.
    bare(&server, p, &b.wallet, "2026-11-03", -30000);
    check_uncat(
        &server,
        p,
        "2026-11",
        uncat(0, -30000, -10000, 10000, 0),
        "November spending",
    );
    let dec = check_uncat(
        &server,
        p,
        "2026-12",
        uncat(0, 0, 0, 0, 0),
        "after November's spending",
    );
    assert_matches(
        &dec,
        &json!({"cash_overspending_last_month": 10000, "ready_to_assign": 90000}),
        "December",
    );

    // Categorizing the inflow to Ready to Assign makes it income.
    server.patch_transaction_ok(p, &inflow, &json!({"category_id": RTA}));
    let oct = check_uncat(
        &server,
        p,
        "2026-10",
        uncat(0, 0, 0, 0, 0),
        "inflow categorized",
    );
    assert_matches(
        &oct,
        &json!({"income": 120000, "activity": 0, "ready_to_assign": 120000}),
        "October after categorizing",
    );
    check_uncat(
        &server,
        p,
        "2026-11",
        uncat(0, -30000, -30000, 30000, 0),
        "inflow categorized",
    );
    let dec = server.month(p, "2026-12");
    assert_matches(
        &dec,
        &json!({"cash_overspending_last_month": 30000, "ready_to_assign": 90000}),
        "December after categorizing",
    );
}

#[test]
fn spec_16_2_uncategorized_money_funds_uncategorized_credit_spending() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    bare(&server, p, &b.checking, "2026-10-02", 50000);
    bare(&server, p, &b.visa, "2026-10-05", -30000);
    let oct = check_uncat(
        &server,
        p,
        "2026-10",
        uncat(0, 20000, 20000, 0, 0),
        "funded",
    );
    assert_matches(
        &oct,
        &json!({"income": 0, "activity": 20000, "ready_to_assign": 0}),
        "October",
    );
    b.check(
        &server,
        "2026-10",
        [
            credit_entry(&b.visa_payment, 0, 30000, 30000, 0, 0),
            zero_entry(&b.line_payment),
            zero_entry(&b.groceries),
            zero_entry(&b.household),
        ],
        "funded",
    );
    let nov = check_uncat(&server, p, "2026-11", uncat(0, 0, 20000, 0, 0), "funded");
    assert_matches(
        &nov,
        &json!({"cash_overspending_last_month": 0, "ready_to_assign": 0}),
        "November",
    );
}

#[test]
fn spec_16_2_unfunded_uncategorized_credit_spending_is_debt() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    b.txn(&server, &b.checking, "2026-10-01", 100000, RTA);
    bare(&server, p, &b.visa, "2026-10-05", -40000);
    let oct = check_uncat(
        &server,
        p,
        "2026-10",
        uncat(0, -40000, -40000, 0, 40000),
        "unfunded",
    );
    assert_matches(
        &oct,
        &json!({"activity": -40000, "ready_to_assign": 100000}),
        "October",
    );
    b.check(
        &server,
        "2026-10",
        [
            zero_entry(&b.visa_payment),
            zero_entry(&b.line_payment),
            zero_entry(&b.groceries),
            zero_entry(&b.household),
        ],
        "unfunded",
    );
    // Credit overspending isn't taken from next month's Ready to Assign.
    let nov = check_uncat(&server, p, "2026-11", uncat(0, 0, 0, 0, 0), "unfunded");
    assert_matches(
        &nov,
        &json!({"cash_overspending_last_month": 0, "ready_to_assign": 100000}),
        "November",
    );
    // A credit line categorized to Ready to Assign isn't Uncategorized spending (12.6).
    b.txn(&server, &b.line, "2026-10-06", -9000, RTA);
    check_uncat(
        &server,
        p,
        "2026-10",
        uncat(0, -40000, -40000, 0, 40000),
        "with a Ready to Assign line",
    );
}

#[test]
fn spec_16_2_carried_uncategorized_money_funds_credit_accounts_in_creation_order() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    bare(&server, p, &b.checking, "2026-10-02", 50000);
    // Credit Line's spending is entered first, but Visa was created first.
    bare(&server, p, &b.line, "2026-11-03", -40000);
    bare(&server, p, &b.visa, "2026-11-04", -40000);
    check_uncat(
        &server,
        p,
        "2026-10",
        uncat(0, 50000, 50000, 0, 0),
        "October",
    );
    let nov = check_uncat(
        &server,
        p,
        "2026-11",
        uncat(0, -80000, -30000, 0, 30000),
        "November",
    );
    assert_matches(
        &nov,
        &json!({"activity": -80000, "ready_to_assign": 0}),
        "November",
    );
    b.check(
        &server,
        "2026-11",
        [
            credit_entry(&b.visa_payment, 0, 40000, 40000, 0, 0),
            credit_entry(&b.line_payment, 0, 10000, 10000, 0, 0),
            zero_entry(&b.groceries),
            zero_entry(&b.household),
        ],
        "November",
    );
    let dec = check_uncat(&server, p, "2026-12", uncat(0, 0, 0, 0, 0), "December");
    assert_matches(
        &dec,
        &json!({"cash_overspending_last_month": 0}),
        "December",
    );
}

#[test]
fn spec_16_2_uncategorized_credit_refunds_fund_spending_like_any_category() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    // Credit Line owes 15.00 from the start, so its refund below is a credit refund (section 20).
    b.txn(&server, &b.line, "2026-10-01", -15000, RTA);
    bare(&server, p, &b.line, "2026-10-03", 15000);
    bare(&server, p, &b.visa, "2026-10-05", -40000);
    // Funds are Credit Line's 15.00 refund, which all goes to Visa's spending.
    check_uncat(
        &server,
        p,
        "2026-10",
        uncat(0, -25000, -25000, 0, 25000),
        "refund",
    );
    b.check(
        &server,
        "2026-10",
        [
            credit_entry(&b.visa_payment, 0, 15000, 15000, 0, 0),
            credit_entry(&b.line_payment, 0, -15000, -15000, 15000, 0),
            zero_entry(&b.groceries),
            zero_entry(&b.household),
        ],
        "refund",
    );
}

#[test]
fn spec_16_2_uncategorized_halves_of_tracking_transfers_count() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    b.txn(&server, &b.checking, "2026-10-01", 100000, RTA);
    // Money leaves the plan from Checking, and enters it in Wallet, both uncategorized.
    server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -50000, "payee_id": b.house.payee}),
    );
    server.create_transaction(
        p,
        &json!({"account_id": b.mortgage.id, "date": "2026-10-06", "amount": -20000, "payee_id": b.wallet.payee}),
    );
    // Tracking accounts alone never count.
    bare(&server, p, &b.house, "2026-10-07", 99000);
    let oct = check_uncat(
        &server,
        p,
        "2026-10",
        uncat(0, -30000, -30000, 30000, 0),
        "transfers",
    );
    assert_matches(
        &oct,
        &json!({"income": 100000, "activity": -30000}),
        "October",
    );
    let nov = server.month(p, "2026-11");
    assert_matches(
        &nov,
        &json!({"cash_overspending_last_month": 30000, "ready_to_assign": 70000}),
        "November",
    );
}

#[test]
fn spec_16_2_uncategorized_assigned_is_always_zero() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    b.txn(&server, &b.checking, "2026-10-01", 100000, RTA);
    bare(&server, p, &b.checking, "2026-10-05", -10000);
    b.assign(&server, "2026-10", &b.groceries, 40000);
    b.assign(&server, "2026-10", &b.visa_payment, 5000);
    let oct = check_uncat(
        &server,
        p,
        "2026-10",
        uncat(0, -10000, -10000, 10000, 0),
        "assigned",
    );
    assert_matches(
        &oct,
        &json!({"assigned": 45000, "ready_to_assign": 55000}),
        "October",
    );
}

#[test]
fn spec_16_2_changes_to_uncategorized_transactions_move_its_entry() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    b.txn(&server, &b.checking, "2026-10-01", 100000, RTA);
    let spent = id_of(&b.txn(&server, &b.checking, "2026-10-05", -10000, &b.groceries));
    check_uncat(&server, p, "2026-10", uncat(0, 0, 0, 0, 0), "categorized");
    server.patch_transaction_ok(p, &spent, &json!({"category_id": null}));
    check_uncat(
        &server,
        p,
        "2026-10",
        uncat(0, -10000, -10000, 10000, 0),
        "category removed",
    );
    assert_eq!(b.entry(&server, "2026-10", &b.groceries)["activity"], 0);
    server.patch_transaction_ok(p, &spent, &json!({"amount": -12000, "date": "2026-11-02"}));
    check_uncat(
        &server,
        p,
        "2026-10",
        uncat(0, 0, 0, 0, 0),
        "moved to November",
    );
    check_uncat(
        &server,
        p,
        "2026-11",
        uncat(0, -12000, -12000, 12000, 0),
        "moved to November",
    );
    // Emptying a split's subtransactions leaves it uncategorized (10.4).
    let split = server.create_transaction(
        p,
        &json!({"account_id": b.wallet.id, "date": "2026-11-03", "amount": -3000,
                "subtransactions": [{"amount": -1000, "category_id": b.groceries},
                                    {"amount": -2000, "category_id": b.household}]}),
    );
    server.patch_transaction_ok(p, &id_of(&split), &json!({"subtransactions": []}));
    check_uncat(
        &server,
        p,
        "2026-11",
        uncat(0, -15000, -15000, 15000, 0),
        "emptied split",
    );
    assert_eq!(server.delete_transaction(p, &spent).status, 204);
    check_uncat(
        &server,
        p,
        "2026-11",
        uncat(0, -3000, -3000, 3000, 0),
        "after deleting",
    );
}

// ---- 16.3 ----

#[test]
fn spec_16_3_every_month_has_an_uncategorized_entry() {
    let server = Server::start();
    let plan = server.plan_id("Empty");
    for month in ["1900-01", "2026-10", "2999-12"] {
        let m = server.month(&plan, month);
        let entry = &m["uncategorized"];
        assert_fields(
            entry,
            &MONTH_ENTRY_FIELDS,
            &format!("{month}'s uncategorized"),
        );
        assert_matches(
            entry,
            &uncat(0, 0, 0, 0, 0),
            &format!("{month}'s uncategorized"),
        );
    }
    let b = CreditBudget::new(&server);
    for month in ["1900-01", "2026-10", "2999-12"] {
        check_uncat(
            &server,
            &b.plan,
            month,
            uncat(0, 0, 0, 0, 0),
            "no transactions",
        );
    }
}

#[test]
fn spec_16_3_uncategorized_is_not_in_the_months_categories() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    bare(&server, p, &b.checking, "2026-10-05", -10000);
    bare(&server, p, &b.visa, "2026-10-06", -10000);
    for month in ["2026-10", "2026-11"] {
        let m = server.month(p, month);
        let ids: Vec<Value> = m["categories"]
            .as_array()
            .unwrap_or_else(|| panic!("no categories: {m}"))
            .iter()
            .map(|e| e["category_id"].clone())
            .collect();
        assert_eq!(
            ids,
            vec![
                json!(b.visa_payment),
                json!(b.line_payment),
                json!(b.groceries),
                json!(b.household)
            ],
            "{month}: {m}"
        );
    }
}

#[test]
fn spec_16_3_uncategorized_has_no_path_of_its_own() {
    let server = Server::start();
    let b = CreditBudget::new(&server);
    let p = &b.plan;
    bare(&server, p, &b.checking, "2026-10-05", -10000);
    for rest in [
        "/months/2026-10/categories/uncategorized",
        "/months/2026-10/categories/null",
        "/months/2026-10/categories/Uncategorized",
        "/months/2026-10/uncategorized",
        "/categories/uncategorized",
        "/categories/null",
    ] {
        let path = format!("/plans/{p}{rest}");
        assert_error(&server.get(&path), 404, &format!("GET {rest}"));
        assert_error(
            &server.patch(&path, &json!({"assigned": 1000})),
            404,
            &format!("PATCH {rest}"),
        );
    }
    check_uncat(
        &server,
        p,
        "2026-10",
        uncat(0, -10000, -10000, 10000, 0),
        "after the 404s",
    );
}

// ---- 16.4 ----

#[test]
fn spec_16_4_example() {
    let server = Server::start();
    let plan = server.plan_id("Household");
    let checking = Acct::from(&server.create_account(
        &plan,
        &json!({"name": "Checking", "type": "checking", "starting_balance": 2500000, "starting_date": "2026-10-01"}),
    ));
    let group = id_of(&server.create_group(&plan, "Everyday"));
    let groceries = id_of(&server.create_category(&plan, &group, "Groceries"));
    server.create_transaction(
        &plan,
        &json!({"account_id": checking.id, "date": "2026-10-04", "amount": -120000,
                "payee_name": "Corner Shop", "category_id": groceries, "memo": "weekly shop"}),
    );
    let power = server.create_transaction(
        &plan,
        &json!({"account_id": checking.id, "date": "2026-10-20", "amount": -64990,
                "payee_name": "Power Co", "cleared": "cleared", "approved": false}),
    );
    let power_payee = str_field(&power, "payee_id");
    let res = server.get(&format!("/plans/{plan}/transactions?uncategorized=true"));
    assert_status(&res, 200, "GET ?uncategorized=true");
    assert_matches(
        &res.json(),
        &json!([{"id": id_of(&power), "account_id": checking.id, "date": "2026-10-20", "amount": -64990,
                 "payee_id": power_payee, "category_id": null, "memo": null,
                 "cleared": "cleared", "approved": false, "flag_color": null,
                 "transfer_account_id": null, "transfer_transaction_id": null, "subtransactions": []}]),
        "16.4's example",
    );
}

#[test]
fn spec_16_4_true_and_false_divide_the_list_in_its_order() {
    let server = Server::start();
    let b = Budget::new(&server);
    let p = &b.plan;
    let mut yes = Vec::new();
    yes.push(id_of(&bare(&server, p, &b.wallet, "2026-10-09", -1)));
    server.create_transaction(p, &b.spend(-2));
    yes.push(id_of(&bare(&server, p, &b.checking, "2026-10-04", -3)));
    yes.push(id_of(&bare(&server, p, &b.visa, "2026-09-30", -4)));
    bare(&server, p, &b.house, "2026-10-04", 5);
    yes.push(id_of(&bare(&server, p, &b.loc, "2026-10-04", 6)));
    let all = ids_of(&server.transactions(p));
    let want_yes: Vec<String> = all.iter().filter(|id| yes.contains(id)).cloned().collect();
    let want_no: Vec<String> = all.iter().filter(|id| !yes.contains(id)).cloned().collect();
    assert_eq!(listed(&server, p, "uncategorized=true"), want_yes);
    assert_eq!(listed(&server, p, "uncategorized=false"), want_no);
}

#[test]
fn spec_16_4_follows_changes_to_categories() {
    let server = Server::start();
    let b = Budget::new(&server);
    let p = &b.plan;
    let a = id_of(&server.create_transaction(p, &b.spend(-1)));
    let c = id_of(&bare(&server, p, &b.checking, "2026-10-05", -2));
    assert_eq!(listed(&server, p, "uncategorized=true"), vec![c.clone()]);
    server.patch_transaction_ok(p, &a, &json!({"category_id": null}));
    server.patch_transaction_ok(p, &c, &json!({"category_id": RTA}));
    assert_eq!(listed(&server, p, "uncategorized=true"), vec![a.clone()]);
    assert_eq!(listed(&server, p, "uncategorized=false"), vec![c.clone()]);
    // Becoming an on-budget transfer, or a split, takes it out.
    server.patch_transaction_ok(p, &a, &json!({"payee_id": b.savings.payee}));
    assert_eq!(
        listed(&server, p, "uncategorized=true"),
        Vec::<String>::new()
    );
    server.patch_transaction_ok(p, &a, &json!({"payee_id": null}));
    assert_eq!(listed(&server, p, "uncategorized=true"), vec![a.clone()]);
    server.patch_transaction_ok(
        p,
        &a,
        &json!({"subtransactions": [{"amount": -1, "category_id": b.groceries}]}),
    );
    assert_eq!(
        listed(&server, p, "uncategorized=true"),
        Vec::<String>::new()
    );
    let d = id_of(&bare(&server, p, &b.checking, "2026-10-06", -3));
    assert_eq!(server.delete_transaction(p, &d).status, 204);
    assert_eq!(
        listed(&server, p, "uncategorized=true"),
        Vec::<String>::new()
    );
}

#[test]
fn spec_16_4_combines_with_the_other_filters() {
    let server = Server::start();
    let b = Budget::new(&server);
    let p = &b.plan;
    let shop = id_of(&server.create_payee(p, "Shop"));
    let t1 = id_of(&server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-04", "amount": -1, "payee_id": shop}),
    ));
    let t2 = id_of(&server.create_transaction(
        p,
        &json!({"account_id": b.visa.id, "date": "2026-10-10", "amount": -2, "approved": false}),
    ));
    let t3 = id_of(&server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-20", "amount": -3, "payee_id": shop,
                "category_id": b.groceries}),
    ));
    let t4 = id_of(&server.create_transaction(
        p,
        &json!({"account_id": b.house.id, "date": "2026-10-04", "amount": 4, "payee_id": shop}),
    ));
    for (query, want) in [
        (
            format!("uncategorized=true&account_id={}", b.checking.id),
            vec![&t1],
        ),
        (
            format!("account_id={}&uncategorized=false", b.checking.id),
            vec![&t3],
        ),
        (format!("uncategorized=true&payee_id={shop}"), vec![&t1]),
        (
            format!("uncategorized=false&payee_id={shop}"),
            vec![&t4, &t3],
        ),
        (
            "uncategorized=true&since_date=2026-10-05".to_owned(),
            vec![&t2],
        ),
        (
            "uncategorized=true&until_date=2026-10-05".to_owned(),
            vec![&t1],
        ),
        ("uncategorized=true&approved=false".to_owned(), vec![&t2]),
        ("uncategorized=false&approved=false".to_owned(), vec![]),
        (
            format!("uncategorized=true&category_id={}", b.groceries),
            vec![],
        ),
        (
            format!("uncategorized=false&category_id={}", b.groceries),
            vec![&t3],
        ),
    ] {
        let want: Vec<String> = want.into_iter().cloned().collect();
        assert_eq!(listed(&server, p, &query), want, "?{query}");
    }
}

#[test]
fn spec_16_4_other_values_return_400() {
    let server = Server::start();
    let b = Budget::new(&server);
    let p = &b.plan;
    bare(&server, p, &b.checking, "2026-10-04", -1);
    for bad in [
        "", "1", "0", "TRUE", "True", "False", "yes", "no", "null", "truee", "t",
    ] {
        let res = server.get(&format!("/plans/{p}/transactions?uncategorized={bad}"));
        assert_error(&res, 400, &format!("?uncategorized={bad}"));
    }
}

// ---- 3.5 ----

#[test]
fn spec_3_5_repeated_uncategorized_parameter_checks_each_value_and_takes_the_last() {
    let server = Server::start();
    let b = Budget::new(&server);
    let p = &b.plan;
    let yes = id_of(&bare(&server, p, &b.checking, "2026-10-04", -1));
    let no = id_of(&server.create_transaction(p, &b.spend(-2)));
    assert_eq!(
        listed(&server, p, "uncategorized=false&uncategorized=true"),
        vec![yes]
    );
    assert_eq!(
        listed(&server, p, "uncategorized=true&uncategorized=false"),
        vec![no]
    );
    for query in [
        "uncategorized=true&uncategorized=maybe",
        "uncategorized=maybe&uncategorized=true",
        "uncategorized=1&uncategorized=false",
    ] {
        let res = server.get(&format!("/plans/{p}/transactions?{query}"));
        assert_error(&res, 400, &format!("?{query}"));
    }
}

// ---- 10.2 ----

#[test]
fn spec_10_2_a_subtransaction_category_cannot_be_null() {
    let server = Server::start();
    let b = Budget::new(&server);
    let p = &b.plan;
    for account in [&b.checking, &b.savings, &b.wallet, &b.visa, &b.loc] {
        let body = json!({"account_id": account.id, "date": "2026-10-06", "amount": -3,
                          "subtransactions": [{"amount": -1, "category_id": b.groceries},
                                              {"amount": -2, "category_id": null}]});
        assert_error(
            &server.post_transaction(p, &body),
            400,
            &format!("POST null sub category in {account:?}"),
        );
    }
    assert!(server.transactions(p).is_empty());
    let split = server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-06", "amount": -3,
                "subtransactions": [{"amount": -1, "category_id": b.groceries},
                                    {"amount": -2, "category_id": b.household}]}),
    );
    let plain = server.create_transaction(
        p,
        &json!({"account_id": b.visa.id, "date": "2026-10-06", "amount": -3, "category_id": b.groceries}),
    );
    let before = server.plan_snapshot(p);
    for id in [id_of(&split), id_of(&plain)] {
        let res = server.patch_transaction(
            p,
            &id,
            &json!({"subtransactions": [{"amount": -1, "category_id": null},
                                        {"amount": -2, "category_id": b.household}]}),
        );
        assert_error(&res, 400, "PATCH with a null sub category");
    }
    assert_eq!(server.plan_snapshot(p), before);
}

// ---- 15.5 and 15.8: saved like the rest ----

/// Makes uncategorized transactions of every kind in a new plan; returns it.
fn build_uncategorized_plan(server: &Server) -> String {
    let b = CreditBudget::new(server);
    let p = &b.plan;
    b.txn(server, &b.checking, "2026-10-01", 100000, RTA);
    bare(server, p, &b.checking, "2026-10-05", -30000);
    bare(server, p, &b.visa, "2026-10-06", -20000);
    bare(server, p, &b.line, "2026-11-02", 7000);
    server.create_transaction(
        p,
        &json!({"account_id": b.wallet.id, "date": "2026-10-07", "amount": 15000, "category_id": null,
                "memo": "who sent this?", "approved": false, "flag_color": "blue"}),
    );
    let was = b.txn(server, &b.savings, "2026-10-08", -4000, &b.groceries);
    server.patch_transaction_ok(p, &id_of(&was), &json!({"category_id": null}));
    server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-10-09", "amount": -6000, "payee_id": b.house.payee}),
    );
    server.create_transaction(
        p,
        &json!({"account_id": b.mortgage.id, "date": "2026-11-09", "amount": -8000, "payee_id": b.visa.payee}),
    );
    let split = server.create_transaction(
        p,
        &json!({"account_id": b.checking.id, "date": "2026-11-10", "amount": -3000,
                "subtransactions": [{"amount": -1000, "category_id": b.groceries},
                                    {"amount": -2000, "category_id": b.household}]}),
    );
    server.patch_transaction_ok(p, &id_of(&split), &json!({"subtransactions": []}));
    b.assign(server, "2026-10", &b.groceries, 10000);
    b.plan.clone()
}

fn uncategorized_lists(server: &Server, plan: &str) -> Value {
    json!({
        "true": known_fields(&Value::Array(server.transactions_where(plan, "uncategorized=true"))),
        "false": known_fields(&Value::Array(server.transactions_where(plan, "uncategorized=false"))),
    })
}

#[test]
fn spec_15_5_uncategorized_transactions_survive_a_kill() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let plan = build_uncategorized_plan(&server);
    let months = months_between("2026-09", "2026-12");
    let before = server.everything(&months);
    let lists = uncategorized_lists(&server, &plan);
    assert_eq!(
        lists["true"].as_array().map(Vec::len),
        Some(8),
        "test premise: eight uncategorized transactions: {}",
        lists["true"]
    );
    server.restart();
    assert_same_data(&server.everything(&months), &before, "after a kill");
    assert_eq!(
        uncategorized_lists(&server, &plan),
        lists,
        "the uncategorized lists after a kill"
    );
    for month in &months {
        assert_eq!(
            server.month(&plan, month)["uncategorized"],
            before["each"][&plan][&format!("month {month}")]["body"]["uncategorized"],
            "{month}'s uncategorized after a kill"
        );
    }
}

#[test]
fn spec_15_8_version_1_holds_uncategorized_transactions() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let plan = build_uncategorized_plan(&server);
    let months = months_between("2026-09", "2026-12");
    let before = server.everything(&months);
    let lists = uncategorized_lists(&server, &plan);
    server.kill();
    let file = dir.file("Household.sqlite");
    migrate(&file, "1").assert_succeeded("migrate the plan file to version 1");
    assert_eq!(
        user_version(&file),
        1,
        "the file's version after migrating to 1"
    );
    server.restart();
    assert_same_data(
        &server.everything(&months),
        &before,
        "after migrating to version 1 and starting again",
    );
    assert_eq!(
        uncategorized_lists(&server, &plan),
        lists,
        "the uncategorized lists after migrating to version 1"
    );
}
