//! More tests for the orders that SPEC 7.9 and 7.10 let clients set, for the cases that
//! `category_positions.rs` and `group_positions.rs` don't reach: places counted in the group
//! a category moves to, a `position` that names another plan (4.5), a `position` on a create
//! request (3.6), payment categories made, renamed or removed with their account (7.2, 5.7,
//! 5.9), deletions leaving the others in order (7.1), orders across a kill (15.5), and
//! concurrent moves (3.11). Each test names the one clause it checks.

use mybudget_testsuite::*;

fn category_url(plan: &str, id: &str) -> String {
    format!("/plans/{plan}/categories/{id}")
}

fn group_url(plan: &str, id: &str) -> String {
    format!("/plans/{plan}/category_groups/{id}")
}

/// The ids the tests below use: a plan's own groups and categories.
struct Household {
    plan: String,
    bills: String,
    housing: String,
    fun: String,
    rent: String,
    power: String,
    water: String,
    mortgage: String,
}

/// A plan named `name` whose own groups are Bills, Housing and Fun, in that order. Bills
/// holds Rent, Power and Water in that order, Housing holds Mortgage, and Fun is empty.
fn household(server: &Server, name: &str) -> Household {
    let plan = server.plan_id(name);
    let bills = id_of(&server.create_group(&plan, "Bills"));
    let housing = id_of(&server.create_group(&plan, "Housing"));
    let fun = id_of(&server.create_group(&plan, "Fun"));
    let rent = id_of(&server.create_category(&plan, &bills, "Rent"));
    let power = id_of(&server.create_category(&plan, &bills, "Power"));
    let water = id_of(&server.create_category(&plan, &bills, "Water"));
    let mortgage = id_of(&server.create_category(&plan, &housing, "Mortgage"));
    Household {
        plan,
        bills,
        housing,
        fun,
        rent,
        power,
        water,
        mortgage,
    }
}

/// The ids of every category `GET categories` lists, group by group.
fn all_category_ids(server: &Server, plan: &str) -> Vec<String> {
    layout(server, plan)
        .into_iter()
        .flat_map(|(_, categories)| categories)
        .collect()
}

// ---- 7.9: the places of the group a category moves to ----

#[test]
fn spec_7_9_a_place_is_counted_in_the_group_the_category_moves_to() {
    let server = Server::start();
    let h = household(&server, "Household");
    let before = layout(&server, &h.plan);
    // Rent has two other categories in Bills, so 2 would be a place there. Housing has one
    // other category, so Rent's places in Housing are 0 and 1, and 2 is past the end.
    assert_error(
        &server.patch(
            &category_url(&h.plan, &h.rent),
            &json!({"group_id": h.housing, "position": 2}),
        ),
        400,
        "PATCH Rent to Housing at position 2",
    );
    assert_eq!(
        layout(&server, &h.plan),
        before,
        "a refused move changed the order"
    );
    // Fun is empty, so Water's only place in it is 0.
    assert_error(
        &server.patch(
            &category_url(&h.plan, &h.water),
            &json!({"group_id": h.fun, "position": 1}),
        ),
        400,
        "PATCH Water to empty Fun at position 1",
    );
    assert_eq!(
        layout(&server, &h.plan),
        before,
        "a refused move changed the order"
    );

    server.patch_ok(
        &category_url(&h.plan, &h.water),
        &json!({"group_id": h.fun, "position": 0}),
    );
    assert_eq!(category_ids(&server, &h.plan, &h.fun), [&*h.water]);
    server.patch_ok(
        &category_url(&h.plan, &h.rent),
        &json!({"group_id": h.housing, "position": 1}),
    );
    assert_eq!(
        category_ids(&server, &h.plan, &h.housing),
        [&*h.mortgage, &*h.rent]
    );
    assert_eq!(category_ids(&server, &h.plan, &h.bills), [&*h.power]);
}

// ---- 7.6: a position with a group that isn't one of the plan's own ----

#[test]
fn spec_7_6_a_category_cannot_move_into_the_internal_group_with_a_position() {
    let server = Server::start();
    let h = household(&server, "Household");
    // With a credit account the internal group holds one payment category, so 0 and 1 are
    // places in it; a move there must still be refused.
    server.add_account(&h.plan, "Visa", "creditCard", 0);
    let internal = layout(&server, &h.plan)[0].0.clone();
    let before = layout(&server, &h.plan);
    let missing = "00000000-0000-4000-8000-000000000000";
    for body in [
        json!({"group_id": internal, "position": 0}),
        json!({"group_id": internal, "position": 1}),
        json!({"group_id": missing, "position": 0}),
    ] {
        assert_error(
            &server.patch(&category_url(&h.plan, &h.rent), &body),
            400,
            &format!("PATCH Rent {body}"),
        );
        assert_eq!(
            layout(&server, &h.plan),
            before,
            "PATCH Rent {body} changed the order though it failed"
        );
    }
}

// ---- 4.5: a position that names another plan ----

#[test]
fn spec_4_5_a_position_naming_another_plans_group_is_refused() {
    let server = Server::start();
    let a = household(&server, "Home");
    let b = household(&server, "Cabin");
    let before_a = layout(&server, &a.plan);
    let before_b = layout(&server, &b.plan);

    // A body field naming B's group is a field referring to something that doesn't exist in
    // A, so it's 400 and changes nothing.
    assert_error(
        &server.patch(
            &category_url(&a.plan, &a.rent),
            &json!({"group_id": b.housing, "position": 0}),
        ),
        400,
        "PATCH A's Rent into B's Housing",
    );
    // A path naming another plan's category or group is 404, with a position too.
    assert_error(
        &server.patch(&category_url(&b.plan, &a.rent), &json!({"position": 0})),
        404,
        "PATCH A's Rent under B",
    );
    assert_error(
        &server.patch(&group_url(&b.plan, &a.fun), &json!({"position": 0})),
        404,
        "PATCH A's Fun under B",
    );
    assert_error(
        &server.patch(&group_url(&a.plan, &b.fun), &json!({"position": 0})),
        404,
        "PATCH B's Fun under A",
    );
    assert_eq!(layout(&server, &a.plan), before_a, "A's order changed");
    assert_eq!(layout(&server, &b.plan), before_b, "B's order changed");
}

#[test]
fn spec_4_5_a_move_in_one_plan_leaves_the_same_names_in_another_alone() {
    let server = Server::start();
    // Both plans have groups and categories with the same names, so the two orders can't be
    // confused by name.
    let a = household(&server, "Home");
    let b = household(&server, "Cabin");
    let before_b = layout(&server, &b.plan);
    server.patch_ok(&category_url(&a.plan, &a.water), &json!({"position": 0}));
    server.patch_ok(&group_url(&a.plan, &a.fun), &json!({"position": 0}));
    server.patch_ok(
        &category_url(&a.plan, &a.rent),
        &json!({"group_id": a.housing, "position": 1}),
    );
    server.patch_ok(&group_url(&a.plan, &a.bills), &json!({"position": 2}));
    assert_eq!(
        category_ids(&server, &a.plan, &a.bills),
        [&*a.water, &*a.power],
        "Home's Bills after its moves"
    );
    assert_eq!(
        layout(&server, &b.plan),
        before_b,
        "moves in Home changed Cabin's order"
    );
}

// ---- 3.6: a position on a create request ----

#[test]
fn spec_3_6_position_on_a_create_request_is_ignored_and_the_new_one_goes_last() {
    let server = Server::start();
    let h = household(&server, "Household");
    // 7.5's POST has no `position`, so it's an ignored field (3.6). 3.13 lets an ignored
    // field hold any JSON value, so a string is no reason to refuse the request either.
    let res = server.post(
        &format!("/plans/{}/categories", h.plan),
        &json!({"group_id": h.bills, "name": "Gas", "position": 0}),
    );
    assert_status(&res, 201, "POST a category with position 0");
    let gas = id_of(&res.json());
    let res = server.post(
        &format!("/plans/{}/categories", h.plan),
        &json!({"group_id": h.bills, "name": "Phone", "position": "first"}),
    );
    assert_status(&res, 201, "POST a category with a string position");
    let phone = id_of(&res.json());
    assert_eq!(
        category_ids(&server, &h.plan, &h.bills),
        [&*h.rent, &*h.power, &*h.water, &*gas, &*phone]
    );

    let res = server.post(
        &format!("/plans/{}/category_groups", h.plan),
        &json!({"name": "Garden", "position": 0}),
    );
    assert_status(&res, 201, "POST a group with position 0");
    let garden = id_of(&res.json());
    assert_eq!(
        layout(&server, &h.plan).last().map(|(id, _)| id.clone()),
        Some(garden),
        "a new group with a position went somewhere but last"
    );
}

// ---- 7.2, 5.5: payment categories made after a move ----

#[test]
fn spec_7_2_a_new_payment_category_goes_last_after_a_move_and_in_every_month() {
    let server = Server::start();
    let plan = server.plan_id("Household");
    let visa = server.add_account(&plan, "Visa", "creditCard", 0);
    let amex = server.add_account(&plan, "Amex", "creditCard", -1000);
    let visa_pay = str_field(&visa, "payment_category_id");
    let amex_pay = str_field(&amex, "payment_category_id");
    let ccp = layout(&server, &plan)[0].0.clone();
    server.patch_ok(&category_url(&plan, &amex_pay), &json!({"position": 0}));
    assert_eq!(category_ids(&server, &plan, &ccp), [&*amex_pay, &*visa_pay]);

    let store = server.add_account(&plan, "Store card", "creditCard", 0);
    let store_pay = str_field(&store, "payment_category_id");
    assert_eq!(
        category_ids(&server, &plan, &ccp),
        [&*amex_pay, &*visa_pay, &*store_pay],
        "a new payment category didn't join the end of Credit Card Payments"
    );
    assert_eq!(
        server.get_json(&category_url(&plan, &store_pay))["name"],
        "Store card"
    );
    // A month lists its categories in that order (11.6), payment categories included.
    assert_eq!(
        month_category_ids(&server, &plan, "2026-10"),
        all_category_ids(&server, &plan)
    );
}

// ---- 5.7 and 5.9: a credit account renamed or removed ----

#[test]
fn spec_5_7_renaming_a_credit_account_keeps_its_payment_category_in_place() {
    let server = Server::start();
    let plan = server.plan_id("Household");
    let visa = server.add_account(&plan, "Visa", "creditCard", 0);
    let amex = server.add_account(&plan, "Amex", "creditCard", -1000);
    let line = server.add_account(&plan, "A line", "lineOfCredit", 0);
    let amex_id = id_of(&amex);
    let visa_pay = str_field(&visa, "payment_category_id");
    let amex_pay = str_field(&amex, "payment_category_id");
    let line_pay = str_field(&line, "payment_category_id");
    let ccp = layout(&server, &plan)[0].0.clone();
    server.patch_ok(&category_url(&plan, &amex_pay), &json!({"position": 0}));

    server.patch_ok(
        &format!("/plans/{plan}/accounts/{amex_id}"),
        &json!({"name": "Amex Gold"}),
    );
    assert_eq!(
        category_ids(&server, &plan, &ccp),
        [&*amex_pay, &*visa_pay, &*line_pay],
        "renaming Amex moved its payment category"
    );
    assert_eq!(
        server.get_json(&category_url(&plan, &amex_pay))["name"],
        "Amex Gold"
    );
    assert_eq!(
        server.get_json(&category_url(&plan, &visa_pay))["name"],
        "Visa",
        "renaming Amex renamed Visa's payment category"
    );
}

#[test]
fn spec_5_9_deleting_a_credit_account_leaves_the_others_in_order() {
    let server = Server::start();
    let plan = server.plan_id("Household");
    let visa = server.add_account(&plan, "Visa", "creditCard", 0);
    let amex = server.add_account(&plan, "Amex", "creditCard", -1000);
    let line = server.add_account(&plan, "A line", "lineOfCredit", 0);
    let visa_pay = str_field(&visa, "payment_category_id");
    let amex_pay = str_field(&amex, "payment_category_id");
    let line_pay = str_field(&line, "payment_category_id");
    let ccp = layout(&server, &plan)[0].0.clone();
    server.patch_ok(&category_url(&plan, &line_pay), &json!({"position": 0}));
    assert_eq!(
        category_ids(&server, &plan, &ccp),
        [&*line_pay, &*visa_pay, &*amex_pay]
    );

    let res = server.delete(&format!("/plans/{plan}/accounts/{}", id_of(&visa)));
    assert_status(&res, 204, "DELETE Visa, which has no transactions");
    assert_eq!(
        category_ids(&server, &plan, &ccp),
        [&*line_pay, &*amex_pay],
        "deleting Visa reordered the other payment categories"
    );
    assert_error(
        &server.get(&category_url(&plan, &visa_pay)),
        404,
        "GET Visa's payment category after its account was deleted",
    );
}

// ---- 7.1: deletions leave the others in order ----

#[test]
fn spec_7_1_deleting_a_group_leaves_the_others_in_order() {
    let server = Server::start();
    let h = household(&server, "Household");
    let internal = layout(&server, &h.plan)[0].0.clone();
    let empty = id_of(&server.create_group(&h.plan, "Empty"));
    server.patch_ok(&group_url(&h.plan, &empty), &json!({"position": 1}));
    assert_eq!(
        layout(&server, &h.plan)
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        [&*internal, &*h.bills, &*empty, &*h.housing, &*h.fun]
    );

    let res = server.delete(&group_url(&h.plan, &empty));
    assert_status(&res, 204, "DELETE the empty group");
    assert_eq!(
        layout(&server, &h.plan)
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        [&*internal, &*h.bills, &*h.housing, &*h.fun],
        "deleting Empty reordered the other groups"
    );
    assert_eq!(
        category_ids(&server, &h.plan, &h.bills),
        [&*h.rent, &*h.power, &*h.water]
    );
}

#[test]
fn spec_7_1_deleting_a_category_leaves_the_others_in_order() {
    let server = Server::start();
    let h = household(&server, "Household");
    server.patch_ok(&category_url(&h.plan, &h.water), &json!({"position": 0}));
    assert_eq!(
        category_ids(&server, &h.plan, &h.bills),
        [&*h.water, &*h.rent, &*h.power]
    );
    // Rent is in no use (no transaction, no assignment), so no reassign_to is needed.
    let res = server.delete(&category_url(&h.plan, &h.rent));
    assert_status(&res, 204, "DELETE Rent");
    assert_eq!(
        category_ids(&server, &h.plan, &h.bills),
        [&*h.water, &*h.power],
        "deleting Rent reordered the other categories"
    );
}

// ---- 15.5: orders made after moves survive a kill ----

#[test]
fn spec_15_5_payment_category_orders_made_after_moves_survive_a_kill() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let plan = s.plan_id("Household");
    let visa = s.add_account(&plan, "Visa", "creditCard", 0);
    let amex = s.add_account(&plan, "Amex", "creditCard", -1000);
    let amex_pay = str_field(&amex, "payment_category_id");
    let ccp = layout(&s, &plan)[0].0.clone();
    s.patch_ok(&category_url(&plan, &amex_pay), &json!({"position": 0}));
    let store = s.add_account(&plan, "Store card", "creditCard", 0);
    let store_pay = str_field(&store, "payment_category_id");
    // Store joins the end, then moves to the front; then Visa, which has no transactions, goes.
    s.patch_ok(&category_url(&plan, &store_pay), &json!({"position": 0}));
    assert_status(
        &s.delete(&format!("/plans/{plan}/accounts/{}", id_of(&visa))),
        204,
        "DELETE Visa, which has no transactions",
    );
    let before = category_ids(&s, &plan, &ccp);
    assert_eq!(before, [&*store_pay, &*amex_pay]);
    s.restart();
    assert_eq!(
        category_ids(&s, &plan, &ccp),
        before,
        "the payment categories' order after a kill"
    );
}

// ---- 3.11: concurrent moves ----

#[test]
fn spec_3_11_concurrent_moves_in_one_group_keep_every_category_once() {
    let server = Server::start();
    let plan = server.plan_id("Household");
    let bills = id_of(&server.create_group(&plan, "Bills"));
    let ids: Vec<String> = (0..8)
        .map(|i| id_of(&server.create_category(&plan, &bills, &format!("Cat {i}"))))
        .collect();
    // Eight categories give seven other places in Bills, so every place used here is valid
    // whatever order the moves take effect in.
    std::thread::scope(|s| {
        for (i, id) in ids.iter().enumerate() {
            let (server, plan) = (&server, &plan);
            s.spawn(move || {
                let res = server.patch(&category_url(plan, id), &json!({"position": (i * 3) % 8}));
                assert_status(&res, 200, &format!("PATCH category {i}"));
            });
        }
    });
    let mut listed = category_ids(&server, &plan, &bills);
    listed.sort();
    let mut want = ids.clone();
    want.sort();
    assert_eq!(
        listed, want,
        "concurrent moves lost or duplicated a category"
    );
}
